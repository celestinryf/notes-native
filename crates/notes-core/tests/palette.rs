use notes_core::palette::{
    BODY_NOTES, EMPTY_QUERY_NOTES, PaletteCommand, PaletteNote, Ranked, STRONG_COMMANDS, TITLE_NOTES, WEAK_COMMANDS, commands_only, grouped, mark_query, marks, query_of, rank,
};
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Command {
    id: String,
    title: String,
    keywords: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Note {
    id: String,
    title: String,
    body: String,
    locked: bool,
}

impl PaletteCommand for Command {
    fn title(&self) -> &str {
        &self.title
    }

    fn keywords(&self) -> &str {
        &self.keywords
    }
}

impl PaletteNote for Note {
    fn id(&self) -> &str {
        &self.id
    }

    fn title(&self) -> &str {
        &self.title
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Case {
    query: String,
    query_of: String,
    commands: Vec<Command>,
    notes: Option<Vec<Note>>,
    ranked: Vec<String>,
}

#[derive(Deserialize)]
struct Fixture {
    source: String,
    cases: Vec<Case>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/palette.json")).expect("the palette fixture parses")
}

fn body_match(note: &Note, query: &str) -> bool {
    !note.locked && note.body.to_lowercase().contains(&query.to_lowercase())
}

fn ids(ranked: &[Ranked<Command, Note>]) -> Vec<String> {
    ranked
        .iter()
        .map(|r| match r {
            Ranked::Command(c) => c.id.clone(),
            Ranked::Note(n) => n.id.clone(),
        })
        .collect()
}

fn command(id: &str, title: &str) -> Command {
    Command { id: id.to_owned(), title: title.to_owned(), keywords: String::new() }
}

fn note(id: &str, title: &str, body: &str) -> Note {
    Note { id: id.to_owned(), title: title.to_owned(), body: body.to_owned(), locked: false }
}

fn ranked(query: &str, commands: &[Command], notes: Option<&[Note]>) -> Vec<String> {
    ids(&rank(query, commands, notes, body_match))
}

#[test]
fn the_ranking_matches_notes_app_on_every_fixture_case() {
    let f = fixture();
    assert_eq!(f.source.len(), 40, "the fixture names the notes-app commit");
    assert_eq!(f.cases.len(), 800);
    for case in &f.cases {
        assert_eq!(query_of(&case.query), case.query_of, "queryOf {:?}", case.query);
        let got = ranked(&case.query, &case.commands, case.notes.as_deref());
        assert_eq!(got, case.ranked, "rank {:?}", case.query);
    }
}

#[test]
fn the_fixture_covers_every_branch_of_the_ranking() {
    let f = fixture();
    let with_notes = |c: &&Case| c.notes.is_some();
    assert!(f.cases.iter().any(|c| commands_only(&c.query) && c.notes.as_ref().is_some_and(|n| !n.is_empty()) && !c.ranked.is_empty()));
    assert!(f.cases.iter().filter(with_notes).any(|c| c.query_of.is_empty() && !commands_only(&c.query) && c.ranked.iter().any(|id| id.starts_with('n'))));
    assert!(f.cases.iter().any(|c| c.notes.is_none() && !c.ranked.is_empty()));
    assert!(
        f.cases
            .iter()
            .filter(with_notes)
            .any(|c| !c.query_of.is_empty() && c.ranked.first().is_some_and(|id| id.starts_with('c')) && c.ranked.iter().any(|id| id.starts_with('n')))
    );
    assert!(
        f.cases
            .iter()
            .filter(with_notes)
            .any(|c| !c.query_of.is_empty() && c.ranked.first().is_some_and(|id| id.starts_with('n')) && c.ranked.iter().any(|id| id.starts_with('c')))
    );
    let by_body = |c: &Case| {
        let notes = c.notes.as_deref().unwrap_or_default();
        c.ranked.iter().filter_map(|id| notes.iter().find(|n| n.id == *id)).any(|n| notes_core::search::fuzzy_score(&c.query_of, &n.title) <= 0.0)
    };
    assert!(f.cases.iter().any(by_body), "some note is listed by its body alone");
}

#[test]
fn query_of_drops_one_leading_marker_and_trims() {
    assert_eq!(query_of("  > new tab  "), "new tab");
    assert_eq!(query_of(">>x"), ">x");
    assert_eq!(query_of("\u{a0}plan\u{feff}"), "plan");
    assert_eq!(query_of("a > b"), "a > b");
    assert_eq!(query_of(""), "");
    assert!(commands_only(" \t>"));
    assert!(!commands_only("x>"));
}

#[test]
fn a_leading_marker_lists_only_commands() {
    let commands = [command("c1", "New tab"), command("c2", "Close this tab")];
    let notes = [note("n1", "Tab notes", "tab")];
    assert_eq!(ranked(">tab", &commands, Some(&notes)), ["c1", "c2"]);
    assert_eq!(ranked(" > ", &commands, Some(&notes)), ["c1", "c2"]);
    assert_eq!(ranked("tab", &commands, None), ["c1", "c2"]);
}

#[test]
fn an_empty_query_lists_six_notes_then_every_command() {
    let commands: Vec<Command> = (0..12).map(|i| command(&format!("c{i}"), &format!("Command {i}"))).collect();
    let notes: Vec<Note> = (0..9).map(|i| note(&format!("n{i}"), &format!("Note {i}"), "")).collect();
    let got = ranked("   ", &commands, Some(&notes));
    assert_eq!(got.len(), EMPTY_QUERY_NOTES + commands.len());
    assert_eq!(got[..EMPTY_QUERY_NOTES], ["n0", "n1", "n2", "n3", "n4", "n5"]);
    assert_eq!(got[EMPTY_QUERY_NOTES..], commands.iter().map(|c| c.id.clone()).collect::<Vec<_>>()[..]);
}

#[test]
fn commands_lead_only_when_the_best_scores_five_hundred_or_more() {
    let notes = [note("n1", "zoom notes", "")];
    let strong = [command("c1", "Zoom in")];
    assert!(notes_core::search::fuzzy_score("zoom", "Zoom in") >= 500.0);
    assert_eq!(ranked("zoom", &strong, Some(&notes)), ["c1", "n1"]);
    let weak = [command("c1", "Actual size"), command("c2", "Zoom out")];
    let keyword_only = [Command { id: "c3".into(), title: "Actual size".into(), keywords: "zoom 100% reset".into() }];
    assert!(notes_core::search::fuzzy_score("zoom", "Actual size") < 500.0);
    assert_eq!(ranked("zoom", &keyword_only, Some(&notes)), ["n1", "c3"]);
    let first = rank("zoom", &weak, Some(&notes[..]), body_match);
    assert!(matches!(first[0], Ranked::Command(c) if c.id == "c2"), "Zoom out is the best command and scores high, so commands lead");
}

#[test]
fn title_matches_stop_at_eight_and_body_matches_at_six() {
    let mut notes: Vec<Note> = (0..12).map(|i| note(&format!("t{i}"), &format!("plan {i}"), "")).collect();
    notes.extend((0..9).map(|i| note(&format!("b{i}"), &format!("other {i}"), "the plan")));
    let mut locked = note("lock", "secret", "the plan");
    locked.locked = true;
    notes.push(locked);
    let commands: Vec<Command> = (0..12).map(|i| command(&format!("c{i}"), &format!("plant {i}"))).collect();
    let got = ranked("plan", &commands, Some(&notes));
    let titles = got.iter().filter(|id| id.starts_with('t')).count();
    let bodies = got.iter().filter(|id| id.starts_with('b')).count();
    assert_eq!((titles, bodies), (TITLE_NOTES, BODY_NOTES));
    assert!(!got.contains(&"lock".to_owned()), "a locked note never matches by body");
    let cmds = got.iter().filter(|id| id.starts_with('c')).count();
    assert_eq!(cmds, STRONG_COMMANDS, "plant scores above 500, so ten commands lead");
    let weak_commands: Vec<Command> = (0..12).map(|i| command(&format!("c{i}"), &format!("Pl an {i}"))).collect();
    let got = ranked("plan", &weak_commands, Some(&notes));
    assert_eq!(got.iter().filter(|id| id.starts_with('c')).count(), WEAK_COMMANDS);
    assert!(got[0].starts_with('t'));
}

#[test]
fn groups_keep_their_first_appearance_order() {
    let items = vec![("Notes", 1), ("Go to", 2), ("Notes", 3), ("View", 4), ("Go to", 5)];
    assert_eq!(grouped(items, |i| i.0), vec![("Notes", 1), ("Notes", 3), ("Go to", 2), ("Go to", 5), ("View", 4)]);
}

#[test]
fn marks_prefer_the_whole_query_then_letters_in_order() {
    assert_eq!(marks("Close this tab", "this"), vec![6..10]);
    assert_eq!(marks("Close this tab", "  THIS "), vec![6..10]);
    assert_eq!(marks("Close this tab", "ctb"), vec![0..1, 6..7, 13..14]);
    assert_eq!(marks("Café plans", "fé p"), vec![2..7]);
    assert_eq!(marks("New tab", ""), Vec::<std::ops::Range<usize>>::new());
    assert_eq!(marks("New tab", "zz"), Vec::<std::ops::Range<usize>>::new());
    assert_eq!(mark_query(">  tab"), "tab");
    assert_eq!(mark_query("  > tab"), "  > tab");
}
