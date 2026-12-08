//! Case-insensitive search over entry previews (`clipargo_ipc::search`): the fold every client and
//! the daemon share, the text an entry is searched by, and how a query matches and changes.

use clipargo_ipc::{
    protocol::v1::models::{EntrySummary, Kind, TypeSummary},
    search::{MatchMode, Query, QueryChange, fold_into, search_text},
};

fn fold(text: &str) -> String {
    let mut out = String::new();
    fold_into(text, &mut out);
    out
}

/// The definition, one char at a time with std's mappings: lower(upper(c)) when both are single
/// chars, else lower(c) when that is single, else c.
fn reference(c: char) -> char {
    fn single(mut chars: impl Iterator<Item = char>) -> Option<char> {
        let c = chars.next()?;
        chars.next().is_none().then_some(c)
    }
    single(c.to_uppercase())
        .and_then(|upper| single(upper.to_lowercase()))
        .or_else(|| single(c.to_lowercase()))
        .unwrap_or(c)
}

fn typed(kind: Kind, mime: &str, preview: &[u8]) -> TypeSummary {
    TypeSummary {
        mime: mime.into(),
        size: preview.len() as u64,
        kind,
        thumb: None,
        file_count: None,
        preview: preview.to_vec(),
    }
}

fn entry(types: Vec<TypeSummary>) -> EntrySummary {
    EntrySummary {
        id: 1,
        seq: 1,
        time_ms: 0,
        pinned: false,
        types,
        score: None,
        file_op: None,
    }
}

fn text(preview: &str) -> TypeSummary {
    typed(Kind::Text, "text/plain;charset=utf-8", preview.as_bytes())
}

fn literal(query: &str) -> Query {
    Query::new(query, MatchMode::Literal)
}

fn all_words(query: &str) -> Query {
    Query::new(query, MatchMode::AllWords)
}

#[test]
fn every_scalar_value_folds_to_its_simple_case_fold() {
    let mut mismatches = Vec::new();
    for c in (0..=char::MAX as u32).filter_map(char::from_u32) {
        let folded = fold(c.encode_utf8(&mut [0; 4]));
        if folded.chars().ne([reference(c)]) {
            mismatches.push((c, folded));
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} mismatches, first: {:?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(5)]
    );
}

#[test]
fn a_string_folds_char_by_char_across_ascii_runs_and_utf8_lengths() {
    // ASCII runs longer and shorter than the 16-byte blocks, between 2-, 3- and 4-byte chars,
    // a page boundary (U+00FF / U+0100) and the last scalar.
    let text = "Hello WORLD, this is ASCII longer than sixteen bytes: Σίσυφος ΟΔΟΣ ſ K \u{FF}\u{100} \
                ĲĳǄ Ꭰꭰ 𐐀𐐨 Straße İ \u{10FFFF} END";
    let expected: String = text.chars().map(reference).collect();
    assert_eq!(fold(text), expected);
}

#[test]
fn case_variants_fold_together_where_one_direction_alone_would_miss_some() {
    // Greek final sigma, long s, the Kelvin and micro signs, Cyrillic.
    assert_eq!(fold("ΟΔΟΣ"), fold("οδος"));
    assert_eq!(fold("ς"), fold("σ"));
    assert_eq!(fold("ſ"), "s");
    assert_eq!(fold("\u{212A}"), "k");
    assert_eq!(fold("µ"), fold("Μ"));
    assert_eq!(fold("СОФИЯ ЁЖ"), "софия ёж");
    // Full folding is not covered: ß stays ß (its upper case is two chars).
    assert_eq!(fold("Straße"), "straße");
}

#[test]
fn fold_into_appends() {
    let mut out = String::from("kept ");
    fold_into("ABC", &mut out);
    assert_eq!(out, "kept abc");
}

#[test]
fn a_text_entry_is_searched_by_its_folded_preview_with_an_incomplete_tail_dropped() {
    let mut preview = "Error in CONFIG ✓".as_bytes().to_vec();
    preview.truncate(preview.len() - 1); // a 5 KiB head that ends inside "✓"
    let search = search_text(&entry(vec![typed(Kind::Text, "text/plain", &preview)]));
    assert_eq!(&*search, "error in config ");

    // Invalid bytes elsewhere become U+FFFD; NUL is kept.
    let search = search_text(&entry(vec![typed(Kind::Text, "text/plain", b"a\xffb\0c")]));
    assert_eq!(&*search, "a\u{fffd}b\0c");
}

#[test]
fn html_is_searched_raw_and_markdown_as_text() {
    let html = search_text(&entry(vec![typed(Kind::Html, "text/html", b"<B>Bold</B>")]));
    assert_eq!(&*html, "<b>bold</b>");
    let markdown = search_text(&entry(vec![typed(Kind::Markdown, "text/markdown", b"# Title")]));
    assert_eq!(&*markdown, "# title");
}

#[test]
fn a_file_list_is_searched_by_its_decoded_names() {
    let gnome = b"copy\nfile:///home/u/My%20Docs/R%C3%A9sum%C3%A9.PDF\nfile:///tmp/b";
    let search = search_text(&entry(vec![typed(Kind::File, "x-special/gnome-copied-files", gnome)]));
    assert_eq!(&*search, "/home/u/my docs/résumé.pdf\n/tmp/b");

    // CRLF lines, `#` comments, empty lines, a GNOME `cut` line and non-file URIs.
    let uris = b"# comment\r\nfile:///a%2Fb\r\n\r\ncut\r\nsmb://host/Share\r\n";
    let search = search_text(&entry(vec![typed(Kind::File, "text/uri-list", uris)]));
    assert_eq!(&*search, "/a/b\nsmb://host/share");

    // Percent-escapes that decode to invalid UTF-8 become U+FFFD instead of failing.
    let search = search_text(&entry(vec![typed(Kind::File, "text/uri-list", b"file:///x%FFy")]));
    assert_eq!(&*search, "/x\u{fffd}y");
}

#[test]
fn only_the_first_text_type_and_the_first_file_list_are_used_separated_by_nul() {
    let search = search_text(&entry(vec![
        typed(Kind::File, "text/uri-list", b"file:///first/List"),
        typed(Kind::File, "x-special/gnome-copied-files", b"copy\nfile:///second/list"),
        typed(Kind::Image, "image/png", b""),
        text("First TEXT"),
        typed(Kind::Html, "text/html", b"<p>second text</p>"),
    ]));
    assert_eq!(&*search, "/first/list\0first text");
}

#[test]
fn images_and_other_types_have_no_search_text_and_a_password_entry_has_none_at_all() {
    let image = search_text(&entry(vec![typed(Kind::Image, "image/png", b"")]));
    let other = search_text(&entry(vec![typed(Kind::Other, "application/x-thing", b"payload")]));
    let password = search_text(&entry(vec![
        text("hunter2"),
        typed(Kind::Password, "x-kde-passwordManagerHint", b"secret"),
    ]));
    assert_eq!((&*image, &*other, &*password), ("", "", ""));
    assert!(!literal("hunter").matches(&password));
    // The empty query matches everything, these entries included.
    assert!(literal("").matches(&password));
}

#[test]
fn a_match_never_spans_two_types() {
    let search = search_text(&entry(vec![typed(Kind::File, "text/uri-list", b"file:///docs/report"), text("draft")]));
    assert!(literal("report").matches(&search));
    assert!(literal("draft").matches(&search));
    assert!(!literal("reportdraft").matches(&search));
    assert!(!literal("report draft").matches(&search));
}

#[test]
fn a_literal_query_is_one_case_insensitive_substring_spaces_included() {
    let search = search_text(&entry(vec![text("Clipboard Manager for WAYLAND")]));
    assert!(literal("manager for").matches(&search));
    assert!(literal("WAYLAND").matches(&search));
    assert!(!literal("for manager").matches(&search));
    assert!(!literal("manager  for").matches(&search));
}

#[test]
fn an_all_words_query_needs_every_word_in_any_order() {
    let search = search_text(&entry(vec![text("Clipboard Manager for WAYLAND")]));
    assert!(all_words("wayland clip").matches(&search));
    assert!(all_words("  manager   CLIPBOARD ").matches(&search));
    assert!(!all_words("wayland x11").matches(&search));
}

#[test]
fn an_empty_query_is_empty_and_whitespace_is_empty_only_for_all_words() {
    assert!(literal("").is_empty());
    assert!(all_words("").is_empty());
    assert!(all_words(" \t ").is_empty());
    assert!(!literal(" ").is_empty());
    assert!(!literal(" ").matches("nospace"));
}

#[test]
fn a_query_change_says_whether_its_matches_narrow_or_widen() {
    assert_eq!(literal("conf").change_from(&literal("conf")), QueryChange::Same);
    assert_eq!(literal("CONF").change_from(&literal("conf")), QueryChange::Same);
    assert_eq!(literal("conf").change_from(&literal("con")), QueryChange::Narrower);
    assert_eq!(literal("con").change_from(&literal("conf")), QueryChange::Wider);
    assert_eq!(literal("conf").change_from(&literal("")), QueryChange::Narrower);
    assert_eq!(literal("").change_from(&literal("conf")), QueryChange::Wider);
    assert_eq!(literal("main").change_from(&literal("conf")), QueryChange::Different);
    // The same text in another mode can match other entries.
    assert_eq!(all_words("a b").change_from(&literal("a b")), QueryChange::Different);
}

#[test]
fn an_all_words_query_that_contains_the_previous_one_matches_a_subset_of_it() {
    // Every previous word lies inside one of the new words, so each narrower verdict holds on
    // these entries.
    let entries = ["alpha beta", "alphabet", "a b c", "bet al", "beta", "xa bx", ""].map(|t| search_text(&entry(vec![text(t)])));
    let queries = ["a", "a b", "a bc", "xa bx", "a b ", " a", "ab", "b a"];
    for previous in queries {
        for next in queries {
            let (previous, next) = (all_words(previous), all_words(next));
            let change = next.change_from(&previous);
            for search in &entries {
                let (was, is) = (previous.matches(search), next.matches(search));
                match change {
                    QueryChange::Same => assert_eq!(was, is),
                    QueryChange::Narrower => assert!(!is || was, "{next:?} from {previous:?} on {search:?}"),
                    QueryChange::Wider => assert!(!was || is, "{next:?} from {previous:?} on {search:?}"),
                    QueryChange::Different => {}
                }
            }
        }
    }
}
