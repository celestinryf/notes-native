use crate::js::js_regex;

pub fn windows_clipboard_html(data: &[u8]) -> Option<String> {
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    let data = String::from_utf8_lossy(&data[..end]);
    let header = js_regex!(r"^(?:[A-Za-z]+:[^\r\n<]*(?:\r\n|\r|\n)?)+").find(&data).map_or(0, |found| found.end());
    let html = data[header..].trim();
    html.contains('<').then(|| html.to_owned())
}
