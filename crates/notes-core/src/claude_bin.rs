use std::path::{Component, Path, PathBuf};

use serde_json::Value;

#[cfg(windows)]
pub const NAMES: [&str; 3] = ["claude.exe", "claude.cmd", "claude"];
#[cfg(not(windows))]
pub const NAMES: [&str; 1] = ["claude"];

#[cfg(windows)]
pub const PNPM_NAMES: [&str; 2] = ["pnpm.exe", "pnpm.cmd"];
#[cfg(not(windows))]
pub const PNPM_NAMES: [&str; 1] = ["pnpm"];

#[cfg(windows)]
pub const NODE_NAME: &str = "node.exe";
#[cfg(not(windows))]
pub const NODE_NAME: &str = "node";

pub const API_BILLING_VARS: [&str; 5] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX", "CLAUDE_CODE_USE_FOUNDRY"];

pub const NO_REPORT: &str = "Claude Code did not report how it is signed in. Update it (claude update) and try again.";
pub const NO_OBJECT: &str = "Claude Code did not report how it is signed in.";
pub const NOT_SIGNED_IN: &str = "Claude Code is not signed in. Open a terminal, run claude, and sign in with your Claude account.";

const SHIM_PREFIXES: [&str; 5] = ["%~dp0%", "%~dp0", "%dp0%", "%dp0", "$basedir"];
const SCRIPT_EXTENSIONS: [&str; 3] = ["js", "cjs", "mjs"];
const SHIM_EXTENSIONS: [&str; 4] = ["exe", "js", "cjs", "mjs"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub file: PathBuf,
    pub is_script: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub file: PathBuf,
    pub args: Vec<String>,
}

fn exists(p: &Path) -> bool {
    p.is_file()
}

fn extension(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in p.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(part);
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn ends_with_extension(text: &str) -> bool {
    SHIM_EXTENSIONS.iter().any(|ext| {
        let dotted = format!(".{ext}");
        text.len() >= dotted.len() && text.get(text.len() - dotted.len()..).is_some_and(|tail| tail.eq_ignore_ascii_case(&dotted))
    })
}

fn closes_target(next: Option<char>) -> bool {
    next.is_none_or(|c| c == '"' || c == ')' || c.is_whitespace())
}

fn shim_targets(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut from = 0;
    while from < text.len() {
        let Some((start, prefix)) =
            (from..text.len()).filter(|i| text.is_char_boundary(*i)).find_map(|i| SHIM_PREFIXES.iter().find(|p| starts_with_ignoring_case(&text[i..], p)).map(|p| (i, *p)))
        else {
            break;
        };
        let body_start = start + prefix.len();
        let mut end = None;
        for (offset, c) in text[body_start..].char_indices() {
            if c == '"' || c == '\r' || c == '\n' {
                break;
            }
            let upto = body_start + offset + c.len_utf8();
            if ends_with_extension(&text[body_start..upto]) && closes_target(text[upto..].chars().next()) {
                end = Some(upto);
                break;
            }
        }
        match end {
            Some(upto) => {
                found.push(text[start..upto].to_owned());
                from = upto;
            }
            None => from = body_start,
        }
    }
    found
}

fn strip_prefix(target: &str) -> &str {
    let rest = SHIM_PREFIXES.iter().find(|p| starts_with_ignoring_case(target, p)).map_or(target, |p| &target[p.len()..]);
    rest.strip_prefix(['\\', '/']).unwrap_or(rest)
}

fn is_node(p: &Path) -> bool {
    p.file_name().is_some_and(|name| {
        let name = name.to_string_lossy().to_ascii_lowercase();
        name == "node" || name == "node.exe"
    })
}

pub fn shim_target(shim: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(shim).ok()?;
    let dir = shim.parent()?;
    for target in shim_targets(&text) {
        let relative: PathBuf = strip_prefix(&target).split(['\\', '/']).filter(|part| !part.is_empty()).collect();
        let full = normalize(&dir.join(relative));
        if is_node(&full) {
            continue;
        }
        if exists(&full) {
            return Some(full);
        }
    }
    None
}

fn is_shell_shim(p: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(p) else { return false };
    (text.starts_with("#!/bin/sh\n") || text.starts_with("#!/bin/sh\r\n")) && !shim_targets(&text).is_empty()
}

fn spec_for(p: Option<PathBuf>) -> Option<Spec> {
    let p = p.filter(|p| exists(p))?;
    let ext = extension(&p);
    if SCRIPT_EXTENSIONS.contains(&ext.as_str()) {
        return Some(Spec { file: p, is_script: true });
    }
    let batch = ext == "cmd" || ext == "bat";
    if ext == "exe" || (!cfg!(windows) && !batch) {
        if !cfg!(windows) && is_shell_shim(&p) {
            return spec_for(shim_target(&p));
        }
        return Some(Spec { file: p, is_script: false });
    }
    if batch {
        return spec_for(shim_target(&p));
    }
    None
}

pub fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH").map(|path| std::env::split_paths(&path).filter(|d| !d.as_os_str().is_empty()).collect()).unwrap_or_default()
}

pub fn home_dir() -> Option<PathBuf> {
    ["USERPROFILE", "HOME"].iter().filter_map(std::env::var_os).find(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn resolve_executable(names: &[&str], override_path: Option<&Path>, dirs: &[PathBuf]) -> Option<Spec> {
    if let Some(given) = override_path {
        return spec_for(Some(std::path::absolute(given).unwrap_or_else(|_| given.to_path_buf())));
    }
    dirs.iter().filter(|d| !d.as_os_str().is_empty()).find_map(|d| names.iter().find_map(|n| spec_for(Some(d.join(n)))))
}

pub fn resolve_claude(override_path: Option<&Path>, dirs: &[PathBuf], home: Option<&Path>) -> Option<Spec> {
    if override_path.is_some() {
        return resolve_executable(&NAMES, override_path, &[]);
    }
    let mut dirs = dirs.to_vec();
    if let Some(home) = home.filter(|h| !h.as_os_str().is_empty()) {
        dirs.push(home.join(".local").join("bin"));
    }
    resolve_executable(&NAMES, None, &dirs)
}

pub fn resolve_node(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().filter(|d| !d.as_os_str().is_empty()).map(|d| d.join(NODE_NAME)).find(|p| exists(p))
}

pub fn resolve_npm(node: &Path) -> Option<Launch> {
    let cli = node.parent()?.join("node_modules").join("npm").join("bin").join("npm-cli.js");
    exists(&cli).then(|| Launch { file: node.to_path_buf(), args: vec![cli.to_string_lossy().into_owned()] })
}

fn pnpm_home_dirs(env: &[(String, String)]) -> Vec<PathBuf> {
    let var = |name: &str| env.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()).filter(|v| !v.is_empty());
    let homes = [var("PNPM_HOME").map(PathBuf::from), var("LOCALAPPDATA").map(|l| PathBuf::from(l).join("pnpm"))];
    homes.into_iter().flatten().flat_map(|home| [home.join("bin"), home]).collect()
}

pub fn resolve_pnpm(node: &Path, dirs: &[PathBuf], env: &[(String, String)]) -> Option<Launch> {
    let mut all = dirs.to_vec();
    all.extend(pnpm_home_dirs(env));
    let spec = resolve_executable(&PNPM_NAMES, None, &all)?;
    launch_spec(&spec, &[], Some(node))
}

pub fn launch_spec(spec: &Spec, args: &[String], node: Option<&Path>) -> Option<Launch> {
    if !spec.is_script {
        return Some(Launch { file: spec.file.clone(), args: args.to_vec() });
    }
    let node = node?;
    Some(Launch { file: node.to_path_buf(), args: std::iter::once(spec.file.to_string_lossy().into_owned()).chain(args.iter().cloned()).collect() })
}

pub fn subscription_env(env: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    env.into_iter().filter(|(k, _)| !API_BILLING_VARS.iter().any(|v| k.eq_ignore_ascii_case(v))).collect()
}

fn shown(value: Option<&Value>, fallback: &str) -> String {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => fallback.to_owned(),
        Some(Value::String(s)) if s.is_empty() => fallback.to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(_) => true,
    }
}

pub fn check_subscription_auth(text: &str) -> Result<Option<String>, String> {
    let Ok(parsed) = serde_json::from_str::<Value>(text.trim()) else { return Err(NO_REPORT.to_owned()) };
    let s = match &parsed {
        Value::Object(map) => map,
        Value::Array(_) => return Err(NOT_SIGNED_IN.to_owned()),
        _ => return Err(NO_OBJECT.to_owned()),
    };
    if !truthy(s.get("loggedIn")) {
        return Err(NOT_SIGNED_IN.to_owned());
    }
    if s.get("authMethod").and_then(Value::as_str) != Some("claude.ai") {
        return Err(format!(
            "Claude Code is signed in with {}, which bills API credits. Run claude, then /login with your Claude account.",
            shown(s.get("authMethod"), "an API key")
        ));
    }
    if truthy(s.get("apiProvider")) && s.get("apiProvider").and_then(Value::as_str) != Some("firstParty") {
        return Err(format!("Claude Code is set to use {}, which bills that provider. Remove that setting to use your Claude subscription.", shown(s.get("apiProvider"), "")));
    }
    Ok(s.get("subscriptionType").and_then(Value::as_str).filter(|p| !p.is_empty()).map(str::to_owned))
}
