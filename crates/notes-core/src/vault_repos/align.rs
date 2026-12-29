use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::capitals::{RunGit, Spellings, edited_tree, index_removal, one_name, respell_entry, settled_name};
use crate::disk::Disk;
use crate::git::AUTHOR;
use crate::history::{TreeChange, parse_ls_tree};

pub struct AlignContext<'a> {
    pub git: RunGit<'a>,
    pub disk: &'a dyn Disk,
    pub dir: &'a Path,
}

pub struct Plan {
    pub onto: String,
    pub base: String,
    head: String,
    before: String,
    names: Vec<(PathBuf, String)>,
}

pub struct Aligned {
    pub plan: Plan,
    moved: Vec<(PathBuf, PathBuf)>,
}

#[derive(Clone)]
struct Settled {
    commit: String,
    tree: String,
}

struct Sides {
    ours: Spellings,
    theirs: Spellings,
    base: Spellings,
}

fn spellings_of<'a>(paths: impl Iterator<Item = &'a str>) -> Spellings {
    let mut spellings = Spellings::default();
    for path in paths {
        spellings.add(&path.split('/').collect::<Vec<_>>());
    }
    spellings
}

impl Sides {
    fn settled(&self, path: &str) -> String {
        let parts: Vec<&str> = path.split('/').collect();
        let (ours, theirs, base) = (&self.ours, &self.theirs, &self.base);
        let settled = |(i, name): (usize, &&str)| {
            let key = parts[..=i].join("/").to_lowercase();
            let is_folder = i + 1 < parts.len();
            let settled = if is_folder { one_name(ours, theirs, base, &key).map(String::as_str) } else { Some(settled_name(ours, theirs, base, &key, name)) };
            settled.unwrap_or(name).to_owned()
        };
        parts.iter().enumerate().map(settled).collect::<Vec<_>>().join("/")
    }
}

impl AlignContext<'_> {
    fn text(&self, args: &[&str], input: Option<&str>) -> Option<String> {
        let r = (self.git)(args, input, &[]);
        r.ok().then_some(r.stdout)
    }

    fn line(&self, args: &[&str]) -> Option<String> {
        self.text(args, None).map(|out| out.trim().to_owned())
    }

    fn files(&self, commit: &str) -> Option<Vec<TreeChange>> {
        self.text(&["ls-tree", "-r", "-z", commit], None).map(|out| parse_ls_tree(&out))
    }

    fn abs(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.dir.to_path_buf(), |path, part| path.join(part))
    }

    fn settled_tree(&self, sides: &Sides, tree: &str) -> Option<String> {
        let files = self.files(tree)?;
        let settled: Vec<String> = files.iter().map(|f| sides.settled(&f.path)).collect();
        let is_garbled = files.iter().any(|f| f.path.contains(char::REPLACEMENT_CHARACTER));
        if is_garbled || settled.iter().collect::<HashSet<_>>().len() < files.len() {
            return None;
        }
        let (mut removed, mut added): (Vec<String>, Vec<String>) = Default::default();
        for (file, path) in files.iter().zip(&settled).filter(|(file, path)| file.path != **path) {
            removed.push(index_removal(&file.path));
            added.push(format!("{} {} 0\t{path}", file.mode, file.new_oid.as_deref()?));
        }
        if removed.is_empty() {
            return Some(tree.to_owned());
        }
        removed.extend(added);
        edited_tree(self.git, &self.dir.join(".git").join("notes-align-index"), tree, &removed)
    }

    fn settled_after(&self, sides: &Sides, commit: &str, message: &str) -> Option<Settled> {
        let was = self.line(&["rev-parse", &format!("{commit}^{{tree}}")])?;
        let tree = self.settled_tree(sides, &was)?;
        if tree == was {
            return Some(Settled { commit: commit.to_owned(), tree });
        }
        let commit = self.line(&[&AUTHOR[..], &["commit-tree", &tree, "-p", commit, "-m", message]].concat())?;
        Some(Settled { commit, tree })
    }

    fn settled_commit(&self, sides: &Sides, commit: &str, done: &HashMap<String, Settled>) -> Option<Settled> {
        let raw = self.text(&["cat-file", "commit", commit], None)?;
        if raw.contains(char::REPLACEMENT_CHARACTER) {
            return None;
        }
        let (tree, mut rest) = raw.strip_prefix("tree ")?.split_once('\n')?;
        let tree = self.settled_tree(sides, tree)?;
        let mut parents: Vec<&str> = Vec::new();
        while let Some((parent, after)) = rest.strip_prefix("parent ").and_then(|line| line.split_once('\n')) {
            parents.push(parent);
            rest = after;
        }
        if let [parent] = parents.as_slice()
            && let Some(parent) = done.get(*parent).filter(|parent| parent.tree == tree)
        {
            return Some(parent.clone());
        }
        let parents: String = parents.iter().map(|parent| format!("parent {}\n", done.get(*parent).map_or(*parent, |settled| &settled.commit))).collect();
        let written = self.text(&["hash-object", "-t", "commit", "-w", "--stdin"], Some(&format!("tree {tree}\n{parents}{rest}")))?;
        Some(Settled { commit: written.trim().to_owned(), tree })
    }

    fn settled_commits(&self, sides: &Sides, base: &str, settled_base: &Settled, head: &str) -> Option<String> {
        let mut done: HashMap<String, Settled> = HashMap::from([(base.to_owned(), settled_base.clone())]);
        for commit in self.line(&["rev-list", "--reverse", "--topo-order", &format!("{base}..{head}")])?.lines() {
            let settled = self.settled_commit(sides, commit, &done)?;
            done.insert(commit.to_owned(), settled);
        }
        done.remove(head).map(|settled| settled.commit)
    }

    fn capitals_changed(&self, base: &str, head: &str, theirs: &str) -> Option<bool> {
        let listed = ["-r", "-z", "--no-renames", "--name-only", "--diff-filter=AD"];
        let here = self.text(&[&["log", "--no-show-signature", "--format=", "-m"], &listed[..], &[&format!("{base}..{head}")]].concat(), None)?;
        let there = self.text(&[&["diff-tree"], &listed[..], &[base, theirs]].concat(), None)?;
        Some(spellings_of(here.split('\0').chain(there.split('\0')).filter(|path| !path.is_empty())).any_has_both())
    }

    pub fn plan(&self, theirs: &str, message: &str) -> Option<Plan> {
        let head = self.line(&["rev-parse", "--verify", "-q", "HEAD"])?;
        let base = self.line(&["merge-base", &head, theirs])?;
        if !self.capitals_changed(&base, &head, theirs)? {
            return None;
        }
        let ours = self.files(&head)?;
        let names = |files: &[TreeChange]| spellings_of(files.iter().map(|f| f.path.as_str()));
        let sides = Sides { ours: names(&ours), theirs: names(&self.files(theirs)?), base: names(&self.files(&base)?) };
        let moves: Vec<(&str, String)> = ours.iter().map(|f| (f.path.as_str(), sides.settled(&f.path))).filter(|(old, new)| old != new).collect();
        for (old, new) in &moves {
            let (old, new) = (self.abs(old), self.abs(new));
            if self.disk.may_exist(&old) && !self.disk.same_entry(&old, &new) {
                return None;
            }
        }
        let settled_base = self.settled_after(&sides, &base, message)?;
        let settled_head = self.settled_commits(&sides, &base, &settled_base, &head)?;
        let onto = self.settled_after(&sides, theirs, message)?.commit;
        if settled_base.commit == base && settled_head == head && onto == theirs {
            return None;
        }
        Some(Plan { onto, base: settled_base.commit, head: settled_head, before: head, names: self.names_to_settle(&moves) })
    }

    fn names_to_settle(&self, moves: &[(&str, String)]) -> Vec<(PathBuf, String)> {
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut names = Vec::new();
        for (old, new) in moves {
            let mut parent = self.dir.to_path_buf();
            for (was, name) in old.split('/').zip(new.split('/')) {
                let wanted = parent.join(name);
                if was != name && seen.insert(wanted.clone()) {
                    names.push((parent, name.to_owned()));
                }
                parent = wanted;
            }
        }
        names
    }

    pub fn apply(&self, plan: Plan) -> Result<Aligned, String> {
        let mut aligned = Aligned { plan, moved: Vec::new() };
        let done = self.settle_names(&mut aligned).and_then(|()| self.move_to(&aligned.plan.head));
        match done {
            Ok(()) => Ok(aligned),
            Err(error) => {
                self.undo(&aligned).map_err(|undo| format!("{error}; {undo}"))?;
                Err(error)
            }
        }
    }

    fn settle_names(&self, aligned: &mut Aligned) -> Result<(), String> {
        for (parent, name) in &aligned.plan.names {
            aligned.moved.extend(respell_entry(self.disk, parent, name).map_err(|err| err.to_string())?);
        }
        Ok(())
    }

    fn move_to(&self, commit: &str) -> Result<(), String> {
        (self.git)(&["reset", "-q", commit], None, &[]).error.map_or(Ok(()), Err)
    }

    pub fn undo(&self, aligned: &Aligned) -> Result<(), String> {
        let head = self.line(&["rev-parse", "HEAD"]).unwrap_or_default();
        if head != aligned.plan.head && head != aligned.plan.before {
            return Ok(());
        }
        let mut names = Ok(());
        for (from, to) in aligned.moved.iter().rev().filter(|(_, to)| self.disk.may_exist(to)) {
            names = names.and(self.disk.rename(to, from).map_err(|err| err.to_string()));
        }
        self.move_to(&aligned.plan.before).and(names)
    }
}
