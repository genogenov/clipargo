use std::{cell::Cell, rc::Rc};

use gtk4::{
    gdk,
    glib::{self, object::CastNone},
    prelude::{BoxExt, EditableExt, WidgetExt},
};

const PAGE_ROWS: i32 = 5;

pub struct SearchField {
    pub root: gtk4::Box,
    entry: gtk4::SearchEntry,
    composing: Rc<Cell<bool>>,
}

impl SearchField {
    pub fn new() -> Self {
        let entry = gtk4::SearchEntry::builder()
            .placeholder_text("Search")
            // `instant`: the collapse measured at realize must not animate on the first show.
            .css_classes(["clipleaf-search-field", "collapsed", "instant"])
            .build();
        // Collapsed while inactive by a negative margin in CSS (animated there), never hidden: a
        // hidden entry loses the focus, and the first key would have to be forwarded to it, past
        // the input method. The box clips the part that is slid out.
        let root = gtk4::Box::builder()
            .hexpand(true)
            .overflow(gtk4::Overflow::Hidden)
            .css_classes(["clipleaf-search"])
            .build();
        root.append(&entry);
        // GTK CSS has no `height`, only a `min-height` floor, so the collapsed margin has to be the
        // entry's real height, which the theme decides: measured once it is styled.
        entry.connect_realize(|entry| {
            let (_, height, _, _) = entry.measure(gtk4::Orientation::Vertical, -1);
            let css = gtk4::CssProvider::new();
            css.load_from_string(&format!(".clipleaf-search-field.collapsed {{ margin-top: -{height}px; }}"));
            gtk4::style_context_add_provider_for_display(&entry.display(), &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        });
        let composing = Rc::new(Cell::new(false));
        connect_active_changed(&entry, composing.clone(), |entry, active| {
            if active {
                entry.remove_css_class("instant");
                entry.remove_css_class("collapsed");
            } else {
                entry.add_css_class("collapsed");
            }
        });

        Self { root, entry, composing }
    }

    pub fn connect_query_changed(&self, f: impl Fn(&str) + 'static) {
        self.entry.connect_changed(move |entry| f(&entry.text()));
    }

    pub fn connect_activate(&self, f: impl Fn() + 'static) {
        self.entry.connect_activate(move |_| f());
    }

    pub fn connect_escape(&self, f: impl Fn() + 'static) {
        self.entry.connect_stop_search(move |entry| {
            if entry.text().is_empty() {
                f();
            } else {
                entry.set_text("");
            }
        });
    }

    pub fn connect_navigate(&self, f: impl Fn(i32) + 'static) {
        let nav = gtk4::EventControllerKey::new();
        nav.connect_key_pressed(move |_, key, _, state| {
            let delta = match key {
                // Ctrl turns the page instead
                _ if state.contains(gdk::ModifierType::CONTROL_MASK) => return glib::Propagation::Proceed,
                gdk::Key::Up | gdk::Key::KP_Up => -1,
                gdk::Key::Down | gdk::Key::KP_Down => 1,
                gdk::Key::Page_Up | gdk::Key::KP_Page_Up => -PAGE_ROWS,
                gdk::Key::Page_Down | gdk::Key::KP_Page_Down => PAGE_ROWS,
                // Nothing else can take the focus, so Tab would only move it off the entry.
                gdk::Key::Tab | gdk::Key::ISO_Left_Tab => return glib::Propagation::Stop,
                _ => return glib::Propagation::Proceed,
            };
            f(delta);
            glib::Propagation::Stop
        });
        self.entry.add_controller(nav);
    }

    /// Ctrl+PageUp / Ctrl+PageDown.
    pub fn connect_turn_page(&self, f: impl Fn(i32) + 'static) {
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, state| {
            if !state.contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            let delta = match key {
                gdk::Key::Page_Up | gdk::Key::KP_Page_Up => -1,
                gdk::Key::Page_Down | gdk::Key::KP_Page_Down => 1,
                _ => return glib::Propagation::Proceed,
            };
            f(delta);
            glib::Propagation::Stop
        });
        self.entry.add_controller(keys);
    }

    pub fn is_composing(&self) -> bool {
        self.composing.get()
    }

    pub fn cursor_at_end(&self) -> bool {
        self.entry.selection_bounds().is_none() && self.entry.position() == self.entry.text().chars().count() as i32
    }

    pub fn focus(&self) {
        self.entry.grab_focus();
    }

    /// For the hide: GTK applies style changes on the next frame, which for a hidden window is the
    /// next show, so an animated collapse would play then. `instant` turns the transition off
    /// until the field is active again.
    pub fn clear(&self) {
        self.entry.add_css_class("instant");
        // resets the input method - set_text("") doesn't when the text is already empty.
        // first: one that commits its uncommitted text on a reset gets cleared too.
        self.entry.set_position(0);
        self.entry.set_text("");
    }
}

/// `f` gets whether the field is active: it has text, or an input method is composing. Its
/// uncommitted text (pinyin before a character is picked) isn't in the entry's text yet, but it
/// must be visible.
fn connect_active_changed(entry: &gtk4::SearchEntry, composing: Rc<Cell<bool>>, f: impl Fn(&gtk4::SearchEntry, bool) + 'static) {
    let update = {
        let composing = composing.clone();
        move |entry: &gtk4::SearchEntry| f(entry, composing.get() || !entry.text().is_empty())
    };
    let update = Rc::new(update);
    let on_change = update.clone();
    entry.connect_changed(move |entry| on_change(entry));
    if let Some(text) = entry.delegate().and_downcast::<gtk4::Text>() {
        let entry = entry.clone();
        text.connect_preedit_changed(move |_, preedit| {
            composing.set(!preedit.is_empty());
            update(&entry);
        });
    }
}
