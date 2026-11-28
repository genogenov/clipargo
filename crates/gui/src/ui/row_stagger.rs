use std::{cell::Cell, rc::Rc};

use gtk4::{
    ListView, SliceListModel, gio,
    glib::{self, object::Cast},
    prelude::{ListModelExt, WidgetExt, WidgetExtManual},
};

/// GtkListView builds a row widget for at most this many items around the visible ones
/// (GTK_LIST_VIEW_MAX_LIST_ITEMS), so items past it come back without building anything.
const ROW_WIDGET_WINDOW: u32 = 200;
/// About a screenful, built in the first frame.
const FIRST_ROWS: u32 = 10;
const ROWS_PER_FRAME: u32 = 12;
const ALL: u32 = u32::MAX;

/// When many rows come back at once (a cleared query), GTK builds a widget for each of them in one
/// layout. This shows them a frame's worth at a time instead, through a slice of the model.
pub struct RowStagger {
    source: gio::ListModel,
    slice: SliceListModel,
    tick: Cell<Option<gtk4::TickCallbackId>>,
    // Ticks run in the update phase of the frame that is about to paint, so the first one after a
    // widen or a show belongs to the frame that paints that size, and must not grow it.
    skip_tick: Cell<bool>,
}

impl RowStagger {
    pub fn new(source: &impl glib::prelude::IsA<gio::ListModel>) -> Rc<Self> {
        let source = source.clone().upcast();
        Rc::new(Self {
            slice: SliceListModel::new(Some(source.clone()), 0, ALL),
            source,
            tick: Cell::new(None),
            skip_tick: Cell::new(false),
        })
    }

    pub fn model(&self) -> &SliceListModel {
        &self.slice
    }

    /// Grows only while `view` is mapped: a hidden window gets no frames, and the GUI keeps zero
    /// wakeups while hidden.
    pub fn attach(self: &Rc<Self>, view: &ListView) {
        let weak = Rc::downgrade(self);
        view.connect_map(move |view| {
            if let Some(stagger) = weak.upgrade() {
                stagger.start(view);
            }
        });
        let weak = Rc::downgrade(self);
        view.connect_unmap(move |_| {
            if let Some(stagger) = weak.upgrade() {
                stagger.stop();
            }
        });
    }

    /// Rows came back: only the ones still built (at least a screenful) in this frame, the rest over
    /// the next frames.
    pub fn render_more_rows(self: &Rc<Self>, view: &ListView) {
        // Capped at the widget window: once grown to ALL, the count is every match.
        self.slice.set_size(self.slice.n_items().clamp(FIRST_ROWS, ROW_WIDGET_WINDOW));
        self.skip_tick.set(true);
        if view.is_mapped() {
            self.start(view);
        }
    }

    /// Rows are replaced (another page, a different query): back to a screenful, grown from there.
    /// Before the change, so the slice is already small when the new rows come.
    pub fn recreate_all_rows(self: &Rc<Self>, view: &ListView) {
        self.slice.set_size(FIRST_ROWS);
        self.skip_tick.set(true);
        if view.is_mapped() {
            self.start(view);
        }
    }

    fn start(self: &Rc<Self>, view: &ListView) {
        if self.slice.size() == ALL {
            return;
        }
        if let Some(id) = self.tick.take() {
            self.tick.set(Some(id));
            return;
        }
        self.skip_tick.set(true);
        let weak = Rc::downgrade(self);
        let id = view.add_tick_callback(move |_, _| {
            let Some(stagger) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if stagger.skip_tick.replace(false) || stagger.grow() {
                glib::ControlFlow::Continue
            } else {
                stagger.tick.take();
                glib::ControlFlow::Break
            }
        });
        self.tick.set(Some(id));
    }

    fn stop(&self) {
        if let Some(id) = self.tick.take() {
            id.remove();
        }
    }

    /// One frame's growth. Past the row-widget window the rest costs no widgets, so it all comes
    /// in at once (the scrollbar and End then cover the whole list). False once everything is in.
    fn grow(&self) -> bool {
        let size = self.slice.size() + ROWS_PER_FRAME;
        if size >= ROW_WIDGET_WINDOW.min(self.source.n_items()) {
            self.slice.set_size(ALL);
            false
        } else {
            self.slice.set_size(size);
            true
        }
    }
}
