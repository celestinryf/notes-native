use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, PartialEq, Eq)]
pub enum Entry {
    Dir,
    File { bytes: Vec<u8>, modified: SystemTime },
}

pub fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Entry> {
    let mut seen = BTreeMap::new();
    walk(dir, dir, &mut seen);
    seen
}

fn walk(root: &Path, dir: &Path, seen: &mut BTreeMap<PathBuf, Entry>) {
    for entry in fs::read_dir(dir).expect("the folder lists") {
        let path = entry.expect("an entry").path();
        let meta = fs::symlink_metadata(&path).expect("the entry has metadata");
        let name = path.strip_prefix(root).expect("inside the folder").to_path_buf();
        if meta.is_dir() {
            seen.insert(name, Entry::Dir);
            walk(root, &path, seen);
        } else {
            seen.insert(name, Entry::File { bytes: fs::read(&path).expect("the file reads"), modified: meta.modified().expect("a modified time") });
        }
    }
}
