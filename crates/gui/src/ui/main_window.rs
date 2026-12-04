use std::{
    cell::{Cell, RefCell},
    io,
    os::fd::{AsFd, AsRawFd},
    rc::Rc,
    time::{Duration, Instant},
};

use clipleaf_core::{WlPointerSession, WlPointerSessionEvent, log_error, log_info};
use clipleaf_default_gui::GuiCommand;
use clipleaf_ipc::protocol::v1::models::Paste;
use gtk4::{
    gdk::{
        self,
        prelude::{DeviceExt, DisplayExt, MonitorExt, SeatExt, SurfaceExt},
    },
    gio::{
        self,
        prelude::{ApplicationExt, ApplicationExtManual, ListModelExtManual},
    },
    glib::{self, object::ObjectExt},
    prelude::{BoxExt, ButtonExt, EventControllerExt, GestureSingleExt, GtkWindowExt, NativeExt, ToggleButtonExt, WidgetExt},
};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use crate::{
    config::{Config, Position, Setting},
    daemon_client::ClientCommand,
    history_item::HistoryItem,
    pubsub::Pub,
    state::CONNECTING,
    ui::{classes, clear_dialog::ClearDialog, icons, item_list::ItemList, search_field::SearchField, tooltip},
};

const NAMESPACE: &str = "clipleaf-default-gui";
const BACKDROP_NAMESPACE: &str = "clipleaf-default-gui-backdrop";

#[derive(Clone, Copy)]
enum CardTarget {
    Center,
    // the card's top-left corner, in the output's logical coordinates
    At(f64, f64),
}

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
    // the connection dot and its tooltip - debug builds only
    status: Option<(gtk4::Box, gtk4::Label)>,
    card: gtk4::Box,
    item_list: ItemList,
    search_field: SearchField,
    clear_dialog: ClearDialog,
    offline_label: gtk4::Label,
    config: RefCell<Config>,
    restore_pending: Cell<bool>,
    // the key code of a held history key - it acts once
    history_key_held: Cell<Option<u32>>,
    stage: gtk4::Overlay,
    card_target: Rc<Cell<CardTarget>>,
    // finds the pointer and catches clicks on the other outputs - None: the popup works without both
    pointer_session: RefCell<Option<WlPointerSession>>,
    pointer_source: Cell<Option<glib::SourceId>>,
    // waiting for the pointer's position before presenting
    placing: Cell<bool>,
    // Set when the popup is placed, consumed when it gains keyboard focus.
    recheck_pending: Cell<bool>,
}

impl MainWindow {
    pub fn new(app: &gtk4::Application, client_sender: Pub<ClientCommand>, config: Config) -> Rc<Self> {
        let win = gtk4::ApplicationWindow::new(app);
        win.init_layer_shell(); // before anything realizes it
        win.set_layer(Layer::Overlay);
        win.set_keyboard_mode(KeyboardMode::Exclusive);
        win.set_namespace(Some(NAMESPACE));

        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            win.set_anchor(edge, true); // full-screen backdrop
        }
        win.set_exclusive_zone(-1);
        win.add_css_class(classes::WINDOW);

        // release builds show the connection only by the message that replaces the list
        let status = cfg!(debug_assertions).then(build_status_elements);
        let search_field = SearchField::new();
        // never takes the focus from the search field
        let clear_button = gtk4::Button::builder()
            .child(&icons::image(icons::CLEAR_ALL))
            .can_focus(false)
            .css_classes([classes::CLEAR_BUTTON, classes::FLAT, classes::IMAGE_BUTTON])
            .build();
        tooltip::set(&clear_button, "Clear the history");
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        header.add_css_class(classes::HEADER);
        header.append(&search_field.root);
        // in the header, which every state shows: the list area is hidden while not connected
        if let Some((dot, _)) = &status {
            header.append(dot);
        }

        let card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        card.add_css_class(classes::CARD);
        let clear_dialog = ClearDialog::new();
        let popup = gtk4::Overlay::builder().child(&card).build();
        popup.add_overlay(&clear_dialog.root);
        // placed at every allocation, so a card that grows stays on the output
        let stage = gtk4::Overlay::new();
        stage.add_overlay(&popup);
        let card_target = Rc::new(Cell::new(CardTarget::Center));
        let target = card_target.clone();
        stage.connect_get_child_position(move |stage, child| {
            let area = (stage.width(), stage.height());
            // the height for the width the card gets, never below GTK's minimum
            let (min_width, width, _, _) = child.measure(gtk4::Orientation::Horizontal, -1);
            let width = width.min(area.0).max(min_width);
            let (min_height, height, _, _) = child.measure(gtk4::Orientation::Vertical, width);
            let height = height.min(area.1).max(min_height);
            let (x, y) = card_origin(area, (width, height), target.get());
            Some(gdk::Rectangle::new(x, y, width, height))
        });
        win.set_child(Some(&stage));

        card.append(&header);
        if let Some(error) = &config.load_error {
            card.append(&config_warning(error));
        }

        let item_list = ItemList::new(config.search_mode, config.rows);
        let auto_paste_button = gtk4::ToggleButton::builder()
            .child(&icons::image(icons::PASTE))
            .active(config.auto_paste)
            .can_focus(false)
            .css_classes([classes::AUTO_PASTE_BUTTON, classes::FLAT, classes::IMAGE_BUTTON])
            .build();
        let auto_paste_tip = tooltip::set(&auto_paste_button, auto_paste_text(config.auto_paste));
        item_list.add_footer_action(&auto_paste_button);
        item_list.add_footer_action(&clear_button);
        let offline_label = gtk4::Label::builder()
            .label(CONNECTING)
            .css_classes([classes::MESSAGE])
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
            card,
            item_list,
            search_field,
            clear_dialog,
            offline_label,
            restore_pending: Cell::new(false),
            config: RefCell::new(config),
            history_key_held: Cell::new(None),
            stage,
            card_target,
            pointer_session: RefCell::new(None),
            pointer_source: Cell::new(None),
            placing: Cell::new(false),
            recheck_pending: Cell::new(false),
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
        auto_paste_button.connect_toggled(move |b| {
            auto_paste_tip.set_label(auto_paste_text(b.is_active()));
            p.config.borrow_mut().save(Setting::AutoPaste(b.is_active()));
        });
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

        // gtk4-layer-shell before 1.3 turns the compositor closing the surface (its output went away) into a
        // close request, which would destroy the window
        let p = main.clone();
        win.connect_close_request(move |_| {
            p.hide();
            glib::Propagation::Stop
        });

        // The compositor gives keyboard focus only to a mapped surface, so a re-check started here reaches it after
        // the popup's map: the popup under a still pointer gets its enter, and the first click works without motion.
        let p = Rc::downgrade(&main);
        win.connect_is_active_notify(move |win| {
            if win.is_active()
                && let Some(p) = p.upgrade()
                && p.recheck_pending.take()
            {
                p.with_pointer_session(|s| s.recheck_pointer_focus());
            }
        });

        main
    }

    // Without it (no layer shell, no wl_output version 4, or any error) the popup opens centered and only clicks
    // on its own output close it.
    pub fn start_pointer_session(self: &Rc<Self>) {
        let session = match WlPointerSession::connect_from_env(BACKDROP_NAMESPACE) {
            Ok(session) => session,
            Err(err) => return log_pointer_session_end(&err),
        };
        let fd = session.as_fd().as_raw_fd();
        self.pointer_session.replace(Some(session));
        let p = self.clone();
        let source = glib_unix::unix_fd_add_local(fd, glib::IOCondition::IN, move |_, _| {
            p.drain_pointer_events();
            glib::ControlFlow::Continue
        });
        self.pointer_source.set(Some(source));
    }

    fn drain_pointer_events(&self) {
        while let Some(Some(event)) = self.with_pointer_session(|s| s.try_next_event()) {
            self.on_pointer_event(event);
        }
    }

    fn on_pointer_event(&self, event: WlPointerSessionEvent) {
        match event {
            WlPointerSessionEvent::Placement { output, pointer } => {
                if self.placing.get() {
                    self.place(output.as_deref(), pointer);
                }
            }
            WlPointerSessionEvent::ClickedOutside | WlPointerSessionEvent::UncoveredOutputRemoved => {
                if self.win.is_visible() {
                    self.hide();
                }
            }
        }
    }

    fn on_pointer_timeout(self: &Rc<Self>) {
        let event = self.pointer_session.borrow_mut().as_mut().map(|s| s.on_timeout(Instant::now()));
        match event {
            Some(Some(event)) => self.on_pointer_event(event),
            // woken before the deadline, or a newer show's deadline is later
            Some(None) if self.placing.get() => self.arm_pointer_timeout(),
            _ => {}
        }
    }

    // Not cancelled: a no-op once the pointer is found.
    fn arm_pointer_timeout(self: &Rc<Self>) {
        let Some(deadline) = self.pointer_session.borrow().as_ref().and_then(|s| s.next_deadline()) else {
            return;
        };
        // glib counts whole milliseconds and drops the rest, so the wait is rounded up to never wake early
        let wait = deadline.saturating_duration_since(Instant::now()).as_nanos().div_ceil(1_000_000);
        let p = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(wait as u64), move || p.on_pointer_timeout());
    }

    // Runs f and sends what it wrote. Writes the socket can't take wait for the next call: the compositor would have
    // to stop reading for hundreds of shows to fill it. An error ends the session.
    fn with_pointer_session<R>(&self, f: impl FnOnce(&mut WlPointerSession) -> io::Result<R>) -> Option<R> {
        let result = {
            let mut session = self.pointer_session.borrow_mut();
            let session = session.as_mut()?;
            f(session).and_then(|r| session.flush().map(|_| r))
        };
        result.map_err(|err| self.end_pointer_session(&err)).ok()
    }

    fn end_pointer_session(&self, err: &io::Error) {
        log_pointer_session_end(err);
        // before the fd closes, so the source never watches a reused fd
        if let Some(source) = self.pointer_source.take() {
            source.remove();
        }
        self.pointer_session.replace(None);
        if self.placing.get() {
            self.place(None, None);
        }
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
        if let Some((dot, tip)) = &self.status {
            tip.set_label(text);
            dot.set_css_classes(&[classes::STATUS, if is_connected { classes::CONNECTED } else { classes::DISCONNECTED }]);
        }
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
        let paste = self.config.borrow().auto_paste.then(|| self.paste_request());
        self.unmap();
        if let Some(paste) = paste {
            // The compositor has unmapped the pop-up and moved the focus back once the sync returns.
            self.win.display().sync();
            let _ = self.client_sender.try_publish(ClientCommand::Paste(paste));
        }
        // After the paste request: widening the list back re-creates rows, which can take a while.
        self.search_field.clear();
        self.item_list.rewind();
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
    fn finish_warmup(self: &Rc<Self>) {
        self.warming.set(false);
        self.win.set_visible(false);
        self.win.set_opacity(1.0);
        self.win.set_keyboard_mode(KeyboardMode::Exclusive);
        if let Some(cmd) = self.pending_cmd.take() {
            self.apply(cmd);
        }
    }
    pub fn show(self: &Rc<Self>) {
        if self.placing.get() {
            return;
        }
        if self.win.is_visible() {
            return self.present();
        }
        if !self.locate() {
            self.place(None, None);
        }
    }

    // True: the popup is presented when its output is found, at the latest at the session's deadline.
    fn locate(self: &Rc<Self>) -> bool {
        let position = self.config.borrow().position;
        let located = self.with_pointer_session(|s| match position {
            Position::Center => s.locate_output(),
            Position::Pointer => s.locate_pointer(),
        });
        if located != Some(true) {
            return false;
        }
        self.placing.set(true);
        self.arm_pointer_timeout();
        true
    }

    // On the named output with the card at the pointer, if both are known. Otherwise centered where the compositor picks.
    fn place(&self, output: Option<&str>, pointer: Option<(f64, f64)>) {
        self.placing.set(false);
        let monitor = output.and_then(|name| monitor_by_connector(&self.win.display(), name));
        self.card_target.set(match (&monitor, pointer) {
            (Some(_), Some((x, y))) => CardTarget::At(x, y),
            _ => CardTarget::Center,
        });
        self.win.set_monitor(monitor.as_ref());
        // Before the popup maps, so no backdrop is ever above it. Without a known output, the popup's can't be told
        // apart: no backdrops, and only clicks on its own output close it.
        match (output, &monitor) {
            (Some(name), Some(_)) => self.with_pointer_session(|s| s.cover_outputs_except(name)),
            _ => self.with_pointer_session(|s| s.hide()),
        };
        self.recheck_pending.set(true);
        self.stage.queue_allocate();
        self.present();
    }

    fn present(&self) {
        self.win.present();
        self.search_field.focus();
        let _ = self.client_sender.try_publish(ClientCommand::SetVisible);
    }

    pub fn hide(&self) {
        // not shown yet: only the search for the pointer stops
        if self.placing.replace(false) {
            self.with_pointer_session(|s| s.hide());
            return;
        }
        self.unmap();
        self.search_field.clear();
        self.item_list.rewind();
    }
    fn unmap(&self) {
        self.win.set_visible(false);
        self.recheck_pending.set(false);
        self.with_pointer_session(|s| s.hide());
        self.clear_dialog.close();
        self.card.set_sensitive(true);
        // its release goes to whatever has the focus now
        self.history_key_held.set(None);
        let _ = self.client_sender.try_publish(ClientCommand::SetHidden);
    }

    pub fn toggle(self: &Rc<Self>) {
        if self.win.is_visible() || self.placing.get() {
            self.hide()
        } else {
            self.show()
        }
    }
    pub fn apply(self: &Rc<Self>, cmd: GuiCommand) {
        if cmd == GuiCommand::Quit {
            if let Some(app) = self.win.application() {
                app.quit();
            }
            return;
        }
        if self.warming.get() {
            self.pending_cmd.set(Some(cmd));
            return;
        }
        match cmd {
            GuiCommand::Show => self.show(),
            GuiCommand::Hide => self.hide(),
            GuiCommand::Toggle => self.toggle(),
            GuiCommand::Quit => {}
        }
    }
}

// the GUI runs on the defaults while its config file is invalid: says so, the reason on hover
fn config_warning(error: &str) -> gtk4::Box {
    let banner = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .css_classes([classes::CONFIG_WARNING])
        .build();
    banner.append(&icons::image(icons::WARNING));
    let label = gtk4::Label::builder()
        .label("Invalid config file, using the defaults (hover for details)")
        .wrap(true)
        .max_width_chars(1)
        .hexpand(true)
        .xalign(0.0)
        .build();
    banner.append(&label);
    tooltip::set(&banner, error);
    banner
}

// The card's top-left corner: centered, or at the pointer, kept inside the area.
fn card_origin(area: (i32, i32), card: (i32, i32), target: CardTarget) -> (i32, i32) {
    let (free_w, free_h) = ((area.0 - card.0).max(0), (area.1 - card.1).max(0));
    match target {
        CardTarget::Center => (free_w / 2, free_h / 2),
        CardTarget::At(x, y) => ((x as i32).clamp(0, free_w), (y as i32).clamp(0, free_h)),
    }
}

fn monitor_by_connector(display: &gdk::Display, connector: &str) -> Option<gdk::Monitor> {
    display
        .monitors()
        .iter::<gdk::Monitor>()
        .filter_map(Result::ok)
        .find(|m| m.connector().as_deref() == Some(connector))
}

fn log_pointer_session_end(err: &io::Error) {
    if err.kind() == io::ErrorKind::Unsupported {
        log_info!("Opening at the pointer and closing on clicks on other outputs are off: {err}");
    } else {
        log_error!("Opening at the pointer and closing on clicks on other outputs stopped: {err}");
    }
}

fn build_status_elements() -> (gtk4::Box, gtk4::Label) {
    let status = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .css_classes([classes::STATUS, classes::CONNECTING])
        .valign(gtk4::Align::Center)
        .build();
    let tip = tooltip::set(&status, CONNECTING);
    (status, tip)
}

fn auto_paste_text(on: bool) -> &'static str {
    if on { "Auto-paste: on" } else { "Auto-paste: off" }
}
