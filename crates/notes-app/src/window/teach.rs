use std::path::{Path, PathBuf};

use gpui_kit::{Context, Window};
use notes_core::agent::{skill_file, skill_folder, skill_text, write_skill};
use notes_core::disk::{Disk as _, RealDisk};

use super::NotesWindow;
use crate::confirm_dialog::Question;
use crate::settings_dialog::ButtonKind;

pub const TEACH_TITLE: &str = "Teach Claude Code about Notes?";
pub const TEACH: &str = "Write the skill";
pub const REPLACE_TITLE: &str = "Replace the Notes skill?";
pub const REPLACE: &str = "Replace";
pub const TAUGHT: &str = "Claude Code can use Notes now";
pub const NO_HOME: &str = "Notes could not find your home folder, so it wrote nothing.";

pub fn teach_question(folder: &Path, there: bool) -> Question {
    let folder = folder.display();
    if there {
        Question {
            title: REPLACE_TITLE.to_owned(),
            detail: format!("There is already a skill in {folder}. Notes will write its own over it, and any changes made to that file are lost."),
            confirm: REPLACE,
            kind: ButtonKind::Danger,
        }
    } else {
        Question {
            title: TEACH_TITLE.to_owned(),
            detail: format!(
                "Notes will write a skill, a file of instructions for Claude Code, to {folder}. It explains how to use Notes from anywhere on this computer, how to set up the GitHub backup, and that locked notes are off limits."
            ),
            confirm: TEACH,
            kind: ButtonKind::Primary,
        }
    }
}

fn not_written(err: &std::io::Error) -> String {
    format!("Could not write the skill: {err}")
}

impl NotesWindow {
    pub fn set_home(&mut self, home: Option<PathBuf>) {
        self.home = home;
    }

    pub fn ask_teach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(home) = self.home.clone() else {
            self.show_toast(NO_HOME, None, cx);
            return;
        };
        match RealDisk.exists(&skill_file(&home)) {
            Ok(there) => self.ask(teach_question(&skill_folder(&home), there), window, cx, move |this, window, cx| this.teach(&home, there, window, cx)),
            Err(err) => self.show_toast(not_written(&err), None, cx),
        }
    }

    fn teach(&mut self, home: &Path, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let written = std::env::current_exe().and_then(|exe| write_skill(&RealDisk, home, &skill_text(&exe.to_string_lossy(), cfg!(windows)), replace));
        match written {
            Ok(()) => self.show_toast(TAUGHT, None, cx),
            Err(_) if !replace && RealDisk.may_exist(&skill_file(home)) => self.ask_teach(window, cx),
            Err(err) => self.show_toast(not_written(&err), None, cx),
        }
    }
}
