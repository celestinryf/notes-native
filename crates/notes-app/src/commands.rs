use notes_core::dashboard::{DashboardSort, DashboardView, Layout};
use notes_core::menu_commands::{menu_command, menu_command_list};
use notes_core::palette::PaletteCommand;

use crate::sidebar::View;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    FilterList,
    Sidebar,
    List,
    NewTab,
    CloseTab,
    Go(View),
    Palette,
    SwitchView,
    Library,
    Sync,
    SaveVersion,
    NoteHistory,
    KeepOut,
    Pin,
    Duplicate,
    CopyName,
    CopyPath,
    Reveal,
    OpenFile,
    Trash,
    Restore,
    Destroy,
    SaveHtml,
    Settings,
    Github,
    GithubSignOut,
    Bot,
    CopyCode,
    DashboardLayout(Layout),
    DashboardSort(DashboardSort),
    AttachFiles,
    Underline,
    Highlight,
    TextColor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub id: String,
    pub group: &'static str,
    pub title: String,
    pub icon: &'static str,
    pub keys: &'static str,
    pub keywords: &'static str,
    pub act: Act,
}

impl PaletteCommand for Command {
    fn title(&self) -> &str {
        &self.title
    }

    fn keywords(&self) -> &str {
        self.keywords
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderFact {
    pub id: String,
    pub name: String,
    pub book: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    pub sidebar_docked: bool,
    pub list_hidden: bool,
    pub tabs: usize,
    pub palette_open: bool,
    pub switches_view: bool,
    pub shows_source: bool,
    pub attaches: bool,
    pub code_at_caret: bool,
    pub takes_formats: bool,
    pub folders: Vec<FolderFact>,
    pub tags: Vec<String>,
    pub history_on: bool,
    pub syncs: bool,
    pub note_history: bool,
    pub keep_out: Option<bool>,
    pub github_signed_in: bool,
    pub writable: bool,
    pub pinned: Option<bool>,
    pub note_changes: bool,
    pub note_file: bool,
    pub shares_text: bool,
    pub trash_label: String,
    pub in_trash: bool,
    pub file_manager: &'static str,
    pub dashboard: Option<DashboardView>,
}

pub struct Spec {
    pub id: &'static str,
    pub group: &'static str,
    pub icon: &'static str,
    pub keys: &'static str,
    pub keywords: &'static str,
    pub title: fn(&Facts) -> String,
    pub ok: fn(&Facts) -> bool,
    pub act: fn() -> Act,
}

pub enum Entry {
    One(Spec),
    Folders,
    Tags,
}

fn always(_: &Facts) -> bool {
    true
}

fn menu_label(id: &str) -> String {
    menu_command(id).map(|c| c.label.to_owned()).unwrap_or_default()
}

const fn dashboard_layout(id: &'static str, icon: &'static str, title: fn(&Facts) -> String, ok: fn(&Facts) -> bool, act: fn() -> Act) -> Entry {
    Entry::One(Spec { id, group: "View", icon, keys: "", keywords: "dashboard folder page cards layout", title, ok, act })
}

const fn dashboard_sort(id: &'static str, title: fn(&Facts) -> String, ok: fn(&Facts) -> bool, act: fn() -> Act) -> Entry {
    Entry::One(Spec { id, group: "View", icon: "icons/layout-grid.svg", keys: "", keywords: "folder page order arrange", title, ok, act })
}

fn other_layout(facts: &Facts, layout: Layout) -> bool {
    facts.dashboard.is_some_and(|view| view.layout != layout)
}

fn other_sort(facts: &Facts, sort: DashboardSort) -> bool {
    facts.dashboard.is_some_and(|view| view.sort != sort)
}

pub const REGISTRY: [Entry; 45] = [
    Entry::One(Spec {
        id: "filter-list",
        group: "Go to",
        icon: "icons/search.svg",
        keys: "Ctrl+Shift+F",
        keywords: "search notes title text tags",
        title: |_| "Filter the note list".to_owned(),
        ok: always,
        act: || Act::FilterList,
    }),
    Entry::One(Spec {
        id: "library",
        group: "Go to",
        icon: "icons/history.svg",
        keys: "Ctrl+Shift+B",
        keywords: "versions git backup github restore earlier deleted bring back",
        title: |_| "History and sync".to_owned(),
        ok: always,
        act: || Act::Library,
    }),
    Entry::One(Spec {
        id: "sync",
        group: "Go to",
        icon: "icons/refresh-cw.svg",
        keys: "",
        keywords: "git push pull github backup another computer",
        title: |_| "Sync now".to_owned(),
        ok: |f| f.syncs,
        act: || Act::Sync,
    }),
    Entry::One(Spec {
        id: "github",
        group: "Go to",
        icon: "icons/globe.svg",
        keys: "",
        keywords: "sign in github repository private sync another computer",
        title: |_| "Sync with GitHub…".to_owned(),
        ok: |f| f.writable,
        act: || Act::Github,
    }),
    Entry::One(Spec {
        id: "githubSignOut",
        group: "Go to",
        icon: "icons/log-out.svg",
        keys: "",
        keywords: "github account token",
        title: |_| "Sign out of GitHub".to_owned(),
        ok: |f| f.github_signed_in,
        act: || Act::GithubSignOut,
    }),
    Entry::One(Spec {
        id: "save-version",
        group: "Go to",
        icon: "icons/save.svg",
        keys: "",
        keywords: "git commit history snapshot",
        title: |_| "Save a version now".to_owned(),
        ok: |f| f.history_on,
        act: || Act::SaveVersion,
    }),
    Entry::One(Spec {
        id: "sourceBtn",
        group: "This note",
        icon: "icons/code-xml.svg",
        keys: "Ctrl+E",
        keywords: "",
        title: |f| if f.shows_source { "Show the rendered view" } else { "Show Markdown source" }.to_owned(),
        ok: |f| f.switches_view,
        act: || Act::SwitchView,
    }),
    Entry::One(Spec {
        id: "copy-code",
        group: "This note",
        icon: "icons/copy.svg",
        keys: "Ctrl+Shift+C",
        keywords: "clipboard snippet",
        title: |_| "Copy code block".to_owned(),
        ok: |f| f.code_at_caret,
        act: || Act::CopyCode,
    }),
    Entry::One(Spec {
        id: "underline",
        group: "This note",
        icon: "icons/underline.svg",
        keys: "Ctrl+U",
        keywords: "format selection text",
        title: |_| "Underline".to_owned(),
        ok: |f| f.takes_formats,
        act: || Act::Underline,
    }),
    Entry::One(Spec {
        id: "highlight",
        group: "This note",
        icon: "icons/highlighter.svg",
        keys: "",
        keywords: "format selection text mark marker colour color background",
        title: |_| "Highlight".to_owned(),
        ok: |f| f.takes_formats,
        act: || Act::Highlight,
    }),
    Entry::One(Spec {
        id: "text-colour",
        group: "This note",
        icon: "icons/palette.svg",
        keys: "",
        keywords: "format selection color red orange green blue purple grey",
        title: |_| "Text colour…".to_owned(),
        ok: |f| f.takes_formats,
        act: || Act::TextColor,
    }),
    Entry::One(Spec {
        id: "botBtn",
        group: "This note",
        icon: "icons/bot.svg",
        keys: "Ctrl+Shift+A",
        keywords: "claude code ai assistant agent",
        title: |_| "Ask Claude Code".to_owned(),
        ok: always,
        act: || Act::Bot,
    }),
    Entry::One(Spec {
        id: "historyBtn",
        group: "This note",
        icon: "icons/history.svg",
        keys: "Ctrl+Shift+H",
        keywords: "",
        title: |_| "Earlier versions…".to_owned(),
        ok: |f| f.note_history,
        act: || Act::NoteHistory,
    }),
    Entry::One(Spec {
        id: "historyKeepBtn",
        group: "This note",
        icon: "icons/eye-off.svg",
        keys: "",
        keywords: "",
        title: |f| if f.keep_out == Some(true) { "Record in history again" } else { "Keep out of history" }.to_owned(),
        ok: |f| f.keep_out.is_some(),
        act: || Act::KeepOut,
    }),
    Entry::One(Spec {
        id: "pinBtn",
        group: "This note",
        icon: "icons/star.svg",
        keys: "Ctrl+D",
        keywords: "",
        title: |f| crate::note_menu::pin_title(f.pinned == Some(true)).to_owned(),
        ok: |f| f.pinned.is_some(),
        act: || Act::Pin,
    }),
    Entry::One(Spec {
        id: "duplicateBtn",
        group: "This note",
        icon: "icons/copy.svg",
        keys: "",
        keywords: "",
        title: |_| "Duplicate".to_owned(),
        ok: |f| f.note_changes,
        act: || Act::Duplicate,
    }),
    Entry::One(Spec {
        id: "copyNameBtn",
        group: "This note",
        icon: "icons/file-text.svg",
        keys: "",
        keywords: "",
        title: |_| "Copy file name".to_owned(),
        ok: |f| f.note_file,
        act: || Act::CopyName,
    }),
    Entry::One(Spec {
        id: "copyPathBtn",
        group: "This note",
        icon: "icons/folder.svg",
        keys: "",
        keywords: "",
        title: |_| "Copy path".to_owned(),
        ok: |f| f.note_file,
        act: || Act::CopyPath,
    }),
    Entry::One(Spec {
        id: "fileRevealBtn",
        group: "This note",
        icon: "icons/folder-open.svg",
        keys: "",
        keywords: "",
        title: |f| format!("Show in {}", f.file_manager),
        ok: |f| f.note_file,
        act: || Act::Reveal,
    }),
    Entry::One(Spec {
        id: "fileOpenBtn",
        group: "This note",
        icon: "icons/external-link.svg",
        keys: "",
        keywords: "",
        title: |_| "Open in default app".to_owned(),
        ok: |f| f.note_file,
        act: || Act::OpenFile,
    }),
    Entry::One(Spec {
        id: "attachBtn",
        group: "This note",
        icon: "icons/paperclip.svg",
        keys: "Ctrl+Shift+O",
        keywords: "a file attachment document pdf",
        title: |_| "Attach files…".to_owned(),
        ok: |f| f.attaches,
        act: || Act::AttachFiles,
    }),
    Entry::One(Spec {
        id: "deleteBtn",
        group: "This note",
        icon: "icons/trash-2.svg",
        keys: "Ctrl+Shift+Del",
        keywords: "",
        title: |f| f.trash_label.clone(),
        ok: |f| f.note_changes,
        act: || Act::Trash,
    }),
    Entry::One(Spec {
        id: "restoreBtn",
        group: "This note",
        icon: "icons/rotate-ccw.svg",
        keys: "",
        keywords: "",
        title: |_| crate::note_menu::RESTORE_TITLE.to_owned(),
        ok: |f| f.in_trash,
        act: || Act::Restore,
    }),
    Entry::One(Spec {
        id: "destroyBtn",
        group: "This note",
        icon: "icons/trash-2.svg",
        keys: "",
        keywords: "",
        title: |_| crate::note_menu::DELETE_FOREVER.to_owned(),
        ok: |f| f.in_trash,
        act: || Act::Destroy,
    }),
    Entry::One(Spec {
        id: "share-html",
        group: "Share",
        icon: "icons/share-2.svg",
        keys: "",
        keywords: "",
        title: |_| crate::note_menu::SAVE_AS_HTML.to_owned(),
        ok: |f| f.shares_text,
        act: || Act::SaveHtml,
    }),
    Entry::One(Spec {
        id: "sidebar",
        group: "View",
        icon: "icons/panel-left.svg",
        keys: "Ctrl+\\",
        keywords: "auto hide float compact zen",
        title: |f| if f.sidebar_docked { "Hide the sidebar" } else { "Show the sidebar" }.to_owned(),
        ok: always,
        act: || Act::Sidebar,
    }),
    Entry::One(Spec {
        id: "list",
        group: "View",
        icon: "icons/list.svg",
        keys: "Ctrl+Shift+\\",
        keywords: "",
        title: |f| if f.list_hidden { "Show the note list" } else { "Hide the note list" }.to_owned(),
        ok: always,
        act: || Act::List,
    }),
    Entry::One(Spec { id: "new-tab", group: "View", icon: "icons/plus.svg", keys: "Ctrl+T", keywords: "", title: |_| menu_label("new-tab"), ok: always, act: || Act::NewTab }),
    Entry::One(Spec {
        id: "close-tab",
        group: "View",
        icon: "icons/x.svg",
        keys: "Ctrl+W",
        keywords: "",
        title: |f| if f.dashboard.is_some() { "Close this page".to_owned() } else { menu_label("close-tab") },
        ok: |f| f.tabs > 0 || f.dashboard.is_some(),
        act: || Act::CloseTab,
    }),
    dashboard_layout("dashboard-grid", "icons/layout-grid.svg", |_| "Show as grid".to_owned(), |f| other_layout(f, Layout::Grid), || Act::DashboardLayout(Layout::Grid)),
    dashboard_layout("dashboard-list", "icons/list.svg", |_| "Show as list".to_owned(), |f| other_layout(f, Layout::List), || Act::DashboardLayout(Layout::List)),
    dashboard_sort(
        "dashboard-sort-updated",
        |_| "Sort dashboard by last edited".to_owned(),
        |f| other_sort(f, DashboardSort::Updated),
        || Act::DashboardSort(DashboardSort::Updated),
    ),
    dashboard_sort(
        "dashboard-sort-created",
        |_| "Sort dashboard by date created".to_owned(),
        |f| other_sort(f, DashboardSort::Created),
        || Act::DashboardSort(DashboardSort::Created),
    ),
    dashboard_sort("dashboard-sort-opened", |_| "Sort dashboard by last opened".to_owned(), |f| other_sort(f, DashboardSort::Opened), || Act::DashboardSort(DashboardSort::Opened)),
    dashboard_sort("dashboard-sort-title", |_| "Sort dashboard by A to Z".to_owned(), |f| other_sort(f, DashboardSort::Title), || Act::DashboardSort(DashboardSort::Title)),
    dashboard_sort(
        "dashboard-sort-title-desc",
        |_| "Sort dashboard by Z to A".to_owned(),
        |f| other_sort(f, DashboardSort::TitleDesc),
        || Act::DashboardSort(DashboardSort::TitleDesc),
    ),
    dashboard_sort(
        "dashboard-sort-manual",
        |_| "Sort dashboard by manual order".to_owned(),
        |f| other_sort(f, DashboardSort::Manual),
        || Act::DashboardSort(DashboardSort::Manual),
    ),
    Entry::One(Spec {
        id: "go-all",
        group: "Go to",
        icon: "icons/notebook-text.svg",
        keys: "",
        keywords: "",
        title: |_| "All notes".to_owned(),
        ok: always,
        act: || Act::Go(View::All),
    }),
    Entry::One(Spec { id: "go-pinned", group: "Go to", icon: "icons/star.svg", keys: "", keywords: "", title: |_| "Pinned".to_owned(), ok: always, act: || Act::Go(View::Pinned) }),
    Entry::One(Spec {
        id: "go-reminders",
        group: "Go to",
        icon: "icons/bell.svg",
        keys: "",
        keywords: "",
        title: |_| "Reminders".to_owned(),
        ok: always,
        act: || Act::Go(View::Reminders),
    }),
    Entry::One(Spec { id: "go-trash", group: "Go to", icon: "icons/trash-2.svg", keys: "", keywords: "", title: |_| "Trash".to_owned(), ok: always, act: || Act::Go(View::Trash) }),
    Entry::Folders,
    Entry::Tags,
    Entry::One(Spec {
        id: "settings",
        group: "App",
        icon: "icons/settings.svg",
        keys: "Ctrl+,",
        keywords: "preferences options hotkey font search",
        title: |_| menu_label("settings"),
        ok: always,
        act: || Act::Settings,
    }),
    Entry::One(Spec {
        id: "palette",
        group: "App",
        icon: "icons/command.svg",
        keys: "Ctrl+P",
        keywords: "commands search everything",
        title: |_| menu_label("palette"),
        ok: |f| !f.palette_open,
        act: || Act::Palette,
    }),
];

pub fn specs() -> impl Iterator<Item = &'static Spec> {
    REGISTRY.iter().filter_map(|entry| match entry {
        Entry::One(spec) => Some(spec),
        Entry::Folders | Entry::Tags => None,
    })
}

fn command(spec: &Spec, facts: &Facts) -> Command {
    Command { id: spec.id.to_owned(), group: spec.group, title: (spec.title)(facts), icon: spec.icon, keys: spec.keys, keywords: spec.keywords, act: (spec.act)() }
}

fn folder_command(folder: &FolderFact) -> Command {
    let (kind, icon) = if folder.book { ("Book: ", "icons/book-open.svg") } else { ("Folder: ", "icons/folder.svg") };
    Command {
        id: format!("folder-{}", folder.id),
        group: "Go to",
        title: format!("{kind}{}", folder.name),
        icon,
        keys: "",
        keywords: "",
        act: Act::Go(View::Folder(folder.id.clone())),
    }
}

fn tag_command(tag: &str) -> Command {
    Command { id: format!("tag-{tag}"), group: "Go to", title: format!("Tag: #{tag}"), icon: "icons/hash.svg", keys: "", keywords: "", act: Act::Go(View::Tag(tag.to_owned())) }
}

pub fn commands(facts: &Facts) -> Vec<Command> {
    let mut out = Vec::new();
    for entry in &REGISTRY {
        match entry {
            Entry::One(spec) if (spec.ok)(facts) => out.push(command(spec, facts)),
            Entry::One(_) => {}
            Entry::Folders => out.extend(facts.folders.iter().map(folder_command)),
            Entry::Tags => out.extend(facts.tags.iter().map(|tag| tag_command(tag))),
        }
    }
    out.retain(|c| !c.title.is_empty());
    out
}

pub fn lookup(id: &str, facts: &Facts) -> Option<(Command, bool)> {
    if let Some(spec) = specs().find(|spec| spec.id == id) {
        return Some((command(spec, facts), (spec.ok)(facts)));
    }
    let folder = facts.folders.iter().map(folder_command);
    let tag = facts.tags.iter().map(|tag| tag_command(tag));
    folder.chain(tag).find(|c| c.id == id).map(|c| (c, true))
}

pub fn menu_ids() -> Vec<&'static str> {
    let menu = menu_command_list();
    specs().map(|spec| spec.id).filter(|id| menu.iter().any(|c| c.id == *id)).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub secondary: bool,
    pub shift: bool,
    pub alt: bool,
}

fn key_of(keys: &str) -> Option<(Chord, String)> {
    let (mods, key) = keys.rsplit_once('+')?;
    let has = |name: &str| mods.split('+').any(|m| m == name);
    let key = match key.to_lowercase().as_str() {
        "del" => "delete".to_owned(),
        other => other.to_owned(),
    };
    Some((Chord { secondary: has("Ctrl"), shift: has("Shift"), alt: has("Alt") }, key))
}

pub fn keyed(key: &str, chord: Chord) -> Option<&'static str> {
    specs().find_map(|spec| {
        let (want, name) = key_of(spec.keys)?;
        let same_key = name == key || (chord.shift && name == "\\" && key == "|");
        (want == chord && same_key).then_some(spec.id)
    })
}
