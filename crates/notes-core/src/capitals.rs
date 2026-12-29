use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};

use crate::disk::{Disk, Entry};
use crate::git::GitRun;

pub(crate) type RunGit<'a> = &'a dyn Fn(&[&str], Option<&str>, &[(&str, &str)]) -> GitRun;

pub(crate) fn disk_ignores_capitals(disk: &dyn Disk, repo: &Path) -> bool {
    disk.same_entry(&repo.join(".git"), &repo.join(".GIT"))
}

pub(crate) fn index_removal(path: &str) -> String {
    format!("0 {}\t{path}", "0".repeat(40))
}

pub(crate) fn respell_index(git: RunGit<'_>, disk: &dyn Disk, tree: &Path, left_out: Option<&str>) -> Result<bool, GitRun> {
    let exclude = left_out.map(|dir| format!(":(exclude){dir}"));
    let list = |args: &[&str]| {
        let mut all = [args, &["-z", "--", "."]].concat();
        all.extend(exclude.as_deref());
        let listed = git(&all, None, &[]);
        if listed.ok() { Ok(listed.stdout) } else { Err(listed) }
    };
    let untracked = list(&["-c", "core.ignorecase=false", "ls-files", "--others"])?;
    let on_disk: HashMap<String, &str> = untracked.split('\0').filter(|rel| !rel.is_empty()).map(|rel| (rel.to_lowercase(), rel)).collect();
    if on_disk.is_empty() {
        return Ok(false);
    }
    let moves: String = list(&["ls-files", "-s"])?
        .split('\0')
        .filter_map(|entry| {
            let (blob, old) = entry.split_once('\t')?;
            let now = on_disk.get(&old.to_lowercase())?;
            disk.same_entry(&tree.join(old), &tree.join(now)).then(|| format!("{}\0{blob}\t{now}\0", index_removal(old)))
        })
        .collect();
    if moves.is_empty() {
        return Ok(false);
    }
    let moved = git(&["update-index", "-z", "--index-info"], Some(&moves), &[]);
    if moved.ok() { Ok(true) } else { Err(moved) }
}

pub(crate) fn edited_tree(git: RunGit<'_>, index: &Path, tree: &str, lines: &[String]) -> Option<String> {
    let index_text = index.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", index_text.as_str())];
    let input: String = lines.iter().map(|l| format!("{l}\0")).collect();
    let edited = (|| {
        if !git(&["read-tree", tree], None, &env).ok() {
            return None;
        }
        if !git(&["update-index", "-z", "--index-info"], Some(&input), &env).ok() {
            return None;
        }
        let written = git(&["write-tree"], None, &env);
        written.ok().then(|| written.stdout.trim().to_owned())
    })();
    let _ = std::fs::remove_file(index);
    edited
}

pub(crate) fn other_spelling<'a>(disk: &dyn Disk, parent: &Path, entries: &'a [Entry], wanted: &Path) -> Option<&'a str> {
    let name = wanted.file_name()?.to_string_lossy().to_lowercase();
    let (alike, others): (Vec<_>, Vec<_>) = entries.iter().partition(|e| e.name.to_lowercase() == name);
    alike.into_iter().chain(others).map(|e| e.name.as_str()).find(|name| disk.same_entry(&parent.join(name), wanted))
}

pub(crate) fn respell_entry(disk: &dyn Disk, parent: &Path, name: &str) -> io::Result<Option<(PathBuf, PathBuf)>> {
    let wanted = parent.join(name);
    if !disk.may_exist(&wanted) {
        return Ok(None);
    }
    let entries = disk.entries(parent)?;
    if entries.iter().any(|e| e.name == name) {
        return Ok(None);
    }
    let Some(on_disk) = other_spelling(disk, parent, &entries, &wanted).map(|name| parent.join(name)) else { return Ok(None) };
    disk.rename(&on_disk, &wanted)?;
    Ok(Some((on_disk, wanted)))
}

#[derive(Default)]
pub(crate) struct Spellings(HashMap<String, BTreeSet<String>>);

impl Spellings {
    pub(crate) fn add(&mut self, parts: &[&str]) {
        for depth in 1..=parts.len() {
            self.0.entry(parts[..depth].join("/").to_lowercase()).or_default().insert(parts[depth - 1].to_owned());
        }
    }

    pub(crate) fn has_one(&self, key: &str) -> bool {
        self.0.get(key).is_some_and(|names| names.len() == 1)
    }

    pub(crate) fn has_both(&self, key: &str) -> bool {
        self.0.get(key).is_some_and(|names| names.len() > 1)
    }

    pub(crate) fn any_has_both(&self) -> bool {
        self.0.values().any(|names| names.len() > 1)
    }

    fn first(&self, key: &str) -> Option<&String> {
        self.0.get(key).and_then(BTreeSet::first)
    }
}

pub(crate) fn one_name<'a>(ours: &'a Spellings, theirs: &'a Spellings, base: &Spellings, key: &str) -> Option<&'a String> {
    match (ours.first(key), theirs.first(key)) {
        (Some(ours), Some(name)) if base.first(key) == Some(ours) && !theirs.has_both(key) => Some(name),
        (ours, theirs) => ours.or(theirs),
    }
}

pub(crate) fn settled_name<'a>(ours: &'a Spellings, theirs: &'a Spellings, base: &Spellings, key: &str, name: &'a str) -> &'a str {
    if ours.has_both(key) || theirs.has_both(key) {
        return name;
    }
    one_name(ours, theirs, base, key).map_or(name, String::as_str)
}
