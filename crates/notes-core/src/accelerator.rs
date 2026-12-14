use crate::js;

const MODIFIERS: [&str; 12] = ["commandorcontrol", "cmdorctrl", "control", "ctrl", "alt", "option", "shift", "super", "meta", "command", "cmd", "altgr"];
const NAMED_KEYS: [&str; 23] = [
    "space",
    "tab",
    "backspace",
    "delete",
    "insert",
    "return",
    "enter",
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "pageup",
    "pagedown",
    "escape",
    "esc",
    "plus",
    "numadd",
    "numsub",
    "nummult",
    "numdiv",
    "numdec",
];
const SINGLE_KEY_SYMBOLS: &str = "`~!@#$%^&*()-_=+[]{};:'\",.<>/?\\|";

fn is_single_key(key: &str) -> bool {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => c.is_ascii_alphanumeric() || SINGLE_KEY_SYMBOLS.contains(c),
        _ => false,
    }
}

fn is_function_key(key: &str) -> bool {
    let Some(number) = key.strip_prefix(['f', 'F']) else { return false };
    let valid_digits = number.bytes().all(|b| b.is_ascii_digit()) && !number.starts_with('0');
    valid_digits && number.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n))
}

fn is_numpad_digit(key: &str) -> bool {
    let b = key.as_bytes();
    b.len() == 4 && b[..3].eq_ignore_ascii_case(b"num") && b[3].is_ascii_digit()
}

fn is_bindable_key(key: &str) -> bool {
    is_single_key(key) || is_function_key(key) || is_numpad_digit(key) || NAMED_KEYS.contains(&key.to_lowercase().as_str())
}

fn mac_modifier_name(part: &str) -> Option<&'static str> {
    Some(match part.to_lowercase().as_str() {
        "commandorcontrol" | "cmdorctrl" | "command" | "cmd" | "super" | "meta" => "Cmd",
        "control" | "ctrl" => "Control",
        "alt" | "option" => "Option",
        _ => return None,
    })
}

fn capitalized(s: &str, rest_lower: bool) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else { return String::new() };
    let rest = chars.as_str();
    format!("{}{}", first.to_uppercase(), if rest_lower { rest.to_lowercase() } else { rest.to_owned() })
}

pub fn parse_accelerator(input: &str, mac: bool) -> Result<String, String> {
    let parts: Vec<&str> = input.split('+').map(js::trim).filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 {
        return Err(format!("A hotkey needs at least one modifier and a key, like {}.", display_accelerator("CommandOrControl+Alt+N", mac).replace(' ', "")));
    }
    let (key, mods) = parts.split_last().unwrap_or((&"", &[]));
    if !mods.iter().all(|m| MODIFIERS.contains(&m.to_lowercase().as_str())) {
        return Err(format!("Unknown modifier in \"{input}\"."));
    }
    if !mods.iter().any(|m| m.to_lowercase() != "shift") {
        let advice = if mac { "Use Cmd, Control, or Option" } else { "Use Ctrl, Alt, or Win" };
        return Err(format!("{advice} together with the key (Shift alone would block normal typing)."));
    }
    if !is_bindable_key(key) {
        return Err(format!("\"{key}\" is not a key that can be bound."));
    }
    let mods: Vec<String> = mods
        .iter()
        .map(|m| match m.to_lowercase().as_str() {
            "ctrl" | "control" => "Control".to_owned(),
            "cmdorctrl" | "commandorcontrol" => "CommandOrControl".to_owned(),
            _ => capitalized(m, true),
        })
        .collect();
    let key = if key.chars().count() == 1 { key.to_uppercase() } else { capitalized(key, false) };
    Ok(format!("{}+{key}", mods.join("+")))
}

pub fn display_accelerator(accelerator: &str, mac: bool) -> String {
    if mac {
        return accelerator.split('+').map(|part| mac_modifier_name(part).unwrap_or(part)).collect::<Vec<_>>().join(" + ");
    }
    let s = crate::js::js_regex!("CommandOrControl|CmdOrCtrl", "i").replace_all(accelerator, "Ctrl");
    let s = crate::js::js_regex!("Control", "i").replace_all(&s, "Ctrl");
    s.replace('+', " + ")
}
