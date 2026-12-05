//! The paths in a file list (`text/uri-list` and the file managers' variants), for display and
//! search.

use std::borrow::Cow;

/// The entries of a file list as a user reads them:<br>
/// empty, `copy`/`cut` (GNOME) and `#` comment lines skipped, CRLF or LF separated, `file://`
/// stripped, percent-decoded. A path never holds a control byte (0x00-0x1F, 0x7F): `%0A` stays
/// encoded and a raw one is encoded, so a name can't split a line or carry a terminal escape.
pub fn paths(list: &[u8]) -> impl Iterator<Item = Cow<'_, [u8]>> {
    list.split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !(line.is_empty() || *line == b"copy" || *line == b"cut" || line.starts_with(b"#")))
        .map(|line| decode(line.strip_prefix(b"file://").unwrap_or(line)))
}

/// Percent-decodes one path. Control bytes never reach the output: an escape that decodes to one
/// is kept as written, and a raw one is written as an escape.
fn decode(path: &[u8]) -> Cow<'_, [u8]> {
    let needs_work = path.iter().any(|&b| b == b'%' || b.is_ascii_control());
    if !needs_work {
        return Cow::Borrowed(path);
    }

    let mut out = Vec::with_capacity(path.len());
    let mut i = 0;
    while i < path.len() {
        let current = path[i];

        if current == b'%'
            && let Some(decoded) = decode_escape(&path[i + 1..])
            && !decoded.is_ascii_control()
        {
            // "%20" becomes a space: write the byte, skip the '%' and both digits
            out.push(decoded);
            i += 3;
        } else if current.is_ascii_control() {
            // a raw control byte (ESC, a tab) is written as "%1B", "%09"
            out.extend_from_slice(format!("%{current:02X}").as_bytes());
            i += 1;
        } else {
            // a plain byte, or a '%' that starts no escape we decode ("%zz", "%0A", a trailing "%")
            out.push(current);
            i += 1;
        }
    }
    Cow::Owned(out)
}

/// The byte of the two hex digits that start `after_percent`, if they are two hex digits.
fn decode_escape(after_percent: &[u8]) -> Option<u8> {
    let [high, low, ..] = *after_percent else {
        return None;
    };
    let high = hex_digit(high)?;
    let low = hex_digit(low)?;
    Some(high * 16 + low)
}

/// The value of one hex digit: '0'-'9', 'a'-'f' or 'A'-'F'.
fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
