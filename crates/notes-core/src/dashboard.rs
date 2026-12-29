use std::collections::{BTreeMap, HashSet};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::model::COLOR_SCHEMES;
use crate::store::{FolderNode, OutlineRow};
use crate::value::{field, finite, non_empty_string, strings};

pub const DASHBOARDS_FILE: &str = "dashboards.json";
pub const RECENT_FILE: &str = "recent.json";
pub const RECENT_MAX: usize = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layout {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CardSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DashboardSort {
    #[default]
    Updated,
    Created,
    Opened,
    Title,
    TitleDesc,
    Manual,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct DashboardView {
    pub layout: Layout,
    pub size: CardSize,
    pub sort: DashboardSort,
}

impl DashboardView {
    fn from_value(raw: &Value, fallback: Self) -> Option<Self> {
        let raw = raw.as_object()?;
        Some(Self { layout: known(raw, "layout").unwrap_or(fallback.layout), size: known(raw, "size").unwrap_or(fallback.size), sort: known(raw, "sort").unwrap_or(fallback.sort) })
    }
}

fn known<T: DeserializeOwned>(raw: &Map<String, Value>, key: &str) -> Option<T> {
    T::deserialize(field(raw, key)).ok()
}

fn read_as<T: DeserializeOwned>(raw: Value) -> Option<T> {
    serde_json::from_value(raw).ok()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FolderSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<DashboardView>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
}

impl FolderSettings {
    fn from_value(raw: &Value, default_view: DashboardView) -> Option<Self> {
        let raw = raw.as_object()?;
        Some(Self {
            view: DashboardView::from_value(field(raw, "view"), default_view),
            order: strings(raw.get("order"), usize::MAX),
            pinned: field(raw, "pinned") == &Value::Bool(true),
            scheme: non_empty_string(raw.get("scheme")).filter(|id| COLOR_SCHEMES.contains(&id.as_str())),
            background: non_empty_string(raw.get("background")),
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum JumpBack {
    #[default]
    Opened,
    Edited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HomeSection {
    Recent,
    Pinned,
    Dashboards,
    Loose,
}

impl HomeSection {
    pub const ALL: [Self; 4] = [Self::Recent, Self::Pinned, Self::Dashboards, Self::Loose];
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeLook {
    pub jump_back: JumpBack,
    pub layouts: BTreeMap<HomeSection, Layout>,
}

impl HomeLook {
    fn from_value(raw: &Value) -> Option<Self> {
        let raw = raw.as_object()?;
        let layouts = raw.get("layouts").and_then(Value::as_object);
        Some(Self {
            jump_back: known(raw, "jumpBack").unwrap_or_default(),
            layouts: layouts.into_iter().flatten().filter_map(|(section, layout)| Some((read_as(section.as_str().into())?, read_as(layout.clone())?))).collect(),
        })
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Dashboards {
    #[serde(rename = "default")]
    pub default_view: DashboardView,
    #[serde(skip_serializing_if = "HomeLook::is_default")]
    pub home: HomeLook,
    pub folders: BTreeMap<String, FolderSettings>,
}

impl Dashboards {
    pub fn parse(text: &str) -> Option<Self> {
        let raw: Value = serde_json::from_str(text).ok().filter(Value::is_object)?;
        let default_view = raw.get("default").and_then(|v| DashboardView::from_value(v, DashboardView::default())).unwrap_or_default();
        let home = raw.get("home").and_then(HomeLook::from_value).unwrap_or_default();
        let folders = raw
            .get("folders")
            .and_then(Value::as_object)
            .map(|all| all.iter().filter_map(|(id, f)| Some((id.clone(), FolderSettings::from_value(f, default_view)?))).collect())
            .unwrap_or_default();
        Some(Self { default_view, home, folders })
    }

    pub fn keep_only(&mut self, folders: &HashSet<&str>, notes: &HashSet<&str>) {
        self.folders.retain(|id, _| folders.contains(id.as_str()));
        for f in self.folders.values_mut() {
            f.order.retain(|id| folders.contains(id.as_str()) || notes.contains(id.as_str()));
        }
        self.folders.retain(|_, f| *f != FolderSettings::default());
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Opened {
    pub id: String,
    pub at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Recent(pub Vec<Opened>);

impl Recent {
    pub fn parse(text: &str) -> Option<Self> {
        let raw: Vec<Value> = serde_json::from_str(text).ok()?;
        let mut seen = HashSet::new();
        let entries = raw.iter().filter_map(|entry| {
            let id = non_empty_string(entry.get("id"))?;
            let at = entry.get("at").and_then(finite)? as i64;
            seen.insert(id.clone()).then_some(Opened { id, at })
        });
        Some(Self(entries.take(RECENT_MAX).collect()))
    }

    pub fn open(&mut self, id: &str, at: i64) {
        self.0.retain(|o| o.id != id);
        self.0.insert(0, Opened { id: id.to_owned(), at });
        self.0.truncate(RECENT_MAX);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FolderTile {
    pub pinned: bool,
    pub folder: FolderNode,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DashboardItem {
    Folder(FolderTile),
    Note(OutlineRow),
}

impl DashboardItem {
    pub fn id(&self) -> &str {
        match self {
            Self::Folder(tile) => &tile.folder.id,
            Self::Note(row) => &row.id,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dashboard {
    pub view: DashboardView,
    pub pinned: Vec<OutlineRow>,
    pub recent: Vec<OutlineRow>,
    pub contents: Vec<DashboardItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Home {
    pub view: DashboardView,
    pub look: HomeLook,
    pub recent: Vec<OutlineRow>,
    pub pinned: Vec<OutlineRow>,
    pub dashboards: Vec<FolderTile>,
    pub loose: Vec<OutlineRow>,
}
