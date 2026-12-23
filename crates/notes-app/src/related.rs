use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, ClickEvent, Context, Div, EventEmitter, FontWeight, Pixels, Render, Role, SharedString, Task, TestSupportExt as _, Window, div, px, relative, svg};
use notes_core::store::{Related, RelatedItem};
use notes_core::vault_links::link_names_of;

use crate::library::SharedLibrary;
use crate::theme::{CONTROL_H, S1, S3, S4, S6, T_SM, T_XS, Theme};
use crate::window::tip;

pub const REFRESH_PAUSE: Duration = Duration::from_millis(400);
pub const GROUP_GAP: Pixels = px(6.0);
pub const PILL_PAD: Pixels = px(10.0);
pub const LOCK_ICON: Pixels = px(13.0);
pub const RULE: Pixels = px(1.0);
pub const MISSING_FADE: f32 = 0.6;
pub const PANEL_SHARE: f32 = 0.4;
pub const LINKS_TO: &str = "Links to";
pub const LINKED_FROM: &str = "Linked from";
pub const SHARES_TAGS: &str = "Shares tags with";
pub const MISSING_TITLE: &str = "This link points at a note that no longer exists.";
pub const TRASHED_TITLE: &str = "In the trash";
pub const OPEN_TITLE: &str = "Open";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelatedEvent {
    Open(String),
}

impl EventEmitter<RelatedEvent> for RelatedPanel {}

pub struct RelatedPanel {
    library: SharedLibrary,
    theme: &'static Theme,
    note_id: Option<String>,
    related: Option<Related>,
    asking: Option<Task<()>>,
    timer: Option<Task<()>>,
}

pub fn has_any(related: &Related) -> bool {
    !(related.outgoing.is_empty() && related.incoming.is_empty() && related.by_tags.is_empty())
}

impl RelatedPanel {
    pub fn new(library: SharedLibrary, theme: &'static Theme) -> Self {
        Self { library, theme, note_id: None, related: None, asking: None, timer: None }
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    pub fn related(&self) -> Option<&Related> {
        self.related.as_ref()
    }

    pub fn is_shown(&self) -> bool {
        self.related.as_ref().is_some_and(has_any)
    }

    pub fn is_refreshing(&self) -> bool {
        self.asking.is_some() || self.timer.is_some()
    }

    pub fn show(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if id != self.note_id {
            self.related = None;
        }
        self.note_id = id;
        self.timer = None;
        self.refresh(cx);
    }

    pub fn soon(&mut self, cx: &mut Context<Self>) {
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_PAUSE).await;
            let _ = this.update(cx, |this, cx| {
                this.timer = None;
                this.refresh(cx);
            });
        }));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        let Some(id) = self.note_id.clone() else {
            self.related = None;
            cx.notify();
            return;
        };
        let names = {
            let library = self.library.borrow();
            match library.store.get(&id) {
                Some(note) if !note.is_trashed() => Some(link_names_of(note)),
                _ => None,
            }
        };
        let Some(names) = names else {
            self.related = None;
            cx.notify();
            return;
        };
        let answer = self.library.borrow_mut().incoming(&id, &names);
        let Some(answer) = answer else {
            self.related = self.library.borrow().store.related(&id, None, None);
            cx.notify();
            return;
        };
        self.asking = Some(cx.spawn(async move |this, cx| {
            let linking = cx.background_executor().spawn(async move { answer.wait() }).await;
            let _ = this.update(cx, |this, cx| {
                if this.note_id.as_deref() == Some(id.as_str()) {
                    this.asking = None;
                    let found = linking.map(|ids| ids.into_iter().collect());
                    this.related = this.library.borrow().store.related(&id, None, found.as_ref());
                    cx.notify();
                }
            });
        }));
    }

    fn pill(&self, group: &'static str, ix: usize, item: &RelatedItem, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let missing = item.missing == Some(true);
        let title = if missing {
            MISSING_TITLE
        } else if item.trashed == Some(true) {
            TRASHED_TITLE
        } else {
            OPEN_TITLE
        };
        let tags = item.shared_tags.as_ref().filter(|tags| !tags.is_empty()).map(|tags| tags.iter().map(|tag| format!("#{tag}")).collect::<Vec<_>>().join(" "));
        let id = item.id.clone();
        let selector = format!("related-{group}-{ix}");
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(SharedString::from(item.title.clone()))
            .flex()
            .flex_none()
            .items_center()
            .gap(S1)
            .h(CONTROL_H)
            .px(PILL_PAD)
            .rounded_full()
            .bg(t.well)
            .text_size(T_SM)
            .text_color(t.fg)
            .when(item.locked == Some(true), |pill| pill.child(svg().path("icons/lock.svg").size(LOCK_ICON).flex_none().text_color(t.fg_3)))
            .child(div().when(missing, |label| label.line_through()).child(item.title.clone()))
            .when_some(tags, |pill, tags| pill.child(div().ml(S1).text_size(T_XS).text_color(t.fg_3).child(tags)))
            .tooltip(tip(title, t))
            .when(missing, |pill| pill.opacity(MISSING_FADE))
            .when(!missing, |pill| {
                pill.cursor_pointer().hover(move |s| s.bg(t.hover)).on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(RelatedEvent::Open(id.clone()))))
            })
            .test_support()
            .into_any_element()
    }

    fn group(&self, key: &'static str, heading: &'static str, items: &[RelatedItem], cx: &mut Context<Self>) -> Option<Div> {
        if items.is_empty() {
            return None;
        }
        let t = self.theme;
        let pills: Vec<AnyElement> = items.iter().enumerate().map(|(ix, item)| self.pill(key, ix, item, cx)).collect();
        Some(
            div()
                .debug_selector(move || format!("related-{key}"))
                .flex()
                .flex_col()
                .gap(GROUP_GAP)
                .child(div().text_size(T_XS).font_weight(FontWeight::SEMIBOLD).text_color(t.fg_3).child(heading))
                .child(div().flex().flex_wrap().gap(GROUP_GAP).children(pills)),
        )
    }
}

impl Render for RelatedPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(related) = self.related.clone().filter(has_any) else { return div().into_any_element() };
        let t = self.theme;
        let out = self.group("out", LINKS_TO, &related.outgoing, cx);
        let incoming = self.group("in", LINKED_FROM, &related.incoming, cx);
        let tags = self.group("tags", SHARES_TAGS, &related.by_tags, cx);
        div()
            .id("related-panel")
            .debug_selector(|| "related-panel".into())
            .role(Role::Region)
            .aria_label("Related notes")
            .flex_none()
            .mt(S6)
            .pt(S4)
            .pb(S4)
            .border_t(RULE)
            .border_color(t.line)
            .flex()
            .flex_col()
            .gap(S3)
            .max_h(relative(PANEL_SHARE))
            .overflow_y_scroll()
            .children(out)
            .children(incoming)
            .children(tags)
            .into_any_element()
    }
}
