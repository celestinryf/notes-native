use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use url::Url;

use crate::files::ext_of;
use crate::js::js_regex;

pub const IMAGE_EXT: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "avif"];
pub const MAX_PICTURES: usize = 20_000;
pub const FRESH_MS: i64 = 30_000;
pub const RELIST_ON_MISS_MS: i64 = 2_000;
const NO_BASE: &str = "file:///notes-app-no-base/";

pub fn is_picture_name(name: &str) -> bool {
    js_regex!(r"\.[^.]+$").is_match(name) && IMAGE_EXT.contains(&ext_of(name).as_str())
}

pub fn picture_name(raw: &str) -> Option<String> {
    let target = js_regex!(r"\\?\|").split(raw).next().unwrap_or("").trim();
    let target = js_regex!(r"^(\./)+").replace(target, "");
    (js_regex!(r"\.[^./\\]+$").is_match(&target) && IMAGE_EXT.contains(&ext_of(&target).as_str())).then(|| target.into_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Embed {
    pub name: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub alt: String,
}

pub fn embed_of(raw: &str) -> Option<Embed> {
    let name = picture_name(raw)?;
    let alias = raw.rfind('|').map_or("", |bar| raw[bar + 1..].trim());
    let size = js_regex!(r"^(\d+)(?:x(\d+))?$").captures(alias);
    let number = |i: usize| size.as_ref().and_then(|c| c.get(i)).and_then(|m| m.as_str().parse::<u32>().ok());
    let alt = if size.is_some() || alias.is_empty() { name.clone() } else { alias.to_owned() };
    Some(Embed { width: number(1), height: number(2), alt, name })
}

pub fn missing_picture_title(name: &str) -> String {
    format!("No picture named \"{name}\" in this vault")
}

pub fn broken_picture_title(name: &str) -> String {
    format!("Could not show the picture \"{name}\"")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSrc {
    File(PathBuf),
    Data(String),
    Web(String),
    Other(String),
}

pub fn image_base_for(file_path: Option<&str>) -> Option<String> {
    let p = file_path?.replace('\\', "/");
    if p.is_empty() || p.starts_with("//") {
        return None;
    }
    let mut parts: Vec<&str> = p.split('/').collect();
    parts.pop();
    let joined: Vec<String> =
        parts.iter().enumerate().map(|(i, s)| if i == 0 && js_regex!(r"^[a-z]:$", "i").is_match(s) { (*s).to_owned() } else { crate::js::encode_uri_component(s) }).collect();
    let path = joined.join("/");
    Some(format!("file:///{}/", path.trim_start_matches('/')))
}

pub fn resolve_image_src(src: &str, note_path: Option<&str>) -> Option<ImageSrc> {
    if js_regex!(r"^\s*data:", "i").is_match(src) {
        return Some(ImageSrc::Data(src.to_owned()));
    }
    if js_regex!(r"^\s*https?:", "i").is_match(src) {
        return Some(ImageSrc::Web(src.to_owned()));
    }
    if js_regex!(r"^\s*(attachment|blob):", "i").is_match(src) {
        return Some(ImageSrc::Other(src.to_owned()));
    }
    if js_regex!(r"^\s*file:[\\/]{4,}", "i").is_match(src) {
        return None;
    }
    let base = image_base_for(note_path);
    let parsed = Url::parse(base.as_deref().unwrap_or(NO_BASE)).ok()?.join(src).ok()?;
    if parsed.scheme() == "file" && (parsed.host_str().is_some_and(|h| !h.is_empty() && h != "localhost") || parsed.path().starts_with("//")) {
        return None;
    }
    if base.is_none() && !js_regex!(r"^\s*[a-z][a-z0-9+.-]*:", "i").is_match(src) {
        return Some(ImageSrc::Other(src.to_owned()));
    }
    if parsed.scheme() != "file" {
        return Some(ImageSrc::Other(parsed.to_string()));
    }
    Some(ImageSrc::File(file_path_of(&parsed)))
}

fn file_path_of(url: &Url) -> PathBuf {
    if let Ok(path) = url.to_file_path() {
        return path;
    }
    let decoded = percent_decode(url.path());
    PathBuf::from(decoded)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Picture {
    rel: String,
    dir: String,
    leaf: String,
}

fn skipped(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules"
}

fn list_pictures(root: &Path) -> Vec<Picture> {
    fn walk(root: &Path, dir: &Path, found: &mut Vec<Picture>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            if found.len() >= MAX_PICTURES {
                return;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            let full = entry.path();
            if kind.is_dir() {
                if !skipped(&name) {
                    walk(root, &full, found);
                }
            } else if kind.is_file() && is_picture_name(&name) {
                let rel = full.strip_prefix(root).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")).unwrap_or_default();
                let dir = rel.rfind('/').map_or(".".to_owned(), |slash| rel[..slash].to_owned());
                found.push(Picture { rel, dir, leaf: name.to_lowercase() });
            }
        }
    }
    let mut found = Vec::new();
    walk(root, root, &mut found);
    found
}

fn relative_posix(from: &str, to: &str) -> String {
    let from: Vec<&str> = from.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let to: Vec<&str> = to.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = std::iter::repeat_n("..", from.len() - common).collect();
    parts.extend(&to[common..]);
    parts.join("/")
}

pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub struct VaultPictures {
    lists: HashMap<String, (i64, Vec<Picture>)>,
    now: Clock,
}

impl Default for VaultPictures {
    fn default() -> Self {
        Self::new(Arc::new(|| jiff::Timestamp::now().as_millisecond()))
    }
}

impl VaultPictures {
    pub fn new(now: Clock) -> Self {
        Self { lists: HashMap::new(), now }
    }

    fn pictures(&mut self, root: &Path, max_age: i64) -> &[Picture] {
        let key = root.to_string_lossy().to_lowercase();
        let now = (self.now)();
        let fresh = self.lists.get(&key).is_some_and(|(at, _)| now - at < max_age);
        if !fresh {
            self.lists.insert(key.clone(), (now, list_pictures(root)));
        }
        self.lists.get(&key).map_or(&[], |(_, list)| list.as_slice())
    }

    pub fn resolve(&mut self, root: Option<&Path>, note_path: &Path, names: &[String]) -> Vec<Option<String>> {
        let from_dir = note_path.parent().unwrap_or(Path::new(""));
        let Some(root) = root else {
            return names
                .iter()
                .map(|name| {
                    let unslashed = name.replace('\\', "/");
                    let leaf = unslashed.rsplit('/').next().unwrap_or("");
                    (is_picture_name(leaf) && from_dir.join(leaf).exists()).then(|| leaf.to_owned())
                })
                .collect();
        };
        let here = from_dir.strip_prefix(root).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")).unwrap_or_default();
        let here = if here.is_empty() { ".".to_owned() } else { here };
        let found = pick(self.pictures(root, FRESH_MS), &here, names);
        if found.iter().any(Option::is_none) { pick(self.pictures(root, RELIST_ON_MISS_MS), &here, names) } else { found }
    }
}

fn pick(list: &[Picture], here: &str, names: &[String]) -> Vec<Option<String>> {
    names
        .iter()
        .map(|name| {
            let wanted = js_regex!(r"^(\.?/)+").replace(&name.replace('\\', "/"), "").to_lowercase();
            let leaf = wanted.rsplit('/').next().unwrap_or("").to_owned();
            if !is_picture_name(&leaf) {
                return None;
            }
            let best = list
                .iter()
                .filter(|p| {
                    let rel = p.rel.to_lowercase();
                    p.leaf == leaf && (!wanted.contains('/') || rel == wanted || rel.ends_with(&format!("/{wanted}")))
                })
                .reduce(|a, b| {
                    if (a.dir == here) != (b.dir == here) {
                        return if a.dir == here { a } else { b };
                    }
                    let (la, lb) = (crate::js::len16(&a.rel), crate::js::len16(&b.rel));
                    if la != lb {
                        return if la < lb { a } else { b };
                    }
                    if a.rel.encode_utf16().lt(b.rel.encode_utf16()) { a } else { b }
                })?;
            Some(relative_posix(here, &best.rel))
        })
        .collect()
}

pub fn data_uri_bytes(uri: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let rest = js_regex!(r"^\s*data:", "i").replace(uri, "");
    let (head, data) = rest.split_once(',')?;
    if head.to_lowercase().ends_with(";base64") { base64::engine::general_purpose::STANDARD.decode(data.trim()).ok() } else { Some(percent_decode(data).into_bytes()) }
}
