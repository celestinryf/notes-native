use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gpui_kit::base::input::{InputBaseState, InputModeKind, SpellChecker};
use gpui_kit::{App, Global, SharedString, WeakEntity};
pub use notes_core::spelling::Prose;
use notes_core::spelling::{misspelled, prose_lines, prose_words};

pub const CHECK_BUDGET: Duration = Duration::from_millis(4);
pub const NEXT_PASS: Duration = Duration::from_millis(16);

pub trait Words {
    fn check(&self, line: &str) -> Vec<Range<usize>>;
    fn guesses(&self, word: &str) -> Vec<String>;
    fn learn(&self, word: &str);
}

pub struct WordSource(pub Rc<dyn Fn() -> Option<Rc<dyn Words>>>);

impl Global for WordSource {}

pub fn words_for(cx: &App) -> Option<Rc<dyn Words>> {
    match cx.try_global::<WordSource>() {
        Some(source) => (source.0)(),
        None => system_words(),
    }
}

#[derive(Default)]
struct LineHasher(u64);

impl LineHasher {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for LineHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.add(u64::from_le_bytes(*word));
        }
        if !rest.is_empty() {
            let mut word = [0; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(word));
        }
    }
}

struct Known {
    words: Rc<[Range<usize>]>,
    seen: u64,
}

type Lines = HashMap<Box<str>, Known, BuildHasherDefault<LineHasher>>;

type Recheck = Box<dyn Fn(Rc<Spelling>, &mut App)>;

pub struct Spelling {
    words: Rc<dyn Words>,
    prose: Prose,
    budget: Duration,
    cache: RefCell<Lines>,
    pass: Cell<u64>,
    learned: RefCell<HashSet<String>>,
    recheck: RefCell<Option<Recheck>>,
    scheduled: Rc<Cell<bool>>,
    active: Cell<bool>,
    me: Weak<Spelling>,
}

impl Spelling {
    pub fn new(words: Rc<dyn Words>, prose: Prose, budget: Duration) -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            words,
            prose,
            budget,
            cache: RefCell::new(Lines::default()),
            pass: Cell::new(0),
            learned: RefCell::new(HashSet::new()),
            recheck: RefCell::new(None),
            scheduled: Rc::new(Cell::new(false)),
            active: Cell::new(false),
            me: me.clone(),
        })
    }

    pub fn on_recheck(&self, recheck: impl Fn(Rc<Spelling>, &mut App) + 'static) {
        *self.recheck.borrow_mut() = Some(Box::new(recheck));
    }

    pub fn attach<M: InputModeKind>(&self, editor: WeakEntity<InputBaseState<M>>) {
        self.on_recheck(move |me, cx| {
            let checker: Rc<dyn SpellChecker> = me;
            let _ = editor.update(cx, |state, cx| state.set_spell_checker(Some(checker), cx));
        });
    }

    pub fn learned(&self) -> usize {
        self.learned.borrow().len()
    }

    pub fn set_active(&self, active: bool) {
        self.active.set(active);
    }

    pub fn checked_lines(&self) -> usize {
        self.cache.borrow().len()
    }

    pub fn scheduled(&self) -> bool {
        self.scheduled.get()
    }

    pub fn schedule(&self, cx: &App) {
        if self.scheduled.replace(true) {
            return;
        }
        let me = self.me.clone();
        let scheduled = Rc::clone(&self.scheduled);
        cx.spawn(async move |cx| {
            cx.background_executor().timer(NEXT_PASS).await;
            scheduled.set(false);
            cx.update(|cx| {
                if let Some(me) = me.upgrade().filter(|me| me.active.get()) {
                    let recheck = me.recheck.borrow_mut().take();
                    if let Some(recheck) = recheck {
                        recheck(Rc::clone(&me), cx);
                        *me.recheck.borrow_mut() = Some(recheck);
                    }
                }
            });
        })
        .detach();
    }

    pub fn find(&self, text: &str) -> (Vec<Range<usize>>, bool) {
        let lines = prose_lines(text, self.prose);
        let pass = self.pass.get() + 1;
        self.pass.set(pass);
        let started = Instant::now();
        let mut checked = 0;
        let mut cache = self.cache.borrow_mut();
        let (found, complete) = misspelled(text, &lines, &mut |line| {
            if let Some(known) = cache.get_mut(line) {
                known.seen = pass;
                return Some(Rc::clone(&known.words));
            }
            if checked > 0 && started.elapsed() > self.budget {
                return None;
            }
            checked += 1;
            let words: Rc<[Range<usize>]> = prose_words(line, self.prose, self.words.check(line)).into();
            cache.insert(line.into(), Known { words: Rc::clone(&words), seen: pass });
            Some(words)
        });
        if cache.len() > 2 * lines.len() + 256 {
            cache.retain(|_, known| known.seen == pass);
        }
        let learned = self.learned.borrow();
        let found = if learned.is_empty() { found } else { found.into_iter().filter(|r| !learned.contains(&text[r.clone()])).collect() };
        (found, complete)
    }
}

impl SpellChecker for Spelling {
    fn misspelled_words(&self, text: &str, cx: &App) -> Vec<Range<usize>> {
        let (found, complete) = self.find(text);
        if !complete {
            self.schedule(cx);
        }
        found
    }

    fn guesses(&self, word: &str, _: &App) -> Vec<SharedString> {
        self.words.guesses(word).into_iter().map(SharedString::from).collect()
    }

    fn learn(&self, word: &str, _: &mut App) {
        self.learned.borrow_mut().insert(word.to_owned());
        self.words.learn(word);
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ops::Range;
    use std::rc::Rc;

    use notes_core::spelling::utf16_to_utf8;
    use objc2::rc::Retained;
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSNotFound, NSRange, NSString};

    use super::Words;

    pub struct SystemWords(Retained<NSSpellChecker>);

    pub fn system_words() -> Option<Rc<dyn Words>> {
        Some(Rc::new(SystemWords(NSSpellChecker::sharedSpellChecker())))
    }

    impl Words for SystemWords {
        fn check(&self, line: &str) -> Vec<Range<usize>> {
            let text = NSString::from_str(line);
            let length = text.length();
            let mut found = Vec::new();
            let mut offset = 0;
            while offset < length {
                let Ok(start) = isize::try_from(offset) else { break };
                let hit = unsafe { self.0.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(&text, start, None, false, 0, std::ptr::null_mut()) };
                if hit.length == 0 || usize::try_from(NSNotFound).is_ok_and(|none| hit.location == none) || hit.location < offset {
                    break;
                }
                found.push(hit.location..hit.location + hit.length);
                offset = hit.location + hit.length;
            }
            utf16_to_utf8(line, &found)
        }

        fn guesses(&self, word: &str) -> Vec<String> {
            let text = NSString::from_str(word);
            let range = NSRange::new(0, text.length());
            self.0
                .guessesForWordRange_inString_language_inSpellDocumentWithTag(range, &text, None, 0)
                .map(|list| list.iter().map(|guess| guess.to_string()).collect())
                .unwrap_or_default()
        }

        fn learn(&self, word: &str) {
            self.0.learnWord(&NSString::from_str(word));
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::ops::Range;
    use std::rc::Rc;

    use notes_core::locale::system_locale;
    use notes_core::spelling::utf16_to_utf8;
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Globalization::{CORRECTIVE_ACTION_NONE, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
    use windows::core::{HSTRING, PWSTR};

    use super::Words;

    pub const FALLBACK_LANGUAGE: &str = "en-US";

    pub struct SystemWords(ISpellChecker);

    pub fn system_words() -> Option<Rc<dyn Words>> {
        let factory: ISpellCheckerFactory = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?
        };
        let wanted = system_locale().to_string();
        let language = [wanted.as_str(), FALLBACK_LANGUAGE].into_iter().map(HSTRING::from).find(|tag| unsafe { factory.IsSupported(tag) }.is_ok_and(|yes| yes.as_bool()))?;
        let checker = unsafe { factory.CreateSpellChecker(&language) }.ok()?;
        Some(Rc::new(SystemWords(checker)))
    }

    impl Words for SystemWords {
        fn check(&self, line: &str) -> Vec<Range<usize>> {
            let Ok(errors) = (unsafe { self.0.Check(&HSTRING::from(line)) }) else { return Vec::new() };
            let mut found = Vec::new();
            loop {
                let mut error = None;
                if unsafe { errors.Next(&mut error) } != S_OK {
                    break;
                }
                let Some(error) = error else { break };
                let (Ok(start), Ok(length), Ok(action)) = (unsafe { error.StartIndex() }, unsafe { error.Length() }, unsafe { error.CorrectiveAction() }) else { continue };
                if let (true, Ok(start), Ok(length)) = (action != CORRECTIVE_ACTION_NONE, usize::try_from(start), usize::try_from(length)) {
                    found.push(start..start + length);
                }
            }
            utf16_to_utf8(line, &found)
        }

        fn guesses(&self, word: &str) -> Vec<String> {
            let Ok(list) = (unsafe { self.0.Suggest(&HSTRING::from(word)) }) else { return Vec::new() };
            let mut guesses = Vec::new();
            loop {
                let mut item = [PWSTR::null()];
                let mut fetched = 0u32;
                if unsafe { list.Next(&mut item, Some(std::ptr::from_mut(&mut fetched))) } != S_OK || fetched == 0 {
                    break;
                }
                if let Ok(guess) = unsafe { item[0].to_string() } {
                    guesses.push(guess);
                }
                unsafe { CoTaskMemFree(Some(item[0].0.cast_const().cast::<std::ffi::c_void>())) };
            }
            guesses
        }

        fn learn(&self, word: &str) {
            let _ = unsafe { self.0.Add(&HSTRING::from(word)) };
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use std::rc::Rc;

    use super::Words;

    pub fn system_words() -> Option<Rc<dyn Words>> {
        None
    }
}

pub use platform::system_words;
