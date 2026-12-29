use std::collections::HashMap;
use std::sync::OnceLock;

const FIRST: u8 = b' ';
const NONE: char = '\u{fffd}';

fn fonts() -> &'static HashMap<String, Vec<char>> {
    static FONTS: OnceLock<HashMap<String, Vec<char>>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let fonts: HashMap<String, String> = serde_json::from_str(include_str!("../../assets/symbols/symbols.json")).expect("the bundled symbol fonts parse");
        fonts.into_iter().map(|(font, shown)| (font, shown.chars().collect())).collect()
    })
}

pub fn shown(font: &str, code: u8) -> Option<char> {
    let at = usize::from(code.checked_sub(FIRST)?);
    fonts().get(&font.to_uppercase())?.get(at).copied().filter(|c| *c != NONE)
}
