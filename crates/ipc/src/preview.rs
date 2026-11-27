//! Reading a `TypeSummary::preview` the way clients show and search it.

use std::borrow::Cow;

use percent_encoding::percent_decode;

/// A text preview as UTF-8. A preview cut mid-character loses the incomplete tail; invalid bytes
/// elsewhere become U+FFFD.
pub fn decode_utf8(bytes: &[u8]) -> Cow<'_, str> {
    match str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        Err(e) if e.error_len().is_none() => Cow::Borrowed(str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default()),
        Err(_) => String::from_utf8_lossy(bytes),
    }
}

/// The entries of a file-list preview as a user reads them:<br>
/// empty, `copy`/`cut` (GNOME) and `#` comment lines skipped, CRLF or LF separated, `file://` stripped, percent-decoded.
pub fn file_list_lines(list: &[u8]) -> impl Iterator<Item = Cow<'_, [u8]>> {
    list.split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !(line.is_empty() || *line == b"copy" || *line == b"cut" || line.starts_with(b"#")))
        .map(|line| percent_decode(line.strip_prefix(b"file://").unwrap_or(line)).into())
}
