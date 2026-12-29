use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::Arc;

use serde::Serialize;

use super::{FolderNode, OutlineRow, Store, StoreError, StoreResult, row_body};
use crate::dashboard::{
    DASHBOARDS_FILE, Dashboard, DashboardItem, DashboardSort, DashboardView, Dashboards, FolderSettings, FolderTile, Home, HomeLook, JumpBack, RECENT_FILE, RECENT_MAX, Recent,
};
use crate::model::Note;
use crate::sorting::{SortKey, Sortable, sort_notes};
use crate::text::derive_title;

const NEVER_OPENED: usize = usize::MAX;
const DAMAGED_INFIX: &str = ".corrupt-";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnDisk {
    Unread,
    Damaged,
    Known,
}

#[derive(Debug, Clone)]
pub(super) struct Kept<T> {
    value: T,
    on_disk: OnDisk,
}

impl<T: Default> Default for Kept<T> {
    fn default() -> Self {
        Self { value: T::default(), on_disk: OnDisk::Unread }
    }
}

#[derive(Debug, Clone, Copy)]
struct Activity {
    updated_at: Option<i64>,
    opened: usize,
}

impl Activity {
    const NONE: Self = Self { updated_at: None, opened: NEVER_OPENED };

    fn with(self, other: Self) -> Self {
        Self { updated_at: self.updated_at.max(other.updated_at), opened: self.opened.min(other.opened) }
    }

    fn under(node: &FolderNode, direct: &HashMap<&str, Self>) -> Self {
        let own = direct.get(node.id.as_str()).copied().unwrap_or(Self::NONE);
        node.children.iter().fold(own, |sum, child| sum.with(Self::under(child, direct)))
    }
}

enum Entry {
    Folder { tile: FolderTile, created_at: i64, updated_at: i64, opened: usize },
    Note { note: Arc<Note>, opened: usize },
}

impl Entry {
    fn id(&self) -> &str {
        match self {
            Self::Folder { tile, .. } => &tile.folder.id,
            Self::Note { note, .. } => &note.id,
        }
    }

    fn opened(&self) -> usize {
        match self {
            Self::Folder { opened, .. } | Self::Note { opened, .. } => *opened,
        }
    }
}

impl Sortable for Entry {
    fn title(&self) -> &str {
        match self {
            Self::Folder { tile, .. } => &tile.folder.name,
            Self::Note { note, .. } => &note.title,
        }
    }

    fn body(&self) -> &str {
        match self {
            Self::Folder { .. } => "",
            Self::Note { note, .. } => row_body(note),
        }
    }

    fn pinned(&self) -> bool {
        match self {
            Self::Folder { tile, .. } => tile.pinned,
            Self::Note { note, .. } => note.pinned,
        }
    }

    fn created_at(&self) -> i64 {
        match self {
            Self::Folder { created_at, .. } => *created_at,
            Self::Note { note, .. } => note.created_at,
        }
    }

    fn updated_at(&self) -> i64 {
        match self {
            Self::Folder { updated_at, .. } => *updated_at,
            Self::Note { note, .. } => note.updated_at,
        }
    }
}

fn find_node(level: Vec<FolderNode>, id: &str) -> Option<FolderNode> {
    level.into_iter().find_map(|node| if node.id == id { Some(node) } else { find_node(node.children, id) })
}

fn collect_ids(node: &FolderNode, ids: &mut HashSet<String>) {
    ids.insert(node.id.clone());
    for child in &node.children {
        collect_ids(child, ids);
    }
}

impl Store {
    pub(super) fn load_dashboards(&mut self) {
        self.dashboards = self.read_kept(DASHBOARDS_FILE, Dashboards::parse).unwrap_or_default();
        self.recent = self.read_kept(RECENT_FILE, Recent::parse).unwrap_or_default();
    }

    fn read_kept<T: Default>(&self, name: &str, parse: impl FnOnce(&str) -> Option<T>) -> io::Result<Kept<T>> {
        let Some(text) = self.disk.read(&self.dir.join(name))? else { return Ok(Kept { value: T::default(), on_disk: OnDisk::Known }) };
        Ok(parse(&text).map_or_else(|| Kept { value: T::default(), on_disk: OnDisk::Damaged }, |value| Kept { value, on_disk: OnDisk::Known }))
    }

    fn change_kept<T: Clone + Default + Serialize>(&self, name: &str, kept: &Kept<T>, parse: impl FnOnce(&str) -> Option<T>, edit: impl FnOnce(&mut T)) -> StoreResult<Kept<T>> {
        if let Some(reason) = self.save_blocked {
            return Err(StoreError::new("ESAVEBLOCKED", reason));
        }
        let mut next = if kept.on_disk == OnDisk::Unread { self.read_kept(name, parse)? } else { kept.clone() };
        edit(&mut next.value);
        let text = serde_json::to_string_pretty(&next.value).expect("the dashboard files serialize to JSON");
        let file = self.dir.join(name);
        self.disk.create_dir_all(&self.dir)?;
        let aside = (next.on_disk == OnDisk::Damaged && self.disk.may_exist(&file)).then(|| self.unique_aside(&file, DAMAGED_INFIX)).transpose()?;
        if let Some(aside) = &aside {
            self.disk.copy(&file, aside)?;
        }
        if let Err(err) = self.disk.write_atomic(&file, &text) {
            if let Some(aside) = &aside {
                let _ = self.disk.remove(aside);
            }
            return Err(err.into());
        }
        next.on_disk = OnDisk::Known;
        Ok(next)
    }

    fn change_dashboards(&mut self, edit: impl FnOnce(&mut Dashboards)) -> StoreResult<()> {
        self.dashboards = self.change_kept(DASHBOARDS_FILE, &self.dashboards, Dashboards::parse, |next| {
            edit(next);
            if self.opened_whole {
                let folders: HashSet<&str> = self.library.folders.iter().map(|f| f.id.as_str()).collect();
                let notes: HashSet<&str> = self.library.notes.iter().map(|n| n.id.as_str()).collect();
                next.keep_only(&folders, &notes);
            }
        })?;
        Ok(())
    }

    fn change_folder_settings(&mut self, folder_id: &str, edit: impl FnOnce(&mut FolderSettings)) -> StoreResult<bool> {
        if self.get_folder(folder_id).is_none() {
            return Ok(false);
        }
        self.change_dashboards(|d| edit(d.folders.entry(folder_id.to_owned()).or_default())).map(|()| true)
    }

    pub fn set_default_view(&mut self, view: DashboardView) -> StoreResult<()> {
        self.change_dashboards(|d| d.default_view = view)
    }

    pub fn default_view(&self) -> DashboardView {
        self.dashboards.value.default_view
    }

    pub fn set_home_look(&mut self, look: HomeLook) -> StoreResult<()> {
        self.change_dashboards(|d| d.home = look)
    }

    pub fn home_look(&self) -> &HomeLook {
        &self.dashboards.value.home
    }

    pub fn set_view(&mut self, folder_id: &str, view: DashboardView) -> StoreResult<bool> {
        self.change_folder_settings(folder_id, |f| f.view = Some(view))
    }

    pub fn set_order(&mut self, folder_id: &str, order: Vec<String>) -> StoreResult<bool> {
        self.change_folder_settings(folder_id, |f| f.order = order)
    }

    pub fn set_folder_pinned(&mut self, folder_id: &str, pinned: bool) -> StoreResult<bool> {
        self.change_folder_settings(folder_id, |f| f.pinned = pinned)
    }

    pub fn note_opened(&mut self, id: &str) -> StoreResult<bool> {
        if self.get(id).is_none_or(|n| n.is_trashed()) {
            return Ok(false);
        }
        self.recent = self.change_kept(RECENT_FILE, &self.recent, Recent::parse, |next| {
            if self.opened_whole {
                let recorded: HashSet<&str> = next.0.iter().map(|o| o.id.as_str()).collect();
                let here: HashSet<&str> = self.library.notes.iter().map(|n| n.id.as_str()).filter(|id| recorded.contains(id)).collect();
                next.0.retain(|o| here.contains(o.id.as_str()));
            }
            next.open(id, self.now());
        })?;
        Ok(true)
    }

    pub fn folder_settings(&self, folder_id: &str) -> Option<&FolderSettings> {
        self.dashboards.value.folders.get(folder_id)
    }

    pub fn view_of(&self, folder_id: &str) -> DashboardView {
        self.folder_path(folder_id).iter().rev().find_map(|f| self.folder_settings(&f.id)?.view).unwrap_or(self.dashboards.value.default_view)
    }

    fn opened_ranks(&self) -> HashMap<&str, usize> {
        self.recent.value.0.iter().enumerate().map(|(rank, o)| (o.id.as_str(), rank)).collect()
    }

    fn note_entry(note: &Arc<Note>, ranks: &HashMap<&str, usize>) -> Entry {
        Entry::Note { note: Arc::clone(note), opened: ranks.get(note.id.as_str()).copied().unwrap_or(NEVER_OPENED) }
    }

    fn folder_entries(&self, nodes: Vec<FolderNode>, ranks: &HashMap<&str, usize>) -> Vec<Entry> {
        let mut direct: HashMap<&str, Activity> = HashMap::new();
        for n in self.library.notes.iter().filter(|n| !n.is_trashed()) {
            let Some(folder_id) = n.folder_id.as_deref() else { continue };
            let seen = Activity { updated_at: Some(n.updated_at), opened: ranks.get(n.id.as_str()).copied().unwrap_or(NEVER_OPENED) };
            let sum = direct.entry(folder_id).or_insert(Activity::NONE);
            *sum = sum.with(seen);
        }
        let created: HashMap<&str, i64> = self.library.folders.iter().map(|f| (f.id.as_str(), f.created_at)).collect();
        nodes
            .into_iter()
            .map(|node| {
                let created_at = created.get(node.id.as_str()).copied().unwrap_or(0);
                let Activity { updated_at, opened } = Activity::under(&node, &direct);
                Entry::Folder { tile: self.tile(node), created_at, updated_at: updated_at.unwrap_or(created_at), opened }
            })
            .collect()
    }

    fn tile(&self, folder: FolderNode) -> FolderTile {
        FolderTile { pinned: self.folder_settings(&folder.id).is_some_and(|f| f.pinned), folder }
    }

    fn arrange(&self, entries: &mut [Entry], sort: DashboardSort, order: &[String]) {
        match sort {
            DashboardSort::Updated => sort_notes(entries, SortKey::Updated, &self.titles),
            DashboardSort::Created => sort_notes(entries, SortKey::Created, &self.titles),
            DashboardSort::Title => sort_notes(entries, SortKey::Title, &self.titles),
            DashboardSort::TitleDesc => {
                sort_notes(entries, SortKey::Updated, &self.titles);
                entries.sort_by_cached_key(|e| Reverse((e.pinned(), self.titles.key(&derive_title(e.title(), e.body())))));
            }
            DashboardSort::Opened => {
                sort_notes(entries, SortKey::Updated, &self.titles);
                entries.sort_by_key(|e| (Reverse(e.pinned()), e.opened()));
            }
            DashboardSort::Manual => {
                let places: HashMap<&str, usize> = order.iter().enumerate().map(|(place, id)| (id.as_str(), place)).collect();
                entries.sort_by_key(|e| (places.get(e.id()).copied().unwrap_or(usize::MAX), Reverse(e.updated_at())));
            }
        }
    }

    fn arranged(&self, mut entries: Vec<Entry>, sort: DashboardSort, order: &[String]) -> Vec<DashboardItem> {
        self.arrange(&mut entries, sort, order);
        entries
            .into_iter()
            .map(|e| match e {
                Entry::Folder { tile, .. } => DashboardItem::Folder(tile),
                Entry::Note { note, .. } => DashboardItem::Note(self.outline_row(&note)),
            })
            .collect()
    }

    fn arranged_rows(&self, mut notes: Vec<Entry>, sort: DashboardSort) -> Vec<OutlineRow> {
        self.arrange(&mut notes, sort, &[]);
        notes.iter().filter_map(|e| if let Entry::Note { note, .. } = e { Some(self.outline_row(note)) } else { None }).collect()
    }

    fn recent_rows(&self, ranks: &HashMap<&str, usize>, within: Option<&HashSet<String>>) -> Vec<OutlineRow> {
        let inside = |n: &Note| within.is_none_or(|ids| n.folder_id.as_ref().is_some_and(|fid| ids.contains(fid)));
        let listed = || self.library.notes.iter().filter(|n| !n.is_trashed());
        let mut opened: Vec<(usize, &Arc<Note>)> = listed().filter_map(|n| Some((*ranks.get(n.id.as_str())?, n))).collect();
        opened.sort_by_key(|(rank, _)| *rank);
        let newest: Vec<&Arc<Note>> = if opened.is_empty() {
            let mut edited: Vec<&Arc<Note>> = listed().collect();
            edited.sort_by_key(|n| Reverse(n.updated_at));
            edited
        } else {
            opened.into_iter().map(|(_, n)| n).collect()
        };
        newest.into_iter().filter(|n| inside(n)).take(RECENT_MAX).map(|n| self.outline_row(n)).collect()
    }

    pub fn dashboard(&self, folder_id: &str) -> Option<Dashboard> {
        self.dashboard_in(folder_id, self.view_of(folder_id))
    }

    pub fn dashboard_in(&self, folder_id: &str, view: DashboardView) -> Option<Dashboard> {
        let node = find_node(self.folder_tree(), folder_id)?;
        let ranks = self.opened_ranks();
        let mut inside = HashSet::new();
        collect_ids(&node, &mut inside);
        let notes = self.library.notes.iter().filter(|n| !n.is_trashed() && n.folder_id.as_deref() == Some(folder_id)).map(|n| Self::note_entry(n, &ranks));
        let manual = view.sort == DashboardSort::Manual;
        let (pinned, rest): (Vec<Entry>, Vec<Entry>) = notes.partition(|e| !manual && e.pinned());
        let folders = self.folder_entries(node.children, &ranks);
        let contents = if manual {
            let order = self.folder_settings(folder_id).map(|f| f.order.as_slice()).unwrap_or_default();
            self.arranged(folders.into_iter().chain(rest).collect(), view.sort, order)
        } else {
            let mut contents = self.arranged(folders, view.sort, &[]);
            contents.extend(self.arranged(rest, view.sort, &[]));
            contents
        };
        Some(Dashboard { view, pinned: self.arranged_rows(pinned, view.sort), recent: self.recent_rows(&ranks, Some(&inside)), contents })
    }

    pub fn home(&self) -> Home {
        self.home_in(self.default_view(), self.home_look().clone())
    }

    pub fn home_in(&self, view: DashboardView, look: HomeLook) -> Home {
        let ranks = self.opened_ranks();
        let recent = match look.jump_back {
            JumpBack::Opened => self.recent_rows(&ranks, None),
            JumpBack::Edited => self.recent_rows(&HashMap::new(), None),
        };
        let listed = self.library.notes.iter().filter(|n| !n.is_trashed()).map(|n| Self::note_entry(n, &ranks));
        let (pinned, rest): (Vec<Entry>, Vec<Entry>) = listed.partition(Sortable::pinned);
        let loose = rest.into_iter().filter(|e| matches!(e, Entry::Note { note, .. } if note.folder_id.is_none())).collect();
        let mut dashboards: Vec<FolderTile> = self.folder_tree().into_iter().map(|node| self.tile(node)).collect();
        dashboards.sort_by_key(|tile| Reverse(tile.pinned));
        Home { view, look, recent, pinned: self.arranged_rows(pinned, view.sort), dashboards, loose: self.arranged_rows(loose, view.sort) }
    }
}
