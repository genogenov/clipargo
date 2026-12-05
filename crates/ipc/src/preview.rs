//! Reading a `TypeSummary::preview` the way clients show and search it.

use std::borrow::Cow;

/// A text preview as UTF-8. A preview cut mid-character loses the incomplete tail; invalid bytes
/// elsewhere become U+FFFD.
pub fn decode_utf8(bytes: &[u8]) -> Cow<'_, str> {
    match str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        Err(e) if e.error_len().is_none() => Cow::Borrowed(str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default()),
        Err(_) => String::from_utf8_lossy(bytes),
    }
}
