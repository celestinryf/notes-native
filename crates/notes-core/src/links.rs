use crate::files::without_markdown_ext;
use crate::front_matter::without_code;
use crate::js;
use crate::js::js_regex;
use crate::unique::UniqueStrings;

pub const WEB_LINK_EXT: &str = "url";

pub fn is_openable_link(url: &str) -> bool {
    js_regex!(r"^(?:https?://|mailto:)\S", "i").is_match(url)
}

pub fn note_link_ids(body: &str) -> Vec<String> {
    js_regex!(r"note://([0-9a-f][0-9a-f-]{7,})", "i").captures_iter(body).map(|m| m[1].to_lowercase()).collect::<UniqueStrings>().into_vec()
}

fn wiki_parts(inner: &str) -> regex::Split<'_, '_> {
    js_regex!(r"\\?\|").split(inner)
}

pub fn wiki_link_target(inner: &str) -> &str {
    let target = wiki_parts(inner).next().unwrap_or("");
    js::trim(target.split(['#', '^']).next().unwrap_or(""))
}

pub fn wiki_link_name(inner: &str) -> String {
    let s = wiki_link_target(inner).replace('\\', "/");
    let s = js_regex!(r"^(\./)+").replace(&s, "");
    s.trim_start_matches('/').to_lowercase()
}

pub fn wiki_link_label(inner: &str) -> String {
    let parts: Vec<&str> = wiki_parts(inner).collect();
    let alias = parts[1..].join("|");
    let alias = js::trim(&alias);
    if !alias.is_empty() {
        return alias.to_owned();
    }
    let mut halves = parts[0].split('#');
    let target = halves.next().unwrap_or("");
    let heading = halves.next().unwrap_or("");
    let name = js::trim(target.split('^').next().unwrap_or(""));
    let name = without_markdown_ext(name);
    let section = js::trim(heading.split('^').next().unwrap_or(""));
    if !section.is_empty() {
        return if name.is_empty() { section.to_owned() } else { format!("{name} > {section}") };
    }
    if !name.is_empty() {
        return name.into_owned();
    }
    let whole = js::trim(inner);
    if whole.is_empty() { format!("[[{inner}]]") } else { whole.to_owned() }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultLinks {
    pub names: Vec<String>,
    pub paths: Vec<String>,
}

pub fn vault_links(body: &str) -> VaultLinks {
    let text = without_code(body);
    let names: UniqueStrings = js_regex!(r"\[\[([^[\]\n]+?)\]\]").captures_iter(&text).map(|m| wiki_link_name(&m[1])).filter(|n| !n.is_empty()).collect();
    let paths: UniqueStrings = js_regex!(r"\]\(\s*(<[^>\n]+>|[^)\s]+)").captures_iter(&text).filter_map(|m| link_path(&m[1])).collect();
    VaultLinks { names: names.into_vec(), paths: paths.into_vec() }
}

fn link_path(raw: &str) -> Option<String> {
    let raw = raw.strip_prefix('<').unwrap_or(raw);
    let raw = raw.strip_suffix('>').unwrap_or(raw);
    if js_regex!(r"^[a-z][a-z0-9+.-]*:", "i").is_match(raw) {
        return None;
    }
    let href = raw.split('#').next().unwrap_or("").split('?').next().unwrap_or("");
    let href = js::decode_uri_component(href).unwrap_or_else(|| href.to_owned());
    (!href.is_empty()).then(|| href.replace('\\', "/"))
}

pub fn link_leaf(target: &str) -> String {
    target.rsplit('/').next().unwrap_or("").to_lowercase()
}

pub fn stem_of(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    }
}

pub fn web_link_target(text: &str) -> Option<String> {
    let mut section = String::new();
    for line in js::lines(text) {
        if let Some(heading) = js_regex!(r"^\s*\[([^\]]*)\]\s*$").captures(line) {
            section = js::trim(&heading[1]).to_lowercase();
            continue;
        }
        if let Some(entry) = js_regex!(r"^\s*URL\s*=\s*(.*?)\s*$", "i").captures(line)
            && section == "internetshortcut"
            && !entry[1].is_empty()
        {
            return Some(entry[1].to_owned());
        }
    }
    None
}

pub fn web_link_file_text(url: &str) -> String {
    format!("[InternetShortcut]\r\nURL={url}\r\n")
}

pub fn is_loopback_host(hostname: &str) -> bool {
    let host = hostname.to_lowercase();
    host == "localhost" || host.ends_with(".localhost") || host == "[::1]" || js_regex!(r"^127(\.\d{1,3}){3}$").is_match(&host)
}

pub fn loopback_url(raw: &str) -> Option<String> {
    let url = url::Url::parse(js::trim(raw)).ok()?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() || !is_loopback_host(url.host_str().unwrap_or("")) {
        return None;
    }
    Some(url.into())
}

pub fn web_address_from(input: &str) -> String {
    let text = js::trim(input);
    if text.is_empty() {
        return String::new();
    }
    if js_regex!(r"^\d{1,5}$").is_match(text) {
        return format!("http://localhost:{text}");
    }
    if js_regex!(r"^[a-z][a-z0-9+.-]*://", "i").is_match(text) {
        return text.to_owned();
    }
    format!("http://{text}")
}

pub fn local_page_address(input: &str) -> Option<String> {
    loopback_url(&web_address_from(input))
}

pub fn web_link_name(url: &str) -> String {
    let Ok(parsed) = url::Url::parse(url) else { return "Web page".to_owned() };
    let host = match parsed.host_str().unwrap_or("") {
        "[::1]" => "localhost",
        other => other,
    };
    match parsed.port() {
        Some(port) => format!("{host} {port}"),
        None => host.to_owned(),
    }
}

pub fn new_note_name(inner: &str) -> Option<String> {
    let name = js_regex!(r"\.(md|markdown|mdx)$", "i").replace(wiki_link_target(inner), "").into_owned();
    let plain = !name.is_empty() && !name.contains('/') && !js_regex!(r"\.[a-z0-9]{2,5}$", "i").is_match(&name);
    plain.then_some(name)
}
