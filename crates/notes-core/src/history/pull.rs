use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::disk::{Disk, Stamp};
use crate::git::{AUTHOR, Git, GitCode, GitRun, RunOptions};
use crate::js::js_regex;

const REMOTE_REF: &str = "refs/remotes/origin/main";
const MAX_BLOB_BYTES: usize = 256 * 1024 * 1024;
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
const LONG_TIMEOUT: Duration = Duration::from_secs(120);

pub struct PullContext<'a> {
    pub git: &'a Git,
    pub dir: &'a Path,
    pub git_dir: &'a Path,
    pub tree: &'a Path,
    pub now: i64,
    pub disk: &'a dyn Disk,
    pub discard: &'a dyn Fn(&Path) -> std::io::Result<()>,
    pub env: &'a [(&'a str, &'a str)],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pulled {
    pub changed: Vec<String>,
    pub copies: Vec<String>,
    pub merged: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullFailure {
    pub error: String,
    pub written: Vec<String>,
}

impl PullFailure {
    fn plain(error: impl Into<String>) -> Self {
        Self { error: error.into(), written: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageEntry {
    pub mode: String,
    pub oid: String,
    pub stage: u8,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeChange {
    pub path: String,
    pub old_oid: Option<String>,
    pub new_oid: Option<String>,
    pub mode: String,
}

fn is_tracked(rel: &str) -> bool {
    rel != "notes.json" && !rel.split('/').next().unwrap_or_default().starts_with('.')
}

fn is_zero(oid: &str) -> bool {
    !oid.is_empty() && oid.bytes().all(|b| b == b'0')
}

impl PullContext<'_> {
    fn run(&self, args: &[&str], timeout: Option<Duration>, input: Option<&str>, env: &[(&str, &str)]) -> GitRun {
        self.git.run(args, self.dir, RunOptions { timeout, input, env })
    }

    fn commit_of(&self, reference: &str) -> Option<String> {
        let spec = format!("{reference}^{{commit}}");
        let r = self.run(&["rev-parse", "--verify", "-q", &spec], None, None, &[]);
        r.ok().then(|| r.stdout.trim().to_owned())
    }

    fn is_ancestor(&self, older: &str, newer: &str) -> bool {
        self.run(&["merge-base", "--is-ancestor", older, newer], None, None, &[]).ok()
    }

    fn abs(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.tree.to_path_buf(), |path, part| path.join(part))
    }
}

pub fn stamp_of(at: i64) -> String {
    let zone = jiff::tz::TimeZone::system();
    jiff::Timestamp::from_millisecond(at).map_or_else(|_| "1970-01-01 00-00".to_owned(), |t| t.to_zoned_datetime(zone).strftime("%Y-%m-%d %H-%M").to_string())
}

pub fn conflict_name(rel: &str, stamp: &str, taken: &mut dyn FnMut(&str) -> std::io::Result<bool>) -> std::io::Result<String> {
    let (dir, base) = rel.rfind('/').map_or(("", rel), |slash| (&rel[..=slash], &rel[slash + 1..]));
    let (stem, ext) = match base.rfind('.') {
        Some(dot) if dot > 0 => (&base[..dot], &base[dot..]),
        _ => (base, ""),
    };
    let mut candidate = format!("{dir}{stem} (conflict {stamp}){ext}");
    let mut n = 2;
    while taken(&candidate)? {
        candidate = format!("{dir}{stem} (conflict {stamp} {n}){ext}");
        n += 1;
    }
    Ok(candidate)
}

pub fn parse_merge_tree(out: &str) -> (String, Vec<StageEntry>) {
    let tokens: Vec<&str> = out.split('\0').collect();
    let entries = tokens
        .iter()
        .skip(1)
        .take_while(|t| !t.is_empty())
        .filter_map(|t| js_regex!(r"^(\d+) ([0-9a-f]+) (\d)\t([\s\S]+)$").captures(t))
        .map(|m| StageEntry { mode: m[1].to_owned(), oid: m[2].to_owned(), stage: m[3].parse().unwrap_or(0), path: m[4].to_owned() })
        .collect();
    (tokens[0].trim().to_owned(), entries)
}

pub fn parse_diff_tree(out: &str) -> Vec<TreeChange> {
    let tokens: Vec<&str> = out.split('\0').collect();
    let mut changes = Vec::new();
    let mut i = 0;
    while i + 1 < tokens.len() {
        if let Some(m) = js_regex!(r"^:(\d+) (\d+) ([0-9a-f]+) ([0-9a-f]+) ([A-Z])").captures(tokens[i]) {
            let gone = is_zero(&m[4]);
            changes.push(TreeChange {
                path: tokens[i + 1].to_owned(),
                old_oid: (!is_zero(&m[3])).then(|| m[3].to_owned()),
                new_oid: (!gone).then(|| m[4].to_owned()),
                mode: if gone { m[1].to_owned() } else { m[2].to_owned() },
            });
        }
        i += 2;
    }
    changes
}

fn parse_ls_tree(out: &str) -> Vec<TreeChange> {
    out.split('\0')
        .filter_map(|line| js_regex!(r"^(\d+) blob ([0-9a-f]+)\t([\s\S]+)$").captures(line))
        .map(|m| TreeChange { path: m[3].to_owned(), old_oid: None, new_oid: Some(m[2].to_owned()), mode: m[1].to_owned() })
        .collect()
}

fn tree_paths(ctx: &PullContext<'_>, tree: &str) -> HashSet<String> {
    let r = ctx.run(&["ls-tree", "-r", "-z", "--name-only", tree], Some(LIST_TIMEOUT), None, &[]);
    if r.ok() { r.stdout.split('\0').filter(|p| !p.is_empty()).map(str::to_lowercase).collect() } else { HashSet::new() }
}

#[derive(Default)]
struct Sides {
    ours: Option<StageEntry>,
    theirs: Option<StageEntry>,
}

fn unsettled() -> PullFailure {
    PullFailure::plain("could not settle the conflicts")
}

fn free_copy_name(ctx: &PullContext<'_>, rel: &str, stamp: &str, taken: &HashSet<String>) -> Result<String, PullFailure> {
    conflict_name(rel, stamp, &mut |c| Ok(taken.contains(&c.to_lowercase()) || ctx.disk.exists(&ctx.abs(c))?)).map_err(|e| PullFailure::plain(io_text(&e)))
}

fn resolve_conflicts(ctx: &PullContext<'_>, merged_tree: &str, entries: &[StageEntry], stamp: &str) -> Result<(String, Vec<String>), PullFailure> {
    let mut sides: Vec<(String, Sides)> = Vec::new();
    for e in entries {
        let at = match sides.iter().position(|(p, _)| *p == e.path) {
            Some(at) => at,
            None => {
                sides.push((e.path.clone(), Sides::default()));
                sides.len() - 1
            }
        };
        match e.stage {
            2 => sides[at].1.ours = Some(e.clone()),
            3 => sides[at].1.theirs = Some(e.clone()),
            _ => {}
        }
    }
    let mut taken = tree_paths(ctx, merged_tree);
    let mut lines: Vec<String> = Vec::new();
    let mut copies: Vec<String> = Vec::new();
    for (rel, Sides { ours, theirs }) in &sides {
        let Some(keep) = ours.as_ref().or(theirs.as_ref()) else {
            lines.push(format!("0 {}\t{rel}", "0".repeat(40)));
            continue;
        };
        lines.push(format!("{} {} 0\t{rel}", keep.mode, keep.oid));
        if let (Some(ours), Some(theirs)) = (ours, theirs)
            && ours.oid != theirs.oid
            && is_tracked(rel)
        {
            let copy = free_copy_name(ctx, rel, stamp, &taken)?;
            taken.insert(copy.to_lowercase());
            lines.push(format!("{} {} 0\t{copy}", theirs.mode, theirs.oid));
            copies.push(copy);
        }
    }
    edited_tree(ctx, merged_tree, &lines).map(|tree| (tree, copies)).ok_or_else(unsettled)
}

fn edited_tree(ctx: &PullContext<'_>, tree: &str, lines: &[String]) -> Option<String> {
    let index = ctx.git_dir.join("notes-sync-index");
    let index_text = index.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", index_text.as_str())];
    let input: String = lines.iter().map(|l| format!("{l}\0")).collect();
    let edited = (|| {
        if !ctx.run(&["read-tree", tree], Some(LIST_TIMEOUT), None, &env).ok() {
            return None;
        }
        if !ctx.run(&["update-index", "-z", "--index-info"], Some(LIST_TIMEOUT), Some(&input), &env).ok() {
            return None;
        }
        let written = ctx.run(&["write-tree"], Some(LIST_TIMEOUT), None, &env);
        written.ok().then(|| written.stdout.trim().to_owned())
    })();
    let _ = std::fs::remove_file(&index);
    edited
}

fn files_of(ctx: &PullContext<'_>, tree: &str) -> Option<Vec<TreeChange>> {
    let r = ctx.run(&["ls-tree", "-r", "-z", tree], Some(LONG_TIMEOUT), None, &[]);
    r.ok().then(|| parse_ls_tree(&r.stdout))
}

#[derive(Default)]
struct Names {
    files: HashSet<String>,
    notes: HashMap<String, Vec<String>>,
    folders: HashMap<String, BTreeSet<String>>,
}

impl Names {
    fn of(files: &[TreeChange]) -> Self {
        let mut names = Self::default();
        for file in files {
            let parts: Vec<&str> = file.path.split('/').collect();
            for depth in 1..parts.len() {
                names.folders.entry(parts[..depth].join("/").to_lowercase()).or_default().insert(parts[depth - 1].to_owned());
            }
            names.notes.entry(file.path.to_lowercase()).or_default().extend(file.new_oid.clone());
            names.files.insert(file.path.clone());
        }
        names
    }

    fn folder(&self, key: &str) -> Option<&String> {
        self.folders.get(key).and_then(BTreeSet::first)
    }

    fn only_text(&self, key: &str) -> Option<&String> {
        self.notes.get(key).filter(|texts| texts.len() == 1).map(|texts| &texts[0])
    }

    fn has_both(&self, key: &str) -> bool {
        self.folders.get(key).is_some_and(|spellings| spellings.len() > 1)
    }
}

struct OneNote {
    keep: String,
    copy: Option<String>,
}

struct Sided {
    ours: Names,
    theirs: Names,
    base: Names,
}

impl Sided {
    fn folder_name<'a>(&'a self, key: &str, name: &'a str) -> &'a str {
        if self.ours.has_both(key) || self.theirs.has_both(key) {
            return name;
        }
        match (self.ours.folder(key), self.theirs.folder(key)) {
            (Some(ours), Some(theirs)) if self.base.folder(key) == Some(ours) => theirs,
            (Some(ours), _) => ours,
            (None, Some(theirs)) => theirs,
            (None, None) => name,
        }
    }

    fn settled_path(&self, ctx: &PullContext<'_>, path: &str) -> String {
        let parts: Vec<&str> = path.split('/').collect();
        let mut settled = String::new();
        let mut parents_match = true;
        for (i, name) in parts[..parts.len() - 1].iter().enumerate() {
            let key = parts[..=i].join("/").to_lowercase();
            let wanted = self.folder_name(&key, name);
            parents_match &= self.base.folders.get(&key).is_some_and(|spellings| spellings.len() == 1) && !self.ours.has_both(&key) && !self.theirs.has_both(&key);
            let same = parents_match || ctx.disk.same_entry(&ctx.abs(&format!("{settled}{name}")), &ctx.abs(&format!("{settled}{wanted}")));
            settled += if same { wanted } else { name };
            settled.push('/');
        }
        settled + parts[parts.len() - 1]
    }

    fn one_note(&self, key: &str, merged: &Names) -> Option<OneNote> {
        let (ours, theirs, base) = (self.ours.only_text(key)?, self.theirs.only_text(key)?, self.base.only_text(key)?);
        let texts = merged.notes.get(key)?;
        let is_version = texts.iter().all(|t| [ours, theirs, base].contains(&t)) || texts.iter().all(|t| *t == texts[0]);
        if !is_version {
            return None;
        }
        if ours == base {
            return Some(OneNote { keep: theirs.clone(), copy: None });
        }
        Some(OneNote { keep: ours.clone(), copy: (theirs != ours && theirs != base).then(|| theirs.clone()) })
    }

    fn rank(&self, path: &str) -> (bool, bool) {
        (!self.ours.files.contains(path), self.theirs.files.contains(path))
    }

    fn side_by_side(&self, a: &str, b: &str) -> bool {
        [&self.ours, &self.theirs].iter().any(|side| side.files.contains(a) && side.files.contains(b))
    }
}

fn settle_spellings(ctx: &PullContext<'_>, merged_tree: &str, mut copies: Vec<String>, ours: &str, theirs: &str, stamp: &str) -> Result<(String, Vec<String>), PullFailure> {
    let names = |tree: &str| files_of(ctx, tree).map(|files| Names::of(&files)).ok_or_else(unsettled);
    let base = ctx.run(&["merge-base", ours, theirs], None, None, &[]);
    let base = if base.ok() { names(base.stdout.trim())? } else { Names::default() };
    let sides = Sided { ours: names(ours)?, theirs: names(theirs)?, base };
    let mut files = files_of(ctx, merged_tree).ok_or_else(unsettled)?;
    files.retain(|f| is_tracked(&f.path));
    let settled: Vec<String> = files.iter().map(|f| sides.settled_path(ctx, &f.path)).collect();
    let merged = Names::of(&files);
    let mut kept: HashMap<String, usize> = HashMap::new();
    let mut holders: HashMap<&String, usize> = HashMap::new();
    for (i, path) in settled.iter().enumerate() {
        for keep in [kept.entry(path.to_lowercase()).or_insert(i), holders.entry(path).or_insert(i)] {
            if sides.rank(&files[i].path) < sides.rank(&files[*keep].path) {
                *keep = i;
            }
        }
    }
    let mut taken: HashSet<String> = kept.keys().cloned().collect();
    let mut copied: HashSet<(String, String)> = HashSet::new();
    let (mut removed, mut added, mut keeps): (Vec<String>, Vec<String>, Vec<String>) = Default::default();
    for copy in &mut copies {
        if let Some(i) = files.iter().position(|f| f.path == *copy) {
            copy.clone_from(&settled[i]);
        }
    }
    for (i, file) in files.iter().enumerate() {
        let key = settled[i].to_lowercase();
        let texts = sides.one_note(&key, &merged);
        let holder = holders[&settled[i]];
        let at = if texts.is_none() && holder != i { holder } else { kept[&key] };
        let (keep, keep_path) = (&files[at], &settled[at]);
        let is_double = i != at
            && (settled[i] == *keep_path || !sides.side_by_side(&keep.path, &file.path) && (texts.is_some() || ctx.disk.same_entry(&ctx.abs(&keep.path), &ctx.abs(&file.path))));
        if !is_double && settled[i] == file.path {
            continue;
        }
        removed.push(format!("0 {}\t{}", "0".repeat(40), file.path));
        if !is_double {
            added.push(format!("{} {} 0\t{}", file.mode, file.new_oid.as_deref().ok_or_else(unsettled)?, settled[i]));
            continue;
        }
        let other = match texts {
            Some(texts) => {
                keeps.push(format!("{} {} 0\t{keep_path}", keep.mode, texts.keep));
                texts.copy
            }
            None => file.new_oid.clone().filter(|_| file.new_oid != keep.new_oid),
        };
        let Some(other) = other else { continue };
        if !copied.insert((key, other.clone())) {
            continue;
        }
        let copy = free_copy_name(ctx, keep_path, stamp, &taken)?;
        taken.insert(copy.to_lowercase());
        added.push(format!("{} {other} 0\t{copy}", file.mode));
        copies.push(copy);
    }
    if removed.is_empty() {
        return Ok((merged_tree.to_owned(), copies));
    }
    removed.extend(added);
    removed.extend(keeps);
    edited_tree(ctx, merged_tree, &removed).map(|tree| (tree, copies)).ok_or_else(unsettled)
}

#[derive(Clone, Debug)]
struct Look {
    oid: String,
    stamp: Stamp,
}

fn look_at_files(ctx: &PullContext<'_>, files: &[PathBuf]) -> Result<Vec<(PathBuf, Look)>, String> {
    let present: Vec<(&PathBuf, Stamp)> = files.iter().filter_map(|f| ctx.disk.stamp(f).map(|s| (f, s))).collect();
    if present.is_empty() {
        return Ok(Vec::new());
    }
    let input: String = present.iter().map(|(f, _)| format!("{}\n", f.display())).collect();
    let r = ctx.run(&["hash-object", "--no-filters", "--stdin-paths"], Some(LONG_TIMEOUT), Some(&input), &[]);
    if !r.ok() {
        return Err(format!("could not read the notes folder: {}", r.error.unwrap_or_default()));
    }
    let got: Vec<&str> = js_regex!(r"\r?\n").split(&r.stdout).filter(|l| js_regex!(r"^[0-9a-f]{40,64}$").is_match(l)).collect();
    Ok(present.into_iter().zip(got).map(|((f, stamp), oid)| (f.clone(), Look { oid: oid.to_owned(), stamp })).collect())
}

fn still_as_looked(disk: &dyn Disk, file: &Path, look: Option<&Look>) -> bool {
    match look {
        None => !disk.may_exist(file),
        Some(look) => disk.stamp(file).is_some_and(|s| s.mtime_ms == look.stamp.mtime_ms && s.size == look.stamp.size),
    }
}

fn side_path(file: &Path, tag: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(format!(".{tag}-{}.tmp", std::process::id()));
    PathBuf::from(name)
}

fn write_if_still(disk: &dyn Disk, file: &Path, data: &[u8], look: Option<&Look>) -> std::io::Result<bool> {
    if let Some(parent) = file.parent() {
        disk.create_dir_all(parent)?;
    }
    let tmp = side_path(file, "notes-sync");
    if let Err(err) = disk.write_in_place(&tmp, data) {
        let _ = disk.remove(&tmp);
        return Err(err);
    }
    if !still_as_looked(disk, file, look) {
        let _ = disk.remove(&tmp);
        return Ok(false);
    }
    if let Err(err) = disk.rename(&tmp, file) {
        let _ = disk.remove(&tmp);
        return Err(err);
    }
    Ok(true)
}

fn unpark(disk: &dyn Disk, parked: &Path, from: &Path) {
    if disk.may_exist(from) {
        let _ = disk.remove(parked);
    } else {
        let _ = disk.rename(parked, from);
    }
}

fn rename_by_case(disk: &dyn Disk, from: &Path, to: &Path, data: &[u8]) -> std::io::Result<bool> {
    let parked = side_path(from, "notes-case");
    disk.rename(from, &parked)?;
    let written = match write_if_still(disk, to, data, None) {
        Ok(written) => written,
        Err(err) => {
            unpark(disk, &parked, from);
            return Err(err);
        }
    };
    if !written {
        unpark(disk, &parked, from);
        return Ok(false);
    }
    let _ = disk.remove(&parked);
    Ok(true)
}

fn respell_folders(ctx: &PullContext<'_>, changes: &[&TreeChange]) -> std::io::Result<()> {
    let folders: BTreeSet<&str> = changes.iter().filter(|c| c.new_oid.is_some()).filter_map(|c| c.path.rsplit_once('/')).map(|(folder, _)| folder).collect();
    let mut settled: HashSet<PathBuf> = HashSet::new();
    for folder in folders {
        let mut parent = ctx.tree.to_path_buf();
        for name in folder.split('/') {
            let wanted = parent.join(name);
            if settled.insert(wanted.clone()) {
                respell_folder(ctx.disk, &parent, name)?;
            }
            parent = wanted;
        }
    }
    Ok(())
}

fn respell_folder(disk: &dyn Disk, parent: &Path, name: &str) -> std::io::Result<()> {
    let wanted = parent.join(name);
    if !disk.is_dir(&wanted) {
        return Ok(());
    }
    let entries = disk.entries(parent)?;
    if entries.iter().any(|e| e.name == name) {
        return Ok(());
    }
    match entries.iter().map(|e| parent.join(&e.name)).find(|on_disk| disk.same_entry(on_disk, &wanted)) {
        Some(on_disk) => disk.rename(&on_disk, &wanted),
        None => Ok(()),
    }
}

fn write_copy(ctx: &PullContext<'_>, file: &Path, data: &[u8], stamp: &str) -> std::io::Result<String> {
    let dir = file.parent().unwrap_or(ctx.tree);
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let copy = dir.join(conflict_name(&name, stamp, &mut |c| ctx.disk.exists(&dir.join(c)))?);
    write_if_still(ctx.disk, &copy, data, None)?;
    let rel = copy.strip_prefix(ctx.tree).unwrap_or(&copy);
    Ok(rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"))
}

fn blob_of(ctx: &PullContext<'_>, c: &TreeChange) -> Result<Vec<u8>, String> {
    c.new_oid
        .as_deref()
        .and_then(|oid| ctx.git.run_bytes(&["cat-file", "blob", oid], ctx.dir, MAX_BLOB_BYTES))
        .ok_or_else(|| format!("could not read {} from the repository", c.path))
}

struct Applied {
    changed: Vec<String>,
    copies: Vec<String>,
}

impl Applied {
    fn failure(&self, error: String) -> PullFailure {
        PullFailure { error, written: self.changed.iter().chain(&self.copies).cloned().collect() }
    }
}

fn io_text(err: &std::io::Error) -> String {
    err.to_string()
}

fn with_survivors(ctx: &PullContext<'_>, mut changes: Vec<TreeChange>, target: &str) -> Option<Vec<TreeChange>> {
    changes.retain(|c| is_tracked(&c.path));
    let arriving: HashSet<String> = changes.iter().filter(|c| c.new_oid.is_some()).map(|c| c.path.to_lowercase()).collect();
    let lone: Vec<String> = changes.iter().filter(|c| c.new_oid.is_none() && !arriving.contains(&c.path.to_lowercase())).map(|c| c.path.clone()).collect();
    if lone.is_empty() {
        return Some(changes);
    }
    let mut left: HashMap<String, Vec<TreeChange>> = HashMap::new();
    for file in files_of(ctx, target)? {
        left.entry(file.path.to_lowercase()).or_default().push(file);
    }
    let survivor = |gone: &String| left.get(&gone.to_lowercase())?.iter().find(|f| ctx.disk.same_entry(&ctx.abs(&f.path), &ctx.abs(gone))).cloned();
    let survivors: Vec<TreeChange> = lone.iter().filter_map(survivor).collect();
    let mut listed: HashSet<String> = HashSet::new();
    changes.extend(survivors.into_iter().filter(|f| listed.insert(f.path.clone())));
    Some(changes)
}

fn apply_changes(ctx: &PullContext<'_>, changes: &[TreeChange], stamp: &str) -> Result<Applied, PullFailure> {
    let relevant: Vec<&TreeChange> = changes.iter().collect();
    let looks = look_at_files(ctx, &relevant.iter().map(|c| ctx.abs(&c.path)).collect::<Vec<_>>()).map_err(PullFailure::plain)?;
    let look_of = |file: &Path| looks.iter().find(|(f, _)| f == file).map(|(_, l)| l.clone());
    let mut groups: Vec<(String, Vec<&TreeChange>)> = Vec::new();
    for c in &relevant {
        let key = c.path.to_lowercase();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, group)) => group.push(c),
            None => groups.push((key, vec![c])),
        }
    }
    let mut applied = Applied { changed: Vec::new(), copies: Vec::new() };
    respell_folders(ctx, &relevant).map_err(|e| applied.failure(io_text(&e)))?;
    let same = |one: &TreeChange, other: &TreeChange| ctx.disk.same_entry(&ctx.abs(&one.path), &ctx.abs(&other.path));
    let is_as_committed = |c: &TreeChange| look_of(&ctx.abs(&c.path)).map(|l| l.oid) == c.old_oid;
    for (_, group) in &groups {
        let (mut leaving, arrivals): (Vec<&TreeChange>, Vec<&TreeChange>) = group.iter().partition(|c| c.new_oid.is_none());
        let mut placed: Vec<&TreeChange> = Vec::new();
        for arriving in arrivals {
            let to = ctx.abs(&arriving.path);
            let data = blob_of(ctx, arriving).map_err(|e| applied.failure(e))?;
            if let Some(twin) = placed.iter().find(|c| same(c, arriving)) {
                if twin.new_oid != arriving.new_oid {
                    let copy = write_copy(ctx, &to, &data, stamp).map_err(|e| applied.failure(io_text(&e)))?;
                    applied.copies.push(copy);
                }
                continue;
            }
            placed.push(arriving);
            let is_new_name = arriving.old_oid.is_none() && !ctx.disk.may_exist(&to);
            let gone = leaving.iter().position(|c| is_as_committed(c) && (is_new_name || same(c, arriving))).map(|i| ctx.abs(&leaving.remove(i).path));
            let look = look_of(gone.as_deref().unwrap_or(&to));
            let moved = match &gone {
                Some(from) => still_as_looked(ctx.disk, from, look.as_ref()) && rename_by_case(ctx.disk, from, &to, &data).map_err(|e| applied.failure(io_text(&e)))?,
                None if look.as_ref().is_some_and(|l| Some(&l.oid) == arriving.new_oid.as_ref()) => continue,
                None => is_as_committed(arriving) && write_if_still(ctx.disk, &to, &data, look.as_ref()).map_err(|e| applied.failure(io_text(&e)))?,
            };
            if moved {
                applied.changed.push(arriving.path.clone());
            } else {
                let copy = write_copy(ctx, &to, &data, stamp).map_err(|e| applied.failure(io_text(&e)))?;
                applied.copies.push(copy);
            }
        }
        for gone in leaving {
            let file = ctx.abs(&gone.path);
            if !is_as_committed(gone) || placed.iter().any(|c| same(c, gone)) || !still_as_looked(ctx.disk, &file, look_of(&file).as_ref()) {
                continue;
            }
            (ctx.discard)(&file).map_err(|e| applied.failure(io_text(&e)))?;
            applied.changed.push(gone.path.clone());
        }
    }
    Ok(applied)
}

enum Fetched {
    Empty,
    Fetched,
}

fn fetch_remote(ctx: &PullContext<'_>) -> Result<Fetched, String> {
    let spec = format!("+refs/heads/main:{REMOTE_REF}");
    let r = ctx.run(&["fetch", "-q", "origin", &spec], Some(LONG_TIMEOUT), None, ctx.env);
    if r.ok() {
        return Ok(Fetched::Fetched);
    }
    let error = r.error.unwrap_or_default();
    if js_regex!(r"couldn't find remote ref|could not find remote ref", "i").is_match(&error) {
        return Ok(Fetched::Empty);
    }
    Err(if error.is_empty() { "fetch failed".to_owned() } else { error })
}

fn or_text(error: Option<String>, fallback: &str) -> String {
    error.filter(|e| !e.is_empty()).unwrap_or_else(|| fallback.to_owned())
}

pub fn pull_into(ctx: &PullContext<'_>) -> Result<Pulled, PullFailure> {
    if matches!(fetch_remote(ctx).map_err(PullFailure::plain)?, Fetched::Empty) {
        return Ok(Pulled::default());
    }
    let Some(theirs) = ctx.commit_of(REMOTE_REF) else { return Ok(Pulled::default()) };
    let ours = ctx.commit_of("HEAD");
    if ours.as_deref() == Some(theirs.as_str()) || ours.as_deref().is_some_and(|o| ctx.is_ancestor(&theirs, o)) {
        return Ok(Pulled::default());
    }
    let stamp = stamp_of(ctx.now);
    let mut target = theirs.clone();
    let mut merged = false;
    let mut merge_copies: Vec<String> = Vec::new();
    if let Some(ours) = ours.as_deref()
        && !ctx.is_ancestor(ours, &theirs)
    {
        let m = ctx.run(&["merge-tree", "--write-tree", "-z", "--allow-unrelated-histories", ours, &theirs], Some(LONG_TIMEOUT), None, &[]);
        if !matches!(m.code, GitCode::Exit(0 | 1)) {
            let error = m.error.unwrap_or_default();
            return Err(PullFailure::plain(if js_regex!(r"write-tree|unknown option", "i").is_match(&error) {
                "this git is too old to merge (Notes needs git 2.41 or newer)".to_owned()
            } else {
                or_text(Some(error), "merge failed")
            }));
        }
        let (tree, entries) = parse_merge_tree(&m.stdout);
        if !js_regex!(r"^[0-9a-f]{40,64}$").is_match(&tree) {
            return Err(PullFailure::plain(format!("merge failed: {}", or_text(m.error, "no tree"))));
        }
        let (tree, copies) = if entries.is_empty() { (tree, Vec::new()) } else { resolve_conflicts(ctx, &tree, &entries, &stamp)? };
        let (tree, copies) = settle_spellings(ctx, &tree, copies, ours, &theirs, &stamp)?;
        let message = format!("sync {stamp}");
        let mut args: Vec<&str> = AUTHOR.to_vec();
        args.extend(["commit-tree", &tree, "-p", ours, "-p", &theirs, "-m", &message]);
        let commit = ctx.run(&args, Some(LIST_TIMEOUT), None, &[]);
        if !commit.ok() {
            return Err(PullFailure::plain(or_text(commit.error, "could not record the merge")));
        }
        target = commit.stdout.trim().to_owned();
        merged = true;
        merge_copies = copies;
    }
    let diff = match ours.as_deref() {
        Some(ours) => ctx.run(&["diff-tree", "-r", "-z", "--no-renames", "--raw", ours, &target], Some(LONG_TIMEOUT), None, &[]),
        None => ctx.run(&["ls-tree", "-r", "-z", &target], Some(LONG_TIMEOUT), None, &[]),
    };
    if !diff.ok() {
        return Err(PullFailure::plain(or_text(diff.error, "could not compare versions")));
    }
    let changes = if ours.is_some() { parse_diff_tree(&diff.stdout) } else { parse_ls_tree(&diff.stdout) };
    let Some(changes) = with_survivors(ctx, changes, &target) else {
        return Err(PullFailure::plain("could not list the new version".to_owned()));
    };
    let applied = apply_changes(ctx, &changes, &stamp)?;
    let mut update = vec!["update-ref", "-m", "notes sync", "HEAD", &target];
    if let Some(ours) = ours.as_deref() {
        update.push(ours);
    }
    let moved = ctx.run(&update, None, None, &[]);
    if !moved.ok() {
        return Err(applied.failure(or_text(moved.error, "could not move to the new version")));
    }
    let reset = ctx.run(&["read-tree", &target], Some(LONG_TIMEOUT), None, &[]);
    if !reset.ok() {
        return Err(applied.failure(or_text(reset.error, "could not reset the index")));
    }
    merge_copies.extend(applied.copies);
    Ok(Pulled { changed: applied.changed, copies: merge_copies, merged })
}
