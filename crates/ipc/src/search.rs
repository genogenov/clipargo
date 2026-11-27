//! Case-insensitive matching over entry previews, shared by every client.
//!
//! Text is folded once per entry (`search_text`) and once per query (`Query::new`), so a match is
//! a plain substring search over already folded text.

use std::sync::OnceLock;

use crate::{
    preview::{decode_utf8, file_list_lines},
    protocol::v1::models::{EntrySummary, Kind},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MatchMode {
    /// The query as typed, spaces included, is a substring.
    #[default]
    Literal,
    /// Every whitespace-separated word of the query is a substring, in any order.
    AllWords,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryChange {
    Same,
    Narrower,
    Wider,
    Different,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    folded: String,
    mode: MatchMode,
}

impl Query {
    pub fn new(text: &str, mode: MatchMode) -> Self {
        let mut folded = String::new();
        fold_into(text, &mut folded);
        Self { folded, mode }
    }

    pub fn is_empty(&self) -> bool {
        match self.mode {
            MatchMode::Literal => self.folded.is_empty(),
            MatchMode::AllWords => self.folded.split_whitespace().next().is_none(),
        }
    }

    /// A query that contains the previous one matches a subset of its entries. In `AllWords` mode
    /// too: words hold no whitespace, so every previous word lies inside one of the new words.
    pub fn change_from(&self, previous: &Query) -> QueryChange {
        if self.mode != previous.mode {
            QueryChange::Different
        } else if self.folded == previous.folded {
            QueryChange::Same
        } else if self.folded.contains(previous.folded.as_str()) {
            QueryChange::Narrower
        } else if previous.folded.contains(self.folded.as_str()) {
            QueryChange::Wider
        } else {
            QueryChange::Different
        }
    }

    pub fn matches(&self, search_text: &str) -> bool {
        match self.mode {
            MatchMode::Literal => search_text.contains(self.folded.as_str()),
            MatchMode::AllWords => self.folded.split_whitespace().all(|word| search_text.contains(word)),
        }
    }
}

/// The folded text an entry is searched by: text, markdown and raw html previews, file lists as
/// their decoded names. Images, passwords and "Other" are skipped. The types of an entry are encodings of one copy,
/// so only the first text-like type and the first file list (the daemon's preferred ones) are used.
/// The two are separated by \0(NUL), which a typed query doesn't hold, so no match spans multiple types.
pub fn search_text(entry: &EntrySummary) -> Box<str> {
    if entry.types.iter().any(|t| t.kind == Kind::Password) {
        return Box::default();
    }
    let mut out = String::new();
    let (mut has_text, mut has_files) = (false, false);
    for t in &entry.types {
        match t.kind {
            Kind::Text | Kind::Markdown | Kind::Html if !has_text => {
                has_text = true;
                add_separator(&mut out);
                fold_into(&decode_utf8(&t.preview), &mut out);
            }
            Kind::File if !has_files => {
                has_files = true;
                add_separator(&mut out);
                for (n, name) in file_list_lines(&t.preview).enumerate() {
                    if n > 0 {
                        out.push('\n');
                    }
                    fold_into(&decode_utf8(&name), &mut out);
                }
            }
            Kind::Text | Kind::Markdown | Kind::Html | Kind::File | Kind::Image | Kind::Password | Kind::Other => {}
        }
    }
    out.into_boxed_str()
}

fn add_separator(out: &mut String) {
    if !out.is_empty() {
        out.push('\0');
    }
}

const PAGE_COUNT: usize = (char::MAX as usize >> 8) + 1;

type UnicodeCharPage = [char; 256];

/// Folded chars are cached per page of 256 code points, each page built the first time one of its chars is folded.
/// A page without case (all but a few dozen of the 4352) stays `None`, and its chars fold to themselves.
static UNICODE_CASE_FOLDED_PAGES: [OnceLock<Option<Box<UnicodeCharPage>>>; PAGE_COUNT] = [const { OnceLock::new() }; PAGE_COUNT];

/// Simple case folding: each character maps to `lower(upper(c))`, which puts
/// every case variant in one class (σ/ς/Σ, s/ſ/S, k/K/K-sign, µ/μ/Μ). Neither direction alone does
/// that. When a mapping gives more than one character (ß → SS), the character falls back to
/// `lower(c)` if that is one character, else stays as it is: full folding (ß = ss) is not covered.
pub fn fold_into(text: &str, out: &mut String) {
    out.reserve(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        // ASCII fast path
        let (ascii, tail) = rest.split_at(ascii_prefix_len(rest.as_bytes()));
        let start = out.len();
        out.push_str(ascii);
        out[start..].make_ascii_lowercase();

        // non ASCII slower path using the cached folds.
        let (other, tail) = tail.split_at(tail.bytes().position(|b| b.is_ascii()).unwrap_or(tail.len()));
        out.extend(other.chars().map(fold_cached));

        // found more ASCII - loop to the fast path.
        rest = tail;
    }
}

fn ascii_prefix_len(bytes: &[u8]) -> usize {
    let blocks = bytes.as_chunks::<16>().0.iter().take_while(|block| block.is_ascii()).count() * 16;
    blocks + bytes[blocks..].iter().position(|b| !b.is_ascii()).unwrap_or(bytes.len() - blocks)
}

/// TODO: this can be done statically compile time with a build script for shaving offa few µs.
fn fold_cached(c: char) -> char {
    let index = c as usize >> 8;
    let page = UNICODE_CASE_FOLDED_PAGES[index].get_or_init(|| fold_page(index));
    page.as_ref().map_or(c, |page| page[c as usize & 255])
}

fn fold_page(index: usize) -> Option<Box<UnicodeCharPage>> {
    let mut page = Box::new(['\0'; 256]);
    let mut cased = false;
    for (cp, slot) in ((index << 8) as u32..).zip(page.iter_mut()) {
        // Surrogates (U+D800..U+DFFF) are not chars and are never looked up.
        let Some(c) = char::from_u32(cp) else { continue };
        *slot = fold_char(c);
        cased |= *slot != c;
    }
    cased.then_some(page)
}

fn fold_char(c: char) -> char {
    single(c.to_uppercase())
        .and_then(|upper| single(upper.to_lowercase()))
        .or_else(|| single(c.to_lowercase()))
        .unwrap_or(c)
}

fn single(mut chars: impl Iterator<Item = char>) -> Option<char> {
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}
