use notes_core::accelerator::{KeyEvent, Pressed, accelerator_from_event, hotkey_text, parse_accelerator};

fn key(key: &str) -> KeyEvent<'_> {
    KeyEvent { key, ..KeyEvent::default() }
}

fn value(text: &str) -> Pressed {
    Pressed::Value(text.to_owned())
}

fn partial(text: &str) -> Pressed {
    Pressed::Partial(text.to_owned())
}

#[test]
fn a_modifier_alone_is_partial_and_lists_what_is_held() {
    assert_eq!(accelerator_from_event(&KeyEvent { ctrl: true, ..key("Control") }), partial("Control+"));
    assert_eq!(accelerator_from_event(&KeyEvent { ctrl: true, alt: true, ..key("Alt") }), partial("Control+Alt+"));
    assert_eq!(accelerator_from_event(&KeyEvent { shift: true, ..key("Shift") }), partial("Shift+"));
    assert_eq!(accelerator_from_event(&KeyEvent { meta: true, ..key("Meta") }), partial("Super+"));
    assert_eq!(accelerator_from_event(&KeyEvent { alt: true, ..key("AltGraph") }), partial("Alt+"));
    assert_eq!(accelerator_from_event(&key("OS")), partial("+"), "no modifier held gives a lone plus, as in notes-app");
}

#[test]
fn a_key_alone_has_no_modifiers() {
    assert_eq!(accelerator_from_event(&key("n")), value("N"));
    assert_eq!(accelerator_from_event(&key("F5")), value("F5"));
    assert_eq!(accelerator_from_event(&key("Tab")), value("Tab"));
}

#[test]
fn each_modifier_set_is_written_in_order() {
    let n = key("n");
    assert_eq!(accelerator_from_event(&KeyEvent { ctrl: true, ..n }), value("Control+N"));
    assert_eq!(accelerator_from_event(&KeyEvent { alt: true, ..n }), value("Alt+N"));
    assert_eq!(accelerator_from_event(&KeyEvent { shift: true, ..n }), value("Shift+N"));
    assert_eq!(accelerator_from_event(&KeyEvent { meta: true, ..n }), value("Super+N"));
    assert_eq!(accelerator_from_event(&KeyEvent { ctrl: true, alt: true, shift: true, meta: true, ..n }), value("Control+Alt+Shift+Super+N"));
    assert_eq!(accelerator_from_event(&KeyEvent { meta: true, ctrl: true, ..n }), value("Control+Super+N"), "the order does not follow the press");
}

#[test]
fn named_keys_take_their_accelerator_names() {
    let names = [("+", "Plus"), (" ", "Space"), ("Escape", "Esc"), ("ArrowUp", "Up"), ("ArrowDown", "Down"), ("ArrowLeft", "Left"), ("ArrowRight", "Right")];
    for (pressed, name) in names {
        assert_eq!(accelerator_from_event(&KeyEvent { ctrl: true, ..key(pressed) }), value(&format!("Control+{name}")), "{pressed:?}");
    }
    assert_eq!(accelerator_from_event(&KeyEvent { ctrl: true, ..key("PageDown") }), value("Control+PageDown"));
}

#[test]
fn the_numpad_is_named_by_its_code() {
    let pad = |code| KeyEvent { key: "x", code, ctrl: true, ..KeyEvent::default() };
    assert_eq!(accelerator_from_event(&pad("NumpadAdd")), value("Control+numadd"));
    assert_eq!(accelerator_from_event(&pad("NumpadSubtract")), value("Control+numsub"));
    assert_eq!(accelerator_from_event(&pad("NumpadMultiply")), value("Control+nummult"));
    assert_eq!(accelerator_from_event(&pad("NumpadDivide")), value("Control+numdiv"));
    assert_eq!(accelerator_from_event(&pad("NumpadDecimal")), value("Control+numdec"));
    assert_eq!(accelerator_from_event(&pad("Numpad7")), value("Control+num7"));
    assert_eq!(accelerator_from_event(&pad("Numpad10")), value("Control+X"), "only one digit is a numpad digit");
}

#[test]
fn one_character_keys_are_upper_cased() {
    assert_eq!(accelerator_from_event(&KeyEvent { ctrl: true, ..key("é") }), value("Control+É"));
    assert_eq!(accelerator_from_event(&KeyEvent { ctrl: true, ..key("ß") }), value("Control+SS"), "toUpperCase can lengthen a key");
    assert_eq!(accelerator_from_event(&KeyEvent { ctrl: true, ..key("😀") }), value("Control+😀"), "a key two UTF-16 units long is kept as is");
}

#[test]
fn mac_and_windows_names_read_back_the_same_accelerator() {
    let Pressed::Value(pressed) = accelerator_from_event(&KeyEvent { ctrl: true, alt: true, ..key("n") }) else { panic!("a full press") };
    assert_eq!(hotkey_text(&pressed, false), "Ctrl+Alt+N");
    assert_eq!(hotkey_text(&pressed, true), "Control+Option+N");
    let Pressed::Value(pressed) = accelerator_from_event(&KeyEvent { meta: true, shift: true, ..key("j") }) else { panic!("a full press") };
    assert_eq!(pressed, "Shift+Super+J");
    assert_eq!(hotkey_text(&pressed, true), "Shift+Cmd+J");
    assert_eq!(hotkey_text(&pressed, false), "Shift+Super+J");
    assert_eq!(parse_accelerator(&pressed, true), Ok("Shift+Super+J".to_owned()));
    assert_eq!(hotkey_text("CommandOrControl+Alt+N", false), "Ctrl+Alt+N");
    assert_eq!(hotkey_text("CommandOrControl+Alt+N", true), "Cmd+Option+N");
}
