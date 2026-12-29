use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::base::input::{InputEditorStyle, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, BoxShadow, ClickEvent, Context, Div, Entity, EventEmitter, Focusable as _, FontWeight, HighlightStyle, KeyDownEvent, MouseButton, MouseDownEvent, Pixels,
    Render, Role, ScrollHandle, SharedString, StyledText, Task, TestSupportExt as _, Toggled, Window, div, point, relative, svg,
};
use notes_core::agent::NotesCtl;
use notes_core::bot::{self, AuthCheck, BotEvent, Prepared, Request, Run, ScopeKind};
use notes_core::claude_bin::Spec;
use notes_core::store::ScanOpts;

use crate::control_host::Control;
use crate::library::SharedLibrary;
use crate::settings_dialog::check_box;
use crate::theme::{
    BOT_OUTPUT_MAX_H, BOT_OUTPUT_MIN_H, BOT_PROMPT_MIN_H, CONTROL_H, CONTROL_SM_H, Color, FOCUS_HALO, FONT_MONO, HAIRLINE, ICON_SM, R_MD, R_SM, S2, S3, T_SM, T_XS, Theme,
};

pub const TITLE: &str = "Claude Code";
pub const ALLOW_EDITS: &str = "Allow edits";
pub const UPDATED: &str = "This note was updated by the bot.";
pub const ASK: &str = "Ask Claude Code";
pub const RUN: &str = "Run";
pub const STOP: &str = "Stop";
pub const CLOSE: &str = "Close the Claude Code panel";
pub const CLOSE_TIP: &str = "Close (Ctrl+Shift+A)";
pub const PROMPT_LABEL: &str = "What should Claude do with your notes?";
pub const PLACEHOLDER: &str = "What should Claude do with your notes? e.g. \u{201c}Summarise this note into five bullets at the top\u{201d}, \u{201c}Create a weekly review note from everything tagged work\u{201d}. Ctrl+Enter runs.";
pub const BACKUP_REQUEST: &str = "Set up the GitHub backup for my notes. Check what is missing first, then ask me whether to use a repository I have or make a new one.";
pub const POLL: Duration = Duration::from_millis(50);
pub const PANEL_SHARE: f32 = 0.45;
pub const SCOPE_SHARE: f32 = 0.4;
pub const PROMPT_LINES: usize = 2;
pub const PROMPT_MAX_LINES: usize = 8;
pub const PROMPT_LINE: f32 = 1.45;
pub const OUTPUT_LINE: f32 = 1.5;
pub const RUNNING_OPACITY: f32 = 0.7;
pub const FOCUS_HALO_ALPHA: f32 = 0.22;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Plain,
    Meta,
    Err,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotPanelEvent {
    RunPressed,
    Finished { vault_id: Option<String> },
    Closed,
}

impl EventEmitter<BotPanelEvent> for BotPanel {}

pub struct BotPanel {
    theme: &'static Theme,
    library: SharedLibrary,
    prompt: Entity<TextareaState>,
    open: bool,
    allow_edits: bool,
    backs_up_from: Option<String>,
    note: Option<String>,
    scope: ScopeKind,
    output: Vec<(Line, String)>,
    starting: bool,
    cancelled: bool,
    run: Option<Run>,
    vault_id: Option<String>,
    claude: Option<PathBuf>,
    notes: Option<NotesCtl>,
    auth: AuthCheck,
    scroll: ScrollHandle,
    work: Option<Task<()>>,
}

impl BotPanel {
    pub fn new(library: SharedLibrary, theme: &'static Theme, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prompt = cx.new(|cx| TextareaState::new(window, cx).auto_grow(PROMPT_LINES, PROMPT_MAX_LINES).placeholder(PLACEHOLDER));
        let panel = Self {
            theme,
            library,
            prompt,
            open: false,
            allow_edits: true,
            backs_up_from: None,
            note: None,
            scope: ScopeKind::Home,
            output: Vec::new(),
            starting: false,
            cancelled: false,
            run: None,
            vault_id: None,
            claude: bot::claude_override(),
            notes: None,
            auth: AuthCheck::default(),
            scroll: ScrollHandle::new(),
            work: None,
        };
        panel.style_prompt(cx);
        panel
    }

    pub fn set_theme(&mut self, theme: &'static Theme, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            self.style_prompt(cx);
            cx.notify();
        }
    }

    fn style_prompt(&self, cx: &mut Context<Self>) {
        let t = self.theme;
        let clear = Color { a: 0.0, ..t.paper };
        let style = InputEditorStyle {
            foreground: t.fg.into(),
            muted_foreground: t.fg_3.into(),
            background: clear.into(),
            border: clear.into(),
            selection: crate::editor::selection_color(t).into(),
            caret: t.fg.into(),
            ..InputEditorStyle::default()
        };
        self.prompt.update(cx, |prompt, cx| {
            prompt.set_editor_style(style);
            cx.notify();
        });
    }

    pub fn set_claude(&mut self, claude: Option<PathBuf>) {
        self.claude = claude;
    }

    pub fn set_notes_ctl(&mut self, notes: Option<NotesCtl>) {
        self.notes = notes;
    }

    pub fn notes_ctl(&self, cx: &App) -> Option<NotesCtl> {
        let served = || cx.try_global::<Control>().and_then(|_| std::env::current_exe().ok());
        self.notes.clone().or_else(|| served().map(|exe| NotesCtl { exe, data_dir: self.library.borrow().store.dir.clone() }))
    }

    pub fn backs_up(&self) -> bool {
        self.backs_up_from.is_some()
    }

    fn remote(&self) -> String {
        self.library.borrow().store.settings().git_remote.clone()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_running(&self) -> bool {
        self.starting || self.run.is_some()
    }

    pub fn allows_edits(&self) -> bool {
        self.allow_edits
    }

    pub fn scope(&self) -> ScopeKind {
        self.scope
    }

    pub fn scope_line(&self) -> &'static str {
        bot::scope_line(self.scope)
    }

    pub fn output(&self) -> &[(Line, String)] {
        &self.output
    }

    pub fn output_text(&self) -> String {
        self.output.iter().map(|(_, text)| text.as_str()).collect()
    }

    pub fn prompt(&self) -> &Entity<TextareaState> {
        &self.prompt
    }

    pub fn prompt_text(&self, cx: &App) -> String {
        self.prompt.read(cx).value().to_string()
    }

    pub fn set_prompt(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt.update(cx, |prompt, cx| prompt.set_value(text, window, cx));
    }

    pub fn request_backup(&mut self, note: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle(Some(true), note, window, cx);
        self.backs_up_from = Some(self.remote());
        self.prompt.update(cx, |prompt, cx| {
            if prompt.value() != BACKUP_REQUEST {
                prompt.replace_all(BACKUP_REQUEST, window, cx);
            }
            prompt.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    pub fn set_allow_edits(&mut self, on: bool, cx: &mut Context<Self>) {
        self.allow_edits = on;
        cx.notify();
    }

    pub fn set_note(&mut self, note: Option<&str>, cx: &mut Context<Self>) {
        self.note = note.map(str::to_owned);
        self.scope = bot::bot_cwd_for(&self.library.borrow().store, note).map_or(ScopeKind::Home, |t| t.kind);
        cx.notify();
    }

    pub fn toggle(&mut self, open: Option<bool>, note: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let open = open.unwrap_or(!self.open);
        if open == self.open {
            return;
        }
        self.open = open;
        if open {
            self.set_note(note, cx);
            if self.prompt_text(cx) == BACKUP_REQUEST {
                self.backs_up_from = Some(self.remote());
            }
            self.prompt.read(cx).focus_handle(cx).focus(window, cx);
        } else {
            self.backs_up_from = None;
            cx.emit(BotPanelEvent::Closed);
        }
        cx.notify();
    }

    fn push(&mut self, line: Line, text: impl Into<String>) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        match self.output.last_mut() {
            Some((last, held)) if *last == line => held.push_str(&text),
            _ => self.output.push((line, text)),
        }
        self.scroll.scroll_to_bottom();
    }

    pub fn press_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.run.is_some() {
            self.stop();
            return;
        }
        if self.starting {
            self.cancelled = true;
            cx.notify();
            return;
        }
        if self.prompt_text(cx).trim().is_empty() {
            self.prompt.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        cx.emit(BotPanelEvent::RunPressed);
    }

    pub fn stop(&self) {
        if let Some(run) = &self.run {
            run.stop();
        }
    }

    pub fn run(&mut self, note: Option<&str>, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        self.set_note(note, cx);
        self.output.clear();
        let prompt = self.prompt_text(cx);
        let (target, writable) = {
            let library = self.library.borrow();
            (bot::bot_cwd_for(&library.store, note), library.is_writable())
        };
        let claude: Option<Spec> = bot::find_claude(self.claude.as_deref());
        let node = bot::node_for(claude.as_ref());
        let allow_edits = self.allow_edits;
        let env = bot::process_env();
        let notes = self.notes_ctl(cx);
        let backs_up = self.backs_up();
        if !writable || prompt.trim().is_empty() || claude.is_none() {
            let request = Request { prompt: &prompt, allow_edits, writable, running: false, claude, node, env, notes, backs_up };
            let refused = bot::prepare(request, target, &self.auth);
            self.prepared(refused, cx);
            return;
        }
        let auth = self.auth.clone();
        self.starting = true;
        self.cancelled = false;
        cx.notify();
        let preparing = cx.background_executor().spawn(async move {
            let request = Request { prompt: &prompt, allow_edits, writable, running: false, claude, node, env, notes, backs_up };
            bot::prepare(request, target, &auth)
        });
        self.work = Some(cx.spawn(async move |this, cx| {
            let prepared = preparing.await;
            let _ = this.update(cx, |this, cx| this.prepared(prepared, cx));
        }));
    }

    fn prepared(&mut self, prepared: Result<Prepared, String>, cx: &mut Context<Self>) {
        self.starting = false;
        if std::mem::take(&mut self.cancelled) {
            self.push(Line::Meta, bot::end_line(None));
            cx.notify();
            return;
        }
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.push(Line::Err, format!("{error}\n"));
                cx.notify();
                return;
            }
        };
        match bot::spawn_run(&prepared.launch, &prepared.target, prepared.plan.clone(), &prepared.env) {
            Ok(run) => {
                self.vault_id = prepared.target.vault_id.clone();
                self.run = Some(run);
                self.watch(cx);
            }
            Err(err) => self.push(Line::Err, format!("\nCould not start \"{}\": {err}\n", prepared.launch.file.display())),
        }
        cx.notify();
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        self.work = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let ended = this.update(cx, |this, cx| this.drain(cx)).unwrap_or(true);
                if ended {
                    break;
                }
            }
        }));
    }

    fn drain(&mut self, cx: &mut Context<Self>) -> bool {
        let mut seen = Vec::new();
        if let Some(run) = &self.run {
            while let Ok(event) = run.events.try_recv() {
                seen.push(event);
            }
        }
        let ended = seen.into_iter().any(|event| self.apply(event, cx));
        if self.run.is_none() {
            return true;
        }
        cx.notify();
        ended
    }

    pub fn apply(&mut self, event: BotEvent, cx: &mut Context<Self>) -> bool {
        match event {
            BotEvent::Start { cwd, focus, plan } => {
                self.push(Line::Meta, bot::start_line(plan.as_deref()));
                self.push(Line::Meta, bot::working_line(&cwd, focus.as_deref()));
            }
            BotEvent::Out(text) => self.push(Line::Plain, text),
            BotEvent::Err(text) => self.push(Line::Err, text),
            BotEvent::End { code, error } => {
                match error {
                    Some(error) => self.push(Line::Err, format!("\n{error}\n")),
                    None => self.push(Line::Meta, bot::end_line(code)),
                }
                self.run = None;
                if self.backs_up_from.as_ref().is_some_and(|before| *before != self.remote()) {
                    self.backs_up_from = None;
                }
                let vault_id = self.vault_id.take();
                if let Some(id) = &vault_id
                    && self.library.borrow().is_writable()
                {
                    let _ = self.library.borrow_mut().store.scan_vault(id, &ScanOpts::default());
                }
                cx.emit(BotPanelEvent::Finished { vault_id });
                cx.notify();
                return true;
            }
        }
        cx.notify();
        false
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = &event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "enter" if mods.secondary(cx) && !mods.alt => self.press_run(window, cx),
            "escape" if !mods.modified() => self.toggle(Some(false), None, window, cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn icon_button(&self, id: &'static str, icon: &'static str, label: &'static str, tip: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .aria_label(label)
            .flex_none()
            .size(CONTROL_SM_H)
            .flex()
            .items_center()
            .justify_center()
            .rounded(R_SM)
            .text_color(t.fg_2)
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover).text_color(t.fg))
            .child(svg().path(icon).size(ICON_SM).flex_none().text_color(t.fg_2))
            .tooltip(crate::window::tip(tip, t))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.toggle(Some(false), None, window, cx)))
            .test_support()
            .into_any_element()
    }

    fn allow_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.allow_edits;
        div()
            .id("bot-allow")
            .debug_selector(|| "bot-allow".into())
            .role(Role::CheckBox)
            .aria_label(ALLOW_EDITS)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .flex()
            .flex_none()
            .items_center()
            .gap(S2)
            .text_size(T_SM)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_allow_edits(!on, cx)))
            .child(check_box(self.theme, on))
            .child(ALLOW_EDITS)
            .test_support()
            .into_any_element()
    }

    fn head(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        div()
            .debug_selector(|| "bot-head".into())
            .flex()
            .items_center()
            .gap(S2)
            .text_size(T_SM)
            .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(TITLE))
            .child(
                div()
                    .id("bot-scope")
                    .debug_selector(|| "bot-scope".into())
                    .min_w_0()
                    .max_w(relative(SCOPE_SHARE))
                    .truncate()
                    .font_family(FONT_MONO)
                    .text_size(T_XS)
                    .text_color(t.fg_3)
                    .child(self.scope_line())
                    .tooltip(crate::window::tip(self.scope_line(), t)),
            )
            .child(div().flex_1())
            .child(self.allow_row(cx))
            .child(self.icon_button("bot-close", "icons/x.svg", CLOSE, CLOSE_TIP, cx))
    }

    fn run_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let label = if self.is_running() { STOP } else { RUN };
        div()
            .id("bot-run")
            .debug_selector(|| "bot-run".into())
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(CONTROL_H)
            .px(S3)
            .rounded(R_SM)
            .bg(t.accent)
            .text_color(t.accent_fg)
            .text_size(T_SM)
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(move |s| s.bg(t.accent_hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.press_run(window, cx);
                }),
            )
            .child(label)
            .test_support()
            .into_any_element()
    }

    fn prompt_field(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let focused = self.prompt.read(cx).focus_handle(cx).is_focused(window);
        div()
            .id("bot-prompt")
            .debug_selector(|| "bot-prompt".into())
            .aria_label(PROMPT_LABEL)
            .flex_1()
            .min_w_0()
            .min_h(BOT_PROMPT_MIN_H)
            .flex()
            .py(S2)
            .px(S3)
            .rounded(R_SM)
            .border(HAIRLINE)
            .border_color(if focused { t.focus } else { t.field })
            .when(focused, |field| {
                field.shadow(vec![BoxShadow {
                    color: Color { a: FOCUS_HALO_ALPHA, ..t.focus }.into(),
                    offset: point(Pixels::ZERO, Pixels::ZERO),
                    blur_radius: Pixels::ZERO,
                    spread_radius: FOCUS_HALO,
                    inset: false,
                }])
            })
            .bg(t.paper)
            .text_size(T_SM)
            .line_height(relative(PROMPT_LINE))
            .text_color(t.fg)
            .when(self.is_running(), |field| field.opacity(RUNNING_OPACITY))
            .capture_key_down(cx.listener(Self::key))
            .child(div().flex_1().min_w_0().child(Textarea::new(&self.prompt)))
            .into_any_element()
    }

    fn output_block(&self) -> Option<AnyElement> {
        if self.output.is_empty() {
            return None;
        }
        let t = self.theme;
        let mut text = String::new();
        let mut colors: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        for (line, piece) in &self.output {
            let start = text.len();
            text.push_str(piece);
            let color = match line {
                Line::Plain => None,
                Line::Meta => Some(t.fg_3),
                Line::Err => Some(t.danger),
            };
            if let Some(color) = color {
                colors.push((start..text.len(), HighlightStyle { color: Some(color.into()), ..HighlightStyle::default() }));
            }
        }
        Some(
            div()
                .id("bot-output")
                .debug_selector(|| "bot-output".into())
                .role(Role::Log)
                .min_h(BOT_OUTPUT_MIN_H)
                .max_h(BOT_OUTPUT_MAX_H)
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .py(S2)
                .px(S3)
                .rounded(R_MD)
                .bg(t.well)
                .font_family(FONT_MONO)
                .text_size(T_XS)
                .line_height(relative(OUTPUT_LINE))
                .text_color(t.fg)
                .child(StyledText::new(SharedString::from(text)).with_highlights(colors))
                .into_any_element(),
        )
    }
}

impl Render for BotPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        let t = self.theme;
        div()
            .id("bot-panel")
            .debug_selector(|| "bot-panel".into())
            .role(Role::Region)
            .aria_label(TITLE)
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .gap(S2)
            .max_h(relative(PANEL_SHARE))
            .pt(S2)
            .px(S3)
            .pb(S3)
            .border_t(HAIRLINE)
            .border_color(t.line_2)
            .bg(t.base)
            .text_color(t.fg)
            .child(self.head(cx))
            .child(div().flex().items_end().gap(S2).child(self.prompt_field(window, cx)).child(self.run_button(cx)))
            .children(self.output_block())
            .into_any_element()
    }
}
