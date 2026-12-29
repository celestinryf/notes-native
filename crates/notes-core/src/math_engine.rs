use std::collections::{BTreeMap, HashMap, VecDeque};
use std::hash::Hash;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rquickjs::{Context, Ctx, Function, Object, Runtime, Value};
use serde::Deserialize;

use crate::js;
use crate::math::formula_error_text;

pub const KATEX: &str = include_str!("../assets/katex/katex.min.js");
pub const MHCHEM: &str = include_str!("../assets/katex/mhchem.min.js");
const TREE: &str = include_str!("../assets/katex/tree.js");
pub const KATEX_VERSION: &str = "0.19.1";
pub const OPTIONS: &str = r#"{"throwOnError":false,"errorColor":"var(--danger)","strict":"ignore","trust":false,"maxSize":50,"maxExpand":1000}"#;
pub const CACHE_SIZE: usize = 512;
pub const TIME_LIMIT: Duration = Duration::from_secs(5);
pub const REPLY_GRACE: Duration = Duration::from_secs(2);
pub const MEMORY_LIMIT: usize = 256 << 20;
pub const JS_STACK: usize = 16 << 20;
pub const THREAD_STACK: usize = 64 << 20;
pub const ENGINE_GONE: &str = "The formula engine stopped.";
pub const TOO_SLOW: &str = "This formula took too long.";
pub const TOO_BIG: &str = "This formula needs too much memory.";
pub const BUSY: &str = "The formula engine is busy.";
pub const BAD_TREE: &str = "The formula engine gave a tree it could not read.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeKind {
    Span,
    Symbol,
    Svg,
    Path,
    Line,
    Anchor,
    Img,
    Fragment,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MathNode {
    pub kind: NodeKind,
    pub classes: Vec<String>,
    pub style: BTreeMap<String, String>,
    pub attributes: BTreeMap<String, String>,
    pub height: Option<f64>,
    pub depth: Option<f64>,
    pub max_font_size: Option<f64>,
    pub italic: Option<f64>,
    pub skew: Option<f64>,
    pub width: Option<f64>,
    pub text: Option<String>,
    pub path_name: Option<String>,
    pub alternate: Option<String>,
    pub data: Option<String>,
    pub href: Option<String>,
    pub src: Option<String>,
    pub alt: Option<String>,
    pub children: Vec<MathNode>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct FlatNode {
    kind: NodeKind,
    #[serde(default)]
    classes: Vec<String>,
    #[serde(default)]
    style: BTreeMap<String, String>,
    #[serde(default)]
    attributes: BTreeMap<String, String>,
    height: Option<f64>,
    depth: Option<f64>,
    max_font_size: Option<f64>,
    italic: Option<f64>,
    skew: Option<f64>,
    width: Option<f64>,
    text: Option<String>,
    path_name: Option<String>,
    alternate: Option<String>,
    data: Option<String>,
    href: Option<String>,
    src: Option<String>,
    alt: Option<String>,
    children: Vec<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Laid {
    nodes: Option<Vec<FlatNode>>,
    threw: Option<String>,
}

impl MathNode {
    pub fn from_json(json: &str) -> Result<Self, String> {
        let laid: Laid = serde_json::from_str(json).map_err(|_| BAD_TREE.to_owned())?;
        match (laid.nodes, laid.threw) {
            (_, Some(threw)) => Err(threw),
            (Some(nodes), None) => Self::from_flat(nodes),
            (None, None) => Err(BAD_TREE.to_owned()),
        }
    }

    fn from_flat(nodes: Vec<FlatNode>) -> Result<Self, String> {
        let mut built: Vec<Option<Self>> = (0..nodes.len()).map(|_| None).collect();
        for (at, n) in nodes.into_iter().enumerate().rev() {
            let mut children = Vec::with_capacity(n.children.len());
            for child in n.children {
                let node = (child > at).then(|| built.get_mut(child).and_then(Option::take)).flatten().ok_or_else(|| BAD_TREE.to_owned())?;
                children.push(node);
            }
            built[at] = Some(Self {
                kind: n.kind,
                classes: n.classes,
                style: n.style,
                attributes: n.attributes,
                height: n.height,
                depth: n.depth,
                max_font_size: n.max_font_size,
                italic: n.italic,
                skew: n.skew,
                width: n.width,
                text: n.text,
                path_name: n.path_name,
                alternate: n.alternate,
                data: n.data,
                href: n.href,
                src: n.src,
                alt: n.alt,
                children,
            });
        }
        let root = built.first_mut().and_then(Option::take).ok_or_else(|| BAD_TREE.to_owned())?;
        if built.iter().any(Option::is_some) { Err(BAD_TREE.to_owned()) } else { Ok(root) }
    }
}

pub type Layout = Result<Arc<MathNode>, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Fault {
    Thrown(String),
    Slow,
    Late,
    Gone(String),
}

impl Fault {
    fn text(&self) -> String {
        match self {
            Self::Thrown(text) | Self::Gone(text) => text.clone(),
            Self::Slow => TOO_SLOW.to_owned(),
            Self::Late => BUSY.to_owned(),
        }
    }

    fn repeats(&self) -> bool {
        !matches!(self, Self::Gone(_) | Self::Late)
    }
}

type Answer<T> = Result<T, Fault>;
type TreeCache = Cache<(String, bool), Answer<Arc<MathNode>>>;
type CheckCache = Cache<String, Answer<Option<String>>>;

enum Job {
    Layout { tex: String, display: bool, reply: Sender<Result<String, Fault>> },
    Check { tex: String, reply: Sender<Result<Option<String>, Fault>> },
    Html { tex: String, display: bool, reply: Sender<Result<String, Fault>> },
}

struct Cache<K, V> {
    found: HashMap<K, V>,
    order: VecDeque<K>,
}

impl<K: Hash + Eq + Clone, V: Clone> Cache<K, V> {
    fn new() -> Self {
        Self { found: HashMap::new(), order: VecDeque::new() }
    }

    fn peek(&self, key: &K) -> Option<V> {
        self.found.get(key).cloned()
    }

    fn get(&mut self, key: &K) -> Option<V> {
        let value = self.found.get(key).cloned()?;
        if let Some(at) = self.order.iter().position(|k| k == key) {
            self.order.remove(at);
        }
        self.order.push_back(key.clone());
        Some(value)
    }

    fn put(&mut self, key: K, value: V) {
        if self.found.insert(key.clone(), value).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > CACHE_SIZE {
            if let Some(old) = self.order.pop_front() {
                self.found.remove(&old);
            }
        }
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub time: Duration,
    pub memory: usize,
    pub grace: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self { time: TIME_LIMIT, memory: MEMORY_LIMIT, grace: REPLY_GRACE }
    }
}

pub struct MathEngine {
    jobs: OnceLock<Option<Sender<Job>>>,
    trees: Mutex<TreeCache>,
    checks: Mutex<CheckCache>,
    calls: AtomicUsize,
    limits: Limits,
}

impl Default for MathEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl MathEngine {
    pub fn new() -> Self {
        Self::with_limits(Limits::default())
    }

    pub fn with_limits(limits: Limits) -> Self {
        Self { jobs: OnceLock::new(), trees: Mutex::new(Cache::new()), checks: Mutex::new(Cache::new()), calls: AtomicUsize::new(0), limits }
    }

    pub fn shared() -> &'static Self {
        static ENGINE: OnceLock<MathEngine> = OnceLock::new();
        ENGINE.get_or_init(Self::new)
    }

    pub fn is_started(&self) -> bool {
        self.jobs.get().is_some_and(Option::is_some)
    }

    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    pub fn cached(&self) -> usize {
        locked(&self.trees).found.len()
    }

    pub fn layout(&self, tex: &str, display: bool) -> Layout {
        let key = (js::trim(tex).to_owned(), display);
        if let Some(found) = locked(&self.trees).get(&key) {
            return found.map_err(|fault| fault.text());
        }
        if self.was_slow(&key.0) {
            return Err(TOO_SLOW.to_owned());
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        let (reply, answer) = mpsc::channel();
        let laid = self.ask(Job::Layout { tex: key.0.clone(), display, reply }, &answer);
        let layout = laid.and_then(|json| MathNode::from_json(&json).map(Arc::new).map_err(Fault::Thrown));
        if layout.as_ref().err().is_none_or(Fault::repeats) {
            locked(&self.trees).put(key, layout.clone());
        }
        layout.map_err(|fault| fault.text())
    }

    pub fn html(&self, tex: &str, display: bool) -> Result<String, String> {
        let source = js::trim(tex);
        if self.was_slow(source) {
            return Err(TOO_SLOW.to_owned());
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        let (reply, answer) = mpsc::channel();
        let html = self.ask(Job::Html { tex: source.to_owned(), display, reply }, &answer);
        if html == Err(Fault::Slow) {
            locked(&self.checks).put(source.to_owned(), Err(Fault::Slow));
        }
        html.map_err(|fault| fault.text())
    }

    pub fn message(&self, tex: &str) -> Option<String> {
        let source = js::trim(tex);
        if source.is_empty() {
            return None;
        }
        let remembered = locked(&self.checks).get(&source.to_owned());
        let checked = remembered.or_else(|| self.was_slow(source).then_some(Err(Fault::Slow)));
        let checked = checked.unwrap_or_else(|| {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let (reply, answer) = mpsc::channel();
            let checked = self.ask(Job::Check { tex: source.to_owned(), reply }, &answer);
            if checked.as_ref().err().is_none_or(Fault::repeats) {
                locked(&self.checks).put(source.to_owned(), checked.clone());
            }
            checked
        });
        match checked {
            Ok(message) => message,
            Err(Fault::Gone(_) | Fault::Late) => None,
            Err(fault) => Some(fault.text()),
        }
    }

    pub fn error(&self, tex: &str) -> Option<String> {
        self.message(tex).map(|message| formula_error_text(&message))
    }

    fn was_slow(&self, source: &str) -> bool {
        let slow_tree = |display| matches!(locked(&self.trees).peek(&(source.to_owned(), display)), Some(Err(Fault::Slow)));
        slow_tree(false) || slow_tree(true) || matches!(locked(&self.checks).peek(&source.to_owned()), Some(Err(Fault::Slow)))
    }

    fn ask<T>(&self, job: Job, answer: &Receiver<Result<T, Fault>>) -> Result<T, Fault> {
        let sender = self.jobs.get_or_init(|| start(self.limits)).as_ref().ok_or_else(|| Fault::Gone(ENGINE_GONE.to_owned()))?;
        sender.send(job).map_err(|_| Fault::Gone(ENGINE_GONE.to_owned()))?;
        match answer.recv_timeout(self.limits.time.saturating_add(self.limits.grace)) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(Fault::Late),
            Err(RecvTimeoutError::Disconnected) => Err(Fault::Gone(ENGINE_GONE.to_owned())),
        }
    }
}

fn start(limits: Limits) -> Option<Sender<Job>> {
    let (jobs, inbox) = mpsc::channel::<Job>();
    thread::Builder::new().name("notes-math".to_owned()).stack_size(THREAD_STACK).spawn(move || serve(&inbox, limits)).ok()?;
    Some(jobs)
}

fn thrown(ctx: &Ctx<'_>, err: &rquickjs::Error) -> String {
    if !err.is_exception() {
        return err.to_string();
    }
    let caught: Value<'_> = ctx.catch();
    if caught.is_null() {
        return TOO_BIG.to_owned();
    }
    caught.as_exception().and_then(rquickjs::Exception::message).unwrap_or_else(|| err.to_string())
}

struct Engine {
    _runtime: Runtime,
    context: Context,
    deadline: Arc<Mutex<Option<Instant>>>,
    time: Duration,
}

impl Engine {
    fn new(limits: Limits) -> Result<Self, String> {
        let runtime = Runtime::new().map_err(|err| err.to_string())?;
        runtime.set_memory_limit(limits.memory);
        runtime.set_max_stack_size(JS_STACK);
        let deadline: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
        let watched = Arc::clone(&deadline);
        runtime.set_interrupt_handler(Some(Box::new(move || locked(&watched).is_some_and(|at| Instant::now() > at))));
        let context = Context::full(&runtime).map_err(|err| err.to_string())?;
        context.with(|ctx| {
            for source in [KATEX, MHCHEM, TREE] {
                ctx.eval::<(), _>(source).map_err(|err| thrown(&ctx, &err))?;
            }
            Ok::<(), String>(())
        })?;
        Ok(Self { _runtime: runtime, context, deadline, time: limits.time })
    }

    fn run<T>(&self, name: &str, f: impl for<'js> FnOnce(&Function<'js>, Value<'js>) -> rquickjs::Result<T>) -> Result<T, Fault> {
        let now = Instant::now();
        let limit = now.checked_add(self.time);
        *locked(&self.deadline) = limit;
        let result = self.context.with(|ctx| {
            let call = || -> rquickjs::Result<T> {
                let math: Object<'_> = ctx.globals().get("notesMath")?;
                let function: Function<'_> = math.get(name)?;
                let options = ctx.json_parse(OPTIONS)?;
                f(&function, options)
            };
            call().map_err(|err| {
                let text = thrown(&ctx, &err);
                if limit.is_some_and(|at| Instant::now() > at) { Fault::Slow } else { Fault::Thrown(text) }
            })
        });
        *locked(&self.deadline) = None;
        result
    }

    fn layout(&self, tex: &str, display: bool) -> Result<String, Fault> {
        self.run("layout", |f, options| f.call::<_, String>((tex, display, options)))
    }

    fn html(&self, tex: &str, display: bool) -> Result<String, Fault> {
        self.run("html", |f, options| f.call::<_, String>((tex, display, options)))
    }

    fn check(&self, tex: &str) -> Result<Option<String>, Fault> {
        self.run("error", |f, options| f.call::<_, Option<String>>((tex, options)))
    }
}

fn serve(inbox: &Receiver<Job>, limits: Limits) {
    let engine = Engine::new(limits).map_err(Fault::Gone);
    for job in inbox {
        match job {
            Job::Layout { tex, display, reply } => {
                let _ = reply.send(engine.as_ref().map_err(Clone::clone).and_then(|e| e.layout(&tex, display)));
            }
            Job::Check { tex, reply } => {
                let _ = reply.send(engine.as_ref().map_err(Clone::clone).and_then(|e| e.check(&tex)));
            }
            Job::Html { tex, display, reply } => {
                let _ = reply.send(engine.as_ref().map_err(Clone::clone).and_then(|e| e.html(&tex, display)));
            }
        }
    }
}
