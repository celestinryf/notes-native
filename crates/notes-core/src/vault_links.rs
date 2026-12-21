use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use crate::js;
use crate::js::js_regex;
use crate::links::{link_leaf, stem_of, vault_links, wiki_link_name};
use crate::model::{Note, Vault};
use crate::store::move_home::relative;
use crate::unique::UniqueStrings;
use crate::vault_files::{path_key, resolve};

struct Member<'a> {
    note: &'a Note,
    rel: String,
    rel_stem: String,
    dir: String,
}

fn rel_path(root: &str, file: &str) -> String {
    relative(root, file).replace('\\', "/")
}

fn without_leaf<'s>(rel: &'s str, leaf: &str) -> &'s str {
    rel.strip_suffix(leaf).unwrap_or_else(|| rel.rfind('/').map_or("", |i| &rel[..=i]))
}

fn member_of<'a>(note: &'a Note, root: &str) -> Option<(Member<'a>, String, String, String)> {
    let file = note.file_path.as_deref()?;
    let rel = rel_path(root, file).to_lowercase();
    let name = link_leaf(&rel);
    let stem = stem_of(&name).to_owned();
    let rel_stem = format!("{}{stem}", without_leaf(&rel, &name));
    let dir = rel.rfind('/').map_or("", |i| &rel[..i]).to_owned();
    Some((Member { note, rel, rel_stem, dir }, name, stem, path_key(file)))
}

fn ends_at(rel: &str, name: &str) -> bool {
    rel == name || rel.strip_suffix(name).is_some_and(|head| head.ends_with('/'))
}

fn cmp16(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

pub struct VaultLinker<'a> {
    root: String,
    members: Vec<Member<'a>>,
    by_leaf: HashMap<String, Vec<usize>>,
    by_key: HashMap<String, usize>,
}

impl<'a> VaultLinker<'a> {
    pub fn new(vault: &Vault, notes: &'a [Arc<Note>]) -> Self {
        let mut linker = Self { root: vault.path.clone(), members: Vec::new(), by_leaf: HashMap::new(), by_key: HashMap::new() };
        for n in notes {
            if n.vault_id.as_deref() != Some(vault.id.as_str()) || n.is_trashed() {
                continue;
            }
            let Some((member, name, stem, key)) = member_of(n, &vault.path) else { continue };
            let at = linker.members.len();
            linker.members.push(member);
            for leaf in [name.clone(), stem].into_iter().collect::<UniqueStrings>().into_vec() {
                linker.by_leaf.entry(leaf).or_default().push(at);
            }
            linker.by_key.entry(key).or_insert(at);
        }
        linker
    }

    pub fn resolve_name(&self, source: &Note, name: &str) -> Option<&'a Note> {
        let clean = name.trim_start_matches('/');
        let mut found: Vec<&Member<'a>> = self.by_leaf.get(&link_leaf(clean)).map(|list| list.iter().map(|&i| &self.members[i]).collect()).unwrap_or_default();
        if clean.contains('/') {
            found.retain(|m| ends_at(&m.rel, clean) || ends_at(&m.rel_stem, clean));
        }
        if found.len() < 2 {
            return found.first().map(|m| m.note);
        }
        let here = member_of(source, &self.root).map(|(m, ..)| m.dir);
        let at_home = |m: &Member<'a>| here.as_deref() == Some(m.dir.as_str());
        let better = |a: &Member<'a>, b: &Member<'a>| {
            if at_home(a) != at_home(b) {
                at_home(a)
            } else if js::len16(&a.rel) != js::len16(&b.rel) {
                js::len16(&a.rel) < js::len16(&b.rel)
            } else {
                cmp16(&a.rel, &b.rel) == Ordering::Less
            }
        };
        let mut best = found[0];
        for m in found {
            if better(m, best) {
                best = m;
            }
        }
        Some(best.note)
    }

    pub fn resolve_path(&self, source: &Note, href: &str) -> Option<&'a Note> {
        let file = source.file_path.as_deref()?;
        let abs = if href.starts_with('/') {
            format!("{}/{href}", self.root)
        } else {
            let dir = Path::new(file).parent().unwrap_or_else(|| Path::new(file));
            resolve(Some(dir), href).to_string_lossy().into_owned()
        };
        self.by_key.get(&path_key(&abs)).map(|&i| self.members[i].note)
    }

    pub fn targets(&self, source: &Note) -> Vec<&'a Note> {
        let links = vault_links(&source.body);
        let names = links.names.iter().filter_map(|name| self.resolve_name(source, name));
        let paths = links.paths.iter().filter_map(|href| self.resolve_path(source, href));
        let mut out: Vec<&'a Note> = Vec::new();
        for n in names.chain(paths) {
            if !out.iter().any(|o| std::ptr::eq(*o, n)) {
                out.push(n);
            }
        }
        out
    }

    pub fn link_text(&self, source: &Note, target: &Note) -> Option<String> {
        let file = target.file_path.as_deref()?;
        if target.vault_id != source.vault_id {
            return None;
        }
        let rel = rel_path(&self.root, file);
        let name = rel.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(&rel).to_owned();
        let stem = stem_of(&name).to_owned();
        let rel_stem = format!("{}{stem}", without_leaf(&rel, &name));
        [stem, rel_stem, rel]
            .into_iter()
            .find(|text| !text.contains(['[', ']', '|', '#', '^']) && self.resolve_name(source, &wiki_link_name(text)).is_some_and(|n| std::ptr::eq(n, target)))
    }

    pub fn links_to(&self, source: &Note, target: &Note) -> bool {
        let links = vault_links(&source.body);
        links.names.iter().any(|name| self.resolve_name(source, name).is_some_and(|n| std::ptr::eq(n, target)))
            || links.paths.iter().any(|href| self.resolve_path(source, href).is_some_and(|n| std::ptr::eq(n, target)))
    }
}

pub fn link_names_of(note: &Note) -> Vec<String> {
    let (Some(_), Some(file)) = (&note.vault_id, &note.file_path) else { return Vec::new() };
    let name = link_leaf(&file.replace('\\', "/"));
    let stem = stem_of(&name).to_owned();
    [name, stem].into_iter().collect::<UniqueStrings>().into_vec()
}

pub fn name_hints(note: &Note) -> Option<Vec<String>> {
    let names = link_names_of(note);
    let first = names.first()?;
    let mut longest = "";
    for run in js_regex!(r"[^\s!-/:-@\[-`{-~]+").find_iter(stem_of(first)) {
        if js::len16(run.as_str()) > js::len16(longest) {
            longest = run.as_str();
        }
    }
    if longest.is_empty() {
        return None;
    }
    Some([longest.to_owned(), js::encode_uri_component(longest).to_lowercase()].into_iter().collect::<UniqueStrings>().into_vec())
}
