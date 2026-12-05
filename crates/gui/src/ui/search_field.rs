use std::{cell::Cell, rc::Rc};

use gtk4::{
    gdk,
    glib::{self, object::CastNone},
    prelude::{BoxExt, EditableExt, EventControllerExt, WidgetExt},
};

use crate::ui::classes;

const PAGE_ROWS: i32 = 5;

pub struct SearchField {
    pub root: gtk4::Box,
    entry: gtk4::SearchEntry,
    composing: Rc<Cell<bool>>,
    clicked: Rc<Cell<bool>>,
}

impl SearchField {
    pub fn new() -> Self {
        let entry = gtk4::SearchEntry::builder()
            .placeholder_text("Type to search")
            .hexpand(true)
            .css_classes([classes::SEARCH_FIELD, classes::IDLE])
            .build();
        let root = gtk4::Box::builder().hexpand(true).css_classes([classes::SEARCH]).build();
        root.append(&entry);
        let composing = Rc::new(Cell::new(false));
        let clicked = Rc::new(Cell::new(false));
        // `_idle` hides the cursor until you type or click the field
        let update = {
            let (composing, clicked) = (composing.clone(), clicked.clone());
            Rc::new(move |entry: &gtk4::SearchEntry| {
                if composing.get() || clicked.get() || !entry.text().is_empty() {
                    entry.remove_css_class(classes::INSTANT);
                    entry.remove_css_class(classes::IDLE);
                } else {
                    entry.add_css_class(classes::IDLE);
                }
            })
        };
        let on_change = update.clone();
        entry.connect_changed(move |entry| on_change(entry));
        track_composing(&entry, composing.clone(), update.clone());
        // capture: the field's own text widget claims the click otherwise
        let click = gtk4::GestureClick::new();
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let (c, e) = (clicked.clone(), entry.clone());
        click.connect_pressed(move |_, _, _, _| {
            c.set(true);
            update(&e);
        });
        entry.add_controller(click);

        Self {
            root,
            entry,
            composing,
            clicked,
        }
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

    /// Left (-1) or Right (1) where the cursor can't move: an end of the text with nothing selected
    /// (GTK's keynav-failed). `f` says whether it used the key; otherwise GTK's default runs.
    pub fn connect_arrow_past_end(&self, f: impl Fn(i32) -> bool + 'static) {
        let Some(text) = self.entry.delegate().and_downcast::<gtk4::Text>() else {
            return;
        };
        let composing = self.composing.clone();
        text.connect_keynav_failed(move |_, direction| {
            let step = match direction {
                gtk4::DirectionType::Left => -1,
                gtk4::DirectionType::Right => 1,
                _ => return glib::Propagation::Proceed,
            };
            if !composing.get() && f(step) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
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

    pub fn clear(&self) {
        self.clicked.set(false);
        // for the hide: GTK applies style changes on the next frame, which for a hidden window is
        // the next show - `_instant` keeps the fade from playing then
        self.entry.add_css_class(classes::INSTANT);
        self.entry.add_css_class(classes::IDLE);
        // resets the input method - set_text("") doesn't when the text is already empty.
        // first: one that commits its uncommitted text on a reset gets cleared too.
        self.entry.set_position(0);
        self.entry.set_text("");
    }
}

// whether an input method is composing - its uncommitted text (pinyin before a character is
// picked) isn't in the entry's text yet
fn track_composing(entry: &gtk4::SearchEntry, composing: Rc<Cell<bool>>, update: Rc<dyn Fn(&gtk4::SearchEntry)>) {
    if let Some(text) = entry.delegate().and_downcast::<gtk4::Text>() {
        let entry = entry.clone();
        text.connect_preedit_changed(move |_, preedit| {
            composing.set(!preedit.is_empty());
            update(&entry);
        });
    }
}
