use std::collections::HashSet;

use serde::Serialize;

use super::{Store, row_body};
use crate::links::note_link_ids;
use crate::model::Note;
use crate::text::derive_title;
use crate::vault_links::{VaultLinker, name_hints};

const RELATED_LIMIT: usize = 5;
const DELETED_NOTE: &str = "Deleted note";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedItem {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trashed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Related {
    pub outgoing: Vec<RelatedItem>,
    pub incoming: Vec<RelatedItem>,
    pub by_tags: Vec<RelatedItem>,
}

fn view(n: &Note) -> RelatedItem {
    RelatedItem { id: n.id.clone(), title: derive_title(&n.title, row_body(n)), trashed: Some(n.is_trashed()), locked: Some(n.lock.is_some()), missing: None, shared_tags: None }
}

fn deleted(id: &str) -> RelatedItem {
    RelatedItem { id: id.to_owned(), title: DELETED_NOTE.to_owned(), trashed: None, locked: None, missing: Some(true), shared_tags: None }
}

impl Store {
    fn linker_for(&self, note: &Note) -> Option<VaultLinker<'_>> {
        let vault = match (&note.vault_id, &note.file_path) {
            (Some(vault_id), Some(_)) => self.get_vault(vault_id)?,
            _ => return None,
        };
        Some(VaultLinker::new(vault, &self.library.notes))
    }

    pub fn related(&self, id: &str, limit: Option<usize>, linking: Option<&HashSet<String>>) -> Option<Related> {
        let note = self.get(id)?;
        let linker = self.linker_for(note);
        let linked: Vec<String> = note_link_ids(row_body(note)).into_iter().filter(|x| x != id).collect();
        let mut outgoing: Vec<RelatedItem> = linked.iter().map(|x| self.get(x).map_or_else(|| deleted(x), |t| view(t))).collect();
        if let Some(linker) = &linker {
            for t in linker.targets(note) {
                if t.id != id && !linked.contains(&t.id.to_lowercase()) && !outgoing.iter().any(|o| o.id == t.id) {
                    outgoing.push(view(t));
                }
            }
        }
        let needle = format!("note://{}", id.to_lowercase());
        let hints = if linking.is_some() { None } else { name_hints(note) };
        let links_here = |n: &Note, low: &str| {
            low.contains(&needle)
                || linker
                    .as_ref()
                    .is_some_and(|linker| n.vault_id == note.vault_id && hints.as_ref().is_none_or(|h| h.iter().any(|h| low.contains(h.as_str()))) && linker.links_to(n, note))
        };
        let incoming: Vec<RelatedItem> = self
            .library
            .notes
            .iter()
            .filter(|n| n.id != id && !n.is_trashed() && linking.is_none_or(|l| l.contains(&n.id)) && links_here(n, &row_body(n).to_lowercase()))
            .map(|n| view(n))
            .collect();
        let seen: HashSet<&str> = std::iter::once(id).chain(outgoing.iter().map(|x| x.id.as_str())).chain(incoming.iter().map(|x| x.id.as_str())).collect();
        let tags: HashSet<&str> = note.tags.iter().map(String::as_str).collect();
        let mut sharing: Vec<(&Note, Vec<String>)> = if tags.is_empty() {
            Vec::new()
        } else {
            self.library
                .notes
                .iter()
                .filter(|n| !n.is_trashed() && !seen.contains(n.id.as_str()) && n.tags.iter().any(|t| tags.contains(t.as_str())))
                .map(|n| (&**n, n.tags.iter().filter(|t| tags.contains(t.as_str())).cloned().collect()))
                .collect()
        };
        sharing.sort_by(|(a, x), (b, y)| y.len().cmp(&x.len()).then(b.updated_at.cmp(&a.updated_at)));
        let by_tags = sharing.into_iter().take(limit.filter(|&l| l > 0).unwrap_or(RELATED_LIMIT)).map(|(n, shared)| RelatedItem { shared_tags: Some(shared), ..view(n) }).collect();
        Some(Related { outgoing, incoming, by_tags })
    }

    pub fn resolve_wiki_links(&self, id: &str, names: &[String]) -> Vec<Option<String>> {
        let note = self.get(id);
        let linker = note.and_then(|n| self.linker_for(n));
        names.iter().map(|name| note.zip(linker.as_ref()).and_then(|(n, linker)| linker.resolve_name(n, name)).map(|t| t.id.clone())).collect()
    }

    pub fn wiki_link_for(&self, source_id: &str, target_id: &str) -> Option<String> {
        let source = self.get(source_id)?;
        let target = self.get(target_id)?;
        self.linker_for(source)?.link_text(source, target)
    }
}
