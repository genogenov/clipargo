use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use clipargo_ipc::{
    file_list,
    preview::decode_utf8,
    protocol::v1::models::{EntrySummary, Kind, ThumbState, TypeSummary},
};
use gtk4::{
    gdk::{Paintable, Texture},
    glib::{self, variant::ToVariant},
    pango,
    prelude::{ActionableExt, BoxExt, Cast, WidgetExt},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    config::RowLimits,
    ui::{classes, icons, tooltip},
};

const THUMB_PLACEHOLDER: i32 = 64;

struct KindSwitch {
    button: gtk4::Button,
    default_dot: gtk4::Label,
    kind_dots: gtk4::Label,
}

pub struct RowWidgets {
    pub root: gtk4::Box,
    pub thumb: gtk4::Picture,
    pub text: gtk4::Label,
    pub meta_text: gtk4::Label,
    // only with the type switcher: without it the info names the kind, as before it
    kind_label: Option<gtk4::Label>,
    // only on rows that showed an entry with more than one kind
    kind_switch: OnceCell<KindSwitch>,
    footer: gtk4::Box,
    id: Cell<Option<u64>>,
    time: gtk4::Label,
    time_ms: Rc<Cell<Option<u64>>>,
    pin: gtk4::Button,
    delete: gtk4::Button,
    kind: Cell<Option<&'static str>>,
    limits: RowLimits,
    // the kind dots and the restore kinds; off: every row shows its default type
    type_switcher: bool,
}

impl RowWidgets {
    pub fn new(limits: RowLimits, type_switcher: bool) -> Self {
        let thumb = gtk4::Picture::builder()
            .can_shrink(true)
            .css_classes([classes::ITEM_THUMBNAIL])
            .content_fit(gtk4::ContentFit::ScaleDown)
            .halign(gtk4::Align::Center)
            .build();

        let attrs = pango::AttrList::new();
        attrs.insert(pango::AttrInt::new_insert_hyphens(false));

        let text = gtk4::Label::builder()
            .css_classes([classes::ITEM_TEXT])
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .lines(limits.text_lines.get() as i32)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .xalign(0.0)
            .hexpand(true)
            .attributes(&attrs)
            .build();
        let kind_label = type_switcher.then(|| gtk4::Label::builder().css_classes([classes::ITEM_KIND_LABEL]).xalign(0.0).build());
        let meta_text = gtk4::Label::builder()
            .css_classes([classes::ITEM_INFO])
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .attributes(&attrs)
            .build();
        let time = gtk4::Label::builder().css_classes([classes::ITEM_TIME]).xalign(0.0).hexpand(true).build();
        let time_ms = Rc::new(Cell::new(None));
        let t = time_ms.clone();
        tooltip::set_lazy(&time, move || t.get().and_then(exact_time));
        let pin = row_action_button(icons::PIN, "row.pin", classes::PIN_BUTTON);
        let delete = row_action_button(icons::TRASH, "row.delete", classes::DELETE_BUTTON);
        let footer = gtk4::Box::builder().css_classes([classes::ITEM_FOOTER]).build();
        if let Some(kind_label) = &kind_label {
            footer.append(kind_label);
        }
        footer.append(&meta_text);
        footer.append(&time);
        footer.append(&pin);
        footer.append(&delete);

        let root = gtk4::Box::builder()
            .css_classes([classes::ITEM])
            .hexpand(true)
            .orientation(gtk4::Orientation::Vertical)
            .build();
        root.append(&thumb);
        root.append(&text);
        root.append(&footer);
        if type_switcher {
            // the slide starts outside the row
            root.set_overflow(gtk4::Overflow::Hidden);
        }

        Self {
            root,
            thumb,
            text,
            meta_text,
            kind_label,
            kind_switch: OnceCell::new(),
            footer,
            id: Cell::new(None),
            time,
            time_ms,
            pin,
            delete,
            kind: Cell::new(None),
            limits,
            type_switcher,
        }
    }

    /// `kind_index` 0 shows the default type; see `restore_kinds_count` for the others.
    pub fn fill(&self, entry: &EntrySummary, kind_index: usize) {
        if entry.pinned {
            self.root.add_css_class(classes::PINNED);
        } else {
            self.root.remove_css_class(classes::PINNED);
        }
        // rows are reused - the buttons act on the entry shown now
        self.pin.set_action_target_value(Some(&(entry.id, !entry.pinned).to_variant()));
        self.delete.set_action_target_value(Some(&entry.id.to_variant()));
        self.time_ms.set(Some(entry.time_ms));
        self.refresh_time(now_ms());
        let kind_count = if self.type_switcher { restore_kinds_count(entry) } else { 1 };
        // out of range reads as the default, as restore_kind does
        let kind_index = if kind_index < kind_count { kind_index } else { 0 };
        let Some(shown) = shown_kind(entry, kind_index) else {
            self.clear();
            return;
        };
        self.id.set(Some(entry.id));
        if let Some(kind_label) = &self.kind_label {
            kind_label.set_label(kind_name(shown.kind));
        }
        self.set_kind_switch((kind_count > 1).then_some((entry.id, kind_index, kind_count)));
        match shown.kind {
            Kind::Text | Kind::Html | Kind::Markdown | Kind::Password => {
                self.set_kind(Some(classes::ITEM_KIND_TEXT));
                self.text.set_label(&self.display_text(&shown.preview));
                self.text.set_visible(true);
                self.meta_text.set_label(&self.meta_text_type(shown));
                self.thumb.set_paintable(None::<&Paintable>);
                self.thumb.set_visible(false);
            }
            Kind::Image => {
                self.set_kind(Some(classes::ITEM_KIND_IMAGE));
                self.text.set_label("");
                self.text.set_visible(false);
                self.thumb.set_visible(true);
                self.meta_text.set_label(&self.meta_image_type(shown));
                let Some(ref t) = shown.thumb else {
                    self.thumb_placeholder(classes::UNAVAILABLE);
                    return;
                };

                if t.state == ThumbState::Pending {
                    self.thumb_placeholder(classes::PENDING);
                } else if t.state == ThumbState::Unavailable {
                    self.thumb_placeholder(classes::UNAVAILABLE);
                } else {
                    match Texture::from_bytes(&glib::Bytes::from(&t.data.as_deref().unwrap_or(&[]))) {
                        Ok(texture) => {
                            let h = t.height.map_or(-1, |h| h.min(self.limits.thumb_height.get()) as i32);
                            self.thumb.set_size_request(-1, h);
                            self.set_thumb_state(None);
                            self.thumb.set_paintable(Some(&texture));
                        }
                        Err(_) => self.thumb_placeholder(classes::UNAVAILABLE),
                    }
                }
            }
            Kind::File => {
                self.set_kind(Some(classes::ITEM_KIND_FILE));
                self.text.set_label(&self.display_text_files(&shown.preview));
                self.text.set_visible(true);
                self.meta_text.set_label(&self.meta_file_type(shown));
                self.thumb.set_paintable(None::<&Paintable>);
                self.thumb.set_visible(false);
            }
            Kind::Other => {
                self.set_kind(Some(classes::ITEM_KIND_OTHER));
                self.thumb.set_paintable(None::<&Paintable>);
                self.thumb.set_visible(false);
                let (unit, size) = get_unit_size(shown.size);
                self.text.set_label(&shown.mime);
                self.text.set_visible(true);
                self.meta_text.set_label(&format!("{} {}", size, unit));
            }
        }
    }

    pub fn clear(&self) {
        // log_debug!("Clearing");
        self.root.remove_css_class(classes::PINNED);
        self.set_kind(None);
        self.pin.set_action_target_value(None);
        self.delete.set_action_target_value(None);
        self.thumb.set_paintable(None::<&Paintable>);
        self.thumb.set_visible(false);
        self.text.set_label("");
        self.id.set(None);
        if let Some(kind_label) = &self.kind_label {
            kind_label.set_label("");
        }
        self.set_kind_switch(None);
        self.meta_text.set_label("");
        self.time_ms.set(None);
        self.time.set_label("");
    }

    pub fn refresh_time(&self, now_ms: u64) {
        let Some(time_ms) = self.time_ms.get() else {
            return;
        };
        // after the info, as one more part of it
        let label = format!(" · {}", ago(now_ms, time_ms));
        if self.time.label() != label {
            self.time.set_label(&label);
        }
    }

    pub fn is_showing_id(&self, id: u64) -> bool {
        self.id.get() == Some(id)
    }

    /// Plays the switch animation: the kind always, the preview only when it shows another type.
    pub fn slide(&self, forward: bool, preview_changed: bool) {
        let (add, remove) = if forward {
            (classes::SLIDE_NEXT, classes::SLIDE_PREV)
        } else {
            (classes::SLIDE_PREV, classes::SLIDE_NEXT)
        };
        let preview: [&gtk4::Widget; 2] = [self.text.upcast_ref(), self.thumb.upcast_ref()];
        let kind = self.kind_label.iter().map(|l| l.upcast_ref::<gtk4::Widget>());
        let widgets = kind.chain(preview.into_iter().filter(|_| preview_changed));
        for w in widgets {
            w.remove_css_class(remove);
            w.add_css_class(add);
            // GTK keeps a running animation of the same name: the alternate name starts it again
            if w.has_css_class(classes::SLIDE_ALT) {
                w.remove_css_class(classes::SLIDE_ALT);
            } else {
                w.add_css_class(classes::SLIDE_ALT);
            }
        }
    }

    /// `Some((id, kind_index, kind_count))`: the kind dots before the kind label (the default first,
    /// then one per restore kind), a button to the next restore kind.
    fn set_kind_switch(&self, switch: Option<(u64, usize, usize)>) {
        let Some((id, kind_index, kind_count)) = switch else {
            if let Some(s) = self.kind_switch.get() {
                s.button.set_visible(false);
            }
            return;
        };
        let s = self.kind_switch.get_or_init(|| {
            let default_dot = gtk4::Label::builder().css_classes([classes::KIND_DEFAULT_DOT]).build();
            let kind_dots = gtk4::Label::new(None);
            let dots = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
            dots.append(&default_dot);
            dots.append(&kind_dots);
            let button = gtk4::Button::builder()
                .child(&dots)
                .action_name("row.next-kind")
                .can_focus(false)
                .focus_on_click(false)
                .css_classes([classes::FLAT, classes::KIND_BUTTON])
                .build();
            self.footer.prepend(&button);
            KindSwitch {
                button,
                default_dot,
                kind_dots,
            }
        });
        let dot = |i| if i == kind_index { '●' } else { '○' };
        s.default_dot.set_label(if kind_index == 0 { "●" } else { "○" });
        s.kind_dots.set_label(&(1..kind_count).map(dot).collect::<String>());
        s.button.set_action_target_value(Some(&id.to_variant()));
        s.button.set_visible(true);
    }

    // rows are reused - swaps the kind class only when it changes
    fn set_kind(&self, kind: Option<&'static str>) {
        let old = self.kind.replace(kind);
        if old == kind {
            return;
        }
        if let Some(old) = old {
            self.root.remove_css_class(old);
        }
        if let Some(kind) = kind {
            self.root.add_css_class(kind);
        }
    }

    fn thumb_placeholder(&self, state: &str) {
        self.thumb.set_size_request(THUMB_PLACEHOLDER, THUMB_PLACEHOLDER);
        self.set_thumb_state(Some(state));
        self.thumb.set_paintable(None::<&Paintable>);
    }

    // only the state classes: replacing them all would drop a running slide's
    fn set_thumb_state(&self, state: Option<&str>) {
        for s in [classes::PENDING, classes::UNAVAILABLE] {
            if Some(s) != state {
                self.thumb.remove_css_class(s);
            }
        }
        if let Some(state) = state {
            self.thumb.add_css_class(state);
        }
    }

    fn meta_text_type(&self, type_summary: &TypeSummary) -> String {
        let byte_size = type_summary.size;
        let (unit, size) = get_unit_size(byte_size);

        // with the switcher the kind label says "Text"
        if self.type_switcher {
            format!("{} {}", size, unit)
        } else {
            format!("Text · {} {}", size, unit)
        }
    }

    fn meta_file_type(&self, type_summary: &TypeSummary) -> String {
        match type_summary.file_count {
            Some(1) => "1 file".into(),
            Some(n) => format!("{n} files"),
            None => "Files".into(),
        }
    }

    fn meta_image_type(&self, type_summary: &TypeSummary) -> String {
        let byte_size = type_summary.size;
        let format = match self.type_switcher {
            true => type_summary.mime.strip_prefix("image/").unwrap_or(&type_summary.mime),
            false => &type_summary.mime,
        };

        let (unit, size) = get_unit_size(byte_size);
        match &type_summary.thumb {
            Some(t) => {
                if let Some(t_width) = t.src_width
                    && let Some(t_height) = t.src_height
                {
                    format!("{} · {}x{} · {} {}", format, t_width, t_height, size, unit)
                } else {
                    format!("{} · {} {}", format, size, unit)
                }
            }
            None => format!("{} {}", size, unit),
        }
    }

    fn display_text(&self, bytes: &[u8]) -> String {
        let text = decode_utf8(bytes);
        let trimmed = text.trim_start_matches(['\n', '\r']);
        limit_max_chars_and_lines(trimmed, self.limits)
    }

    fn display_text_files(&self, bytes: &[u8]) -> String {
        let mut names = Vec::new();
        // +1 so the cut below sees there is more and adds the ellipsis.
        for (i, name) in file_list::paths(bytes).take(self.limits.text_lines.get() as usize + 1).enumerate() {
            if i > 0 {
                names.push(b'\n');
            }
            names.extend_from_slice(&name);
        }
        limit_max_chars_and_lines(&decode_utf8(&names), self.limits)
    }
}

/// The kinds an entry restores alone: the first type of each stored kind in the daemon's order,
/// the default type's kind last - the default (index 0) already shows that type.
pub fn restore_kinds(entry: &EntrySummary) -> impl Iterator<Item = &TypeSummary> {
    let types = &entry.types;
    let stored = types
        .iter()
        .enumerate()
        .filter(move |&(i, t)| types[..i].iter().all(|p| p.kind != t.kind))
        .map(|(_, t)| t);
    stored.clone().skip(1).chain(stored.take(1))
}

/// The type `kind_index` shows; the default type for index 0 or an index the entry doesn't have.
pub fn shown_kind(entry: &EntrySummary, kind_index: usize) -> Option<&TypeSummary> {
    let choice = match kind_index {
        0 => None,
        _ => restore_kinds(entry).nth(kind_index - 1),
    };
    choice.or_else(|| entry.types.first())
}

/// Index 0 is the default: it shows the default type and restores every type. An entry with more
/// than one restore kind has them after it, each restoring only its kind.
pub fn restore_kinds_count(entry: &EntrySummary) -> usize {
    match restore_kinds(entry).count() {
        0 | 1 => 1,
        n => n + 1,
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "Text",
        Kind::Html => "HTML",
        Kind::Markdown => "Markdown",
        Kind::Image => "Image",
        Kind::File => "Files",
        Kind::Password => "Password",
        Kind::Other => "Data",
    }
}

fn limit_max_chars_and_lines(s: &str, limits: RowLimits) -> String {
    let s = s.trim_end_matches(['\n', '\r', '\u{2029}']);
    let mut result = String::new();
    let mut lines = 1;
    let mut graphemes = s.graphemes(true);
    for g in graphemes.by_ref().take(limits.text_chars.get() as usize) {
        if matches!(g, "\r\n" | "\r" | "\n" | "\u{2029}") {
            if lines == limits.text_lines.get() as usize {
                result.push('…');
                return result;
            }
            lines += 1;
        }
        result.push_str(if g == "\0" { "\u{FFFD}" } else { g });
    }
    if graphemes.next().is_some() {
        result.push('…');
    }
    result
}

const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

// a copy in the future (the clock went back) is "just now"
fn ago(now_ms: u64, time_ms: u64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    const YEAR: u64 = 365 * DAY;
    let secs = now_ms.saturating_sub(time_ms) / 1000;
    let (n, unit) = match secs {
        0..MINUTE => return "just now".into(),
        MINUTE..HOUR => (secs / MINUTE, "minute"),
        HOUR..DAY => (secs / HOUR, "hour"),
        DAY..YEAR => (secs / DAY, "day"),
        _ => (secs / YEAR, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

// in the user's locale: month name, date order and 12/24 h clock
fn exact_time(time_ms: u64) -> Option<String> {
    let time = glib::DateTime::from_unix_local((time_ms / 1000) as i64).ok()?;
    time.format("%-d %B %Y, %X").ok().map(String::from)
}

fn get_unit_size(size: u64) -> (&'static str, String) {
    let mut unit = 0;

    let mut size_f = size as f64;

    while size_f >= 1024f64 && unit < UNITS.len() - 1 {
        size_f /= 1024f64;
        unit += 1;
    }

    let s_round = size_f.round();
    let size_str = {
        if s_round < 10f64 && unit > 0 {
            format!("{:.1}", size_f)
        } else {
            format!("{:.0}", s_round)
        }
    };

    (UNITS[unit], size_str)
}

// never takes the focus from the search field
fn row_action_button(icon: &[&str], action: &str, class: &str) -> gtk4::Button {
    gtk4::Button::builder()
        .child(&icons::image(icon))
        .action_name(action)
        .can_focus(false)
        .focus_on_click(false)
        .css_classes([classes::ITEM_BUTTON, classes::FLAT, class])
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX_TEXT_LINES: i32 = 7;
    const MAX_TEXT_CHARS: usize = 700;

    fn limit_max_chars_and_lines(s: &str) -> String {
        super::limit_max_chars_and_lines(s, RowLimits::default())
    }

    #[test]
    fn line_breaks_are_kept_as_they_are_and_trailing_ones_dropped() {
        // Each break starts a Pango paragraph, and `Label::lines` caps each one. "\r\n" is one
        // grapheme, one break.
        assert_eq!(limit_max_chars_and_lines("a\r\nb\rc\nd\u{2029}e"), "a\r\nb\rc\nd\u{2029}e");
        // A trailing break would show as an empty last line.
        assert_eq!(limit_max_chars_and_lines("one\ntwo\r\n\n"), "one\ntwo");
    }

    #[test]
    fn text_past_the_line_cap_is_cut_after_the_last_line_with_an_ellipsis() {
        let lines = |n: usize| (1..=n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let cap = MAX_TEXT_LINES as usize;
        assert_eq!(limit_max_chars_and_lines(&lines(30)), format!("{}…", lines(cap)));
        assert_eq!(limit_max_chars_and_lines(&lines(cap + 1)), format!("{}…", lines(cap)));
        // Exactly at the cap: everything, no ellipsis.
        assert_eq!(limit_max_chars_and_lines(&lines(cap)), lines(cap));
    }

    #[test]
    fn text_past_the_character_cap_is_cut_with_an_ellipsis_never_inside_a_grapheme() {
        // "e" + combining acute: two chars, one grapheme. A family emoji: five chars, one grapheme.
        for g in ["e\u{301}", "👨‍👩‍👧"] {
            let shown = limit_max_chars_and_lines(&g.repeat(MAX_TEXT_CHARS + 500));
            assert_eq!(shown, format!("{}…", g.repeat(MAX_TEXT_CHARS)));
            // Exactly at the cap: everything, no ellipsis.
            assert_eq!(limit_max_chars_and_lines(&g.repeat(MAX_TEXT_CHARS)), g.repeat(MAX_TEXT_CHARS));
        }
    }

    #[test]
    fn a_nul_anywhere_becomes_a_replacement_character() {
        // GTK labels are C strings: a NUL aborts debug builds (glib checks for interior NULs)
        // and cuts the label in release. `find -print0`, Windows-style text, UTF-16.
        assert_eq!(limit_max_chars_and_lines("a\0b\0c"), "a\u{fffd}b\u{fffd}c");
        assert_eq!(limit_max_chars_and_lines("\0start"), "\u{fffd}start");
        assert_eq!(limit_max_chars_and_lines("end\0"), "end\u{fffd}");
        assert!(!limit_max_chars_and_lines(&"x\0".repeat(MAX_TEXT_CHARS)).contains('\0'));
    }
}
