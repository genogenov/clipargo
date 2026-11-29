use std::{cell::Cell, rc::Rc};

use clipleaf_default_gui::GuiCommand;
use clipleaf_ipc::protocol::v1::models::Paste;
use gtk4::{
    gdk::{
        self,
        prelude::{DeviceExt, DisplayExt, SeatExt, SurfaceExt},
    },
    gio::{self, prelude::ApplicationExtManual},
    glib::{self, object::ObjectExt},
    prelude::{BoxExt, ButtonExt, EventControllerExt, GestureSingleExt, GtkWindowExt, NativeExt, WidgetExt},
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::{
    daemon_client::ClientCommand,
    history_item::HistoryItem,
    pubsub::Pub,
    ui::{clear_dialog::ClearDialog, icons, item_list::ItemList, search_field::SearchField},
};

// TODO: replace with the auto paste setting and its checkbox
const AUTO_PASTE: bool = true;

enum HistoryKey {
    Pin,
    Delete,
    Clear,
}

pub struct MainWindow {
    win: gtk4::ApplicationWindow,
    _hold: gio::ApplicationHoldGuard,
    warming: Cell<bool>,
    pending_cmd: Cell<Option<GuiCommand>>,
    client_sender: Pub<ClientCommand>,
    status: gtk4::Box,
    status_tooltip: gtk4::Label,
    card: gtk4::Box,
    item_list: ItemList,
    search_field: SearchField,
    clear_dialog: ClearDialog,
    offline_label: gtk4::Label,
    restore_pending: Cell<bool>,
    // the key code of a held history key - it acts once
    history_key_held: Cell<Option<u32>>,
}

impl MainWindow {
    pub fn new(app: &gtk4::Application, client_sender: Pub<ClientCommand>) -> Rc<Self> {
        let win = gtk4::ApplicationWindow::new(app);
        win.init_layer_shell(); // before anything realizes it
        win.set_layer(Layer::Overlay);
        win.set_keyboard_mode(KeyboardMode::Exclusive);
        win.set_namespace(Some("clipleaf-default-gui"));

        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            win.set_anchor(edge, true); // full-screen backdrop
        }
        win.set_exclusive_zone(-1);
        win.add_css_class("clipleaf-backdrop");

        let (status, status_tooltip) = build_status_elements();
        let search_field = SearchField::new();
        // never takes the focus from the search field
        let clear_button = gtk4::Button::builder()
            .child(&icons::image(icons::TRASH))
            .tooltip_text("Clear the history")
            .can_focus(false)
            .css_classes(["clipleaf-clear-button", "flat", "image-button"])
            .build();
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.add_css_class("clipleaf-header");
        header.append(&search_field.root);
        header.append(&status);
        header.append(&clear_button);

        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        card.add_css_class("clipleaf-main-card");
        let clear_dialog = ClearDialog::new();
        let popup = gtk4::Overlay::builder()
            .child(&card)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .build();
        popup.add_overlay(&clear_dialog.root);
        win.set_child(Some(&popup));

        card.append(&header);

        let item_list = ItemList::new();
        let offline_label = gtk4::Label::builder()
            .label("Connecting to daemon...")
            .css_classes(["clipleaf-offline"])
            .vexpand(true)
            .build();
        card.append(&item_list.root);
        card.append(&offline_label);
        item_list.root.set_visible(false);

        let main = Rc::new(Self {
            win: win.clone(),
            _hold: app.hold(),
            warming: Cell::new(false),
            pending_cmd: Cell::new(None),
            client_sender,
            status,
            status_tooltip,
            card,
            item_list,
            search_field,
            clear_dialog,
            offline_label,
            restore_pending: Cell::new(false),
            history_key_held: Cell::new(None),
        });

        let p = main.clone();
        main.item_list.connect_activate(move |id| p.restore(id));

        let p = main.clone();
        main.search_field.connect_query_changed(move |query| p.item_list.set_query(query));
        let p = main.clone();
        main.search_field.connect_activate(move || {
            if let Some(id) = p.item_list.selected_id() {
                p.restore(id);
            }
        });
        let p = main.clone();
        main.search_field.connect_escape(move || p.hide());
        let p = main.clone();
        main.search_field.connect_navigate(move |rows| p.item_list.move_selection(rows));
        let p = main.clone();
        main.search_field.connect_turn_page(move |delta| p.item_list.turn_page(delta));
        let p = main.clone();
        main.item_list.connect_page_selected(move |page| p.item_list.set_page(page));
        let p = main.clone();
        main.item_list.connect_pin(move |id, pinned| p.pin(id, pinned));
        let p = main.clone();
        main.item_list.connect_delete(move |id| p.delete(id));
        let p = main.clone();
        clear_button.connect_clicked(move |_| p.open_clear_dialog());
        let p = main.clone();
        main.clear_dialog.connect_cancel(move || p.close_clear_dialog());
        let p = main.clone();
        main.clear_dialog.connect_clear(move || p.clear_history());

        let keys = gtk4::EventControllerKey::new();
        let p = main.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key != gdk::Key::Escape {
                glib::Propagation::Proceed
            } else if p.clear_dialog.is_open() {
                p.close_clear_dialog();
                glib::Propagation::Stop
            } else {
                p.hide();
                glib::Propagation::Stop
            }
        });
        win.add_controller(keys);

        // before the search field: plain Delete would edit its text
        let history_keys = gtk4::EventControllerKey::new();
        history_keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let p = main.clone();
        history_keys.connect_key_pressed(move |c, _, keycode, _| {
            let Some(key) = p.history_key(c) else {
                return glib::Propagation::Proceed;
            };
            if p.history_key_held.replace(Some(keycode)) != Some(keycode) {
                p.apply_history_key(key);
            }
            glib::Propagation::Stop
        });
        let p = main.clone();
        history_keys.connect_key_released(move |_, _, keycode, _| {
            // not on a modifier's release - Delete is still held
            if p.history_key_held.get() == Some(keycode) {
                p.history_key_held.set(None);
            }
        });
        win.add_controller(history_keys);

        // click outside the card = a click on our own transparent backdrop → hide
        let click = gtk4::GestureClick::new();
        let p = main.clone();
        click.set_button(0);
        click.connect_pressed(move |_, _n_press, x, y| {
            let inside = p
                .win
                .pick(x, y, gtk4::PickFlags::DEFAULT)
                .is_some_and(|w| w == popup || w.is_ancestor(&popup));
            if !inside {
                p.hide();
            }
        });
        win.add_controller(click);

        main
    }

    fn history_key(&self, c: &gtk4::EventControllerKey) -> Option<HistoryKey> {
        // the keys belong to the input method until its text is committed
        if self.search_field.is_composing() {
            return None;
        }
        let ev = c.current_event().and_then(|e| e.downcast::<gdk::KeyEvent>().ok())?;
        // partial - the same key in another layout (Ctrl+P on a cyrillic one), like GTK's own shortcuts
        let is = |key: gdk::Key, mods: gdk::ModifierType| ev.matches(key, mods) != gdk::KeyMatch::None;
        let delete = |mods: gdk::ModifierType| is(gdk::Key::Delete, mods) || is(gdk::Key::KP_Delete, mods);
        if delete(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK) {
            Some(HistoryKey::Clear)
        } else if self.clear_dialog.is_open() {
            None
        } else if is(gdk::Key::p, gdk::ModifierType::CONTROL_MASK) {
            Some(HistoryKey::Pin)
        } else if delete(gdk::ModifierType::SHIFT_MASK) || (delete(gdk::ModifierType::empty()) && self.search_field.cursor_at_end()) {
            Some(HistoryKey::Delete)
        } else {
            None
        }
    }

    fn apply_history_key(&self, key: HistoryKey) {
        match key {
            HistoryKey::Pin => {
                if let Some((id, pinned)) = self.item_list.selected_entry() {
                    self.pin(id, !pinned);
                }
            }
            HistoryKey::Delete => {
                if let Some(id) = self.item_list.selected_id() {
                    self.delete(id);
                }
            }
            // the chord again confirms
            HistoryKey::Clear if self.clear_dialog.is_open() => self.clear_history(),
            HistoryKey::Clear => self.open_clear_dialog(),
        }
    }

    fn pin(&self, id: u64, pinned: bool) {
        let _ = self.client_sender.try_publish(ClientCommand::Pin { id, pinned });
    }

    fn delete(&self, id: u64) {
        let _ = self.client_sender.try_publish(ClientCommand::Delete { id });
    }

    fn open_clear_dialog(&self) {
        self.clear_dialog.open();
        self.card.set_sensitive(false);
    }

    fn close_clear_dialog(&self) {
        self.clear_dialog.close();
        self.card.set_sensitive(true);
        self.search_field.focus();
    }

    fn clear_history(&self) {
        let _ = self.client_sender.try_publish(ClientCommand::Clear);
        self.close_clear_dialog();
    }

    pub fn set_status(&self, text: &str, is_connected: bool) {
        self.status_tooltip.set_label(text);
        self.status
            .set_css_classes(&["clipleaf-connection-status", if is_connected { "connected" } else { "disconnected" }]);
        self.item_list.root.set_visible(is_connected);
        self.offline_label.set_visible(!is_connected);
        if !is_connected {
            self.restore_pending.set(false);
            self.offline_label.set_label(text);
        }
    }

    pub fn reset_history(&self) {
        self.item_list.reset();
    }

    pub fn append_page(&self, items: Vec<HistoryItem>, remaining: u64) {
        self.item_list.append_page(items, remaining);
    }

    pub fn upsert(&self, item: HistoryItem) {
        self.item_list.upsert(item);
    }

    pub fn remove(&self, id: u64) {
        self.item_list.remove(id);
    }

    pub fn on_restored(&self, restore_successful: bool) {
        self.restore_pending.set(false);
        if !restore_successful {
            return;
        }
        // Read while the pop-up still has the keyboard focus.
        let paste = AUTO_PASTE.then(|| self.paste_request());
        self.unmap();
        if let Some(paste) = paste {
            // The compositor has unmapped the pop-up and moved the focus back once the sync returns.
            self.win.display().sync();
            let _ = self.client_sender.try_publish(ClientCommand::Paste(paste));
        }
        // After the paste request: widening the list back re-creates rows, which can take a while.
        self.search_field.clear();
        self.item_list.set_page(0);
    }

    // The keys are typed with the user's layout and locks, so the app stays in them.
    fn paste_request(&self) -> Paste {
        let keyboard = self.win.display().default_seat().and_then(|s| s.keyboard());
        // "active-layout-index" exists from GTK 4.18 on, older GTK sends no layout.
        let layout = keyboard
            .as_ref()
            .filter(|k| k.find_property("active-layout-index").is_some())
            .and_then(|k| u32::try_from(k.property::<i32>("active-layout-index")).ok());
        Paste {
            layout,
            caps_lock: keyboard.as_ref().is_some_and(|k| k.is_caps_locked()),
            num_lock: keyboard.as_ref().is_some_and(|k| k.is_num_locked()),
            shortcut: None,
        }
    }

    fn restore(&self, id: u64) {
        if self.restore_pending.get() {
            return;
        }
        let cmd = ClientCommand::Restore { id };
        if self.client_sender.try_publish(cmd).is_ok() {
            self.restore_pending.set(true);
        }
    }

    pub fn warmup(self: &Rc<Self>) {
        self.warming.set(true);
        self.win.set_keyboard_mode(KeyboardMode::None);
        self.win.set_opacity(0.0);
        self.win.present();
        let Some(surface) = self.win.surface() else {
            return self.finish_warmup();
        };
        let id = Rc::new(Cell::new(None::<glib::SignalHandlerId>));
        let (window_clone, id_clone) = (self.clone(), id.clone());
        id.set(Some(surface.frame_clock().connect_after_paint(move |clock| {
            if let Some(id) = id_clone.take() {
                clock.disconnect(id);
            }
            window_clone.finish_warmup();
        })));
    }
    fn finish_warmup(&self) {
        self.warming.set(false);
        self.win.set_visible(false);
        self.win.set_opacity(1.0);
        self.win.set_keyboard_mode(KeyboardMode::Exclusive);
        if let Some(cmd) = self.pending_cmd.take() {
            self.apply(cmd);
        }
    }
    pub fn show(&self) {
        self.win.present();
        self.search_field.focus();
        let _ = self.client_sender.try_publish(ClientCommand::SetVisible);
    }
    pub fn hide(&self) {
        self.unmap();
        self.search_field.clear();
        self.item_list.set_page(0);
    }
    fn unmap(&self) {
        self.win.set_visible(false);
        self.clear_dialog.close();
        self.card.set_sensitive(true);
        // its release goes to whatever has the focus now
        self.history_key_held.set(None);
        let _ = self.client_sender.try_publish(ClientCommand::SetHidden);
    }

    pub fn toggle(&self) {
        if self.win.is_visible() { self.hide() } else { self.show() }
    }
    pub fn apply(&self, cmd: GuiCommand) {
        if self.warming.get() {
            self.pending_cmd.set(Some(cmd));
            return;
        }
        match cmd {
            GuiCommand::Show => self.show(),
            GuiCommand::Hide => self.hide(),
            GuiCommand::Toggle => self.toggle(),
        }
    }
}

fn build_status_elements() -> (gtk4::Box, gtk4::Label) {
    let status = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .css_classes(["clipleaf-connection-status", "connecting"])
        .hexpand(true)
        .halign(gtk4::Align::End)
        .valign(gtk4::Align::Center)
        .has_tooltip(true)
        .build();
    let tip = gtk4::Label::builder()
        .label("Connecting to daemon...")
        .css_classes(["clipleaf-connection-status-tooltip"])
        .build();
    let t = tip.clone();
    status.connect_query_tooltip(move |_, _x, _y, _keyboard, tooltip| {
        tooltip.set_custom(Some(&t)); // our widget instead of GTK's default label
        true // true = show the tooltip
    });

    (status, tip)
}
