//! URL pieces for hyperlinks.

/// `encodeURIComponent`.
///
/// ```
/// use ccstatusline_rust::uri::encode_component;
/// assert_eq!(encode_component("my app#1"), "my%20app%231");
/// assert_eq!(encode_component("a-b_c.d!~*'()"), "a-b_c.d!~*'()");
/// ```
pub fn encode_component(segment: &str) -> String {
    let mut encoded = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Encodes each `/`-separated segment, keeping the slashes.
pub fn encode_path(path: &str) -> String {
    path.split('/').map(encode_component).collect::<Vec<_>>().join("/")
}

/// An OSC 8 hyperlink around `text`. A URL holding a space or a control
/// character could end the sequence early, so it gets no link.
pub fn hyperlink(url: &str, text: &str) -> String {
    if url.contains(|character: char| character <= ' ' || character.is_control()) {
        return text.to_string();
    }
    format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_links() {
        assert_eq!(encode_path("/srv/a b/c?d"), "/srv/a%20b/c%3Fd");
        assert_eq!(hyperlink("https://x/y", "t"), "\x1b]8;;https://x/y\x1b\\t\x1b]8;;\x1b\\");
        assert_eq!(hyperlink("https://x/y z", "t"), "t");
        assert_eq!(hyperlink("https://x/y\x07z", "t"), "t");
        assert_eq!(encode_path("/caf\u{e9}/\u{1f600}"), "/caf%C3%A9/%F0%9F%98%80");
    }
}
