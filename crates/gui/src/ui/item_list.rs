use std::{
    cell::{Cell, Ref, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};

use clipleaf_ipc::{
    protocol::v1::models::{Kind, TypeSummary},
    search::{MatchMode, Query, QueryChange},
};

use gtk4::{
    CustomFilter, FilterChange, FilterListModel, ListScrollFlags, ListView, ScrolledWindow, SignalListItemFactory, SingleSelection, SliceListModel,
    gio::{
        self,
        prelude::{ActionMapExt, ListModelExt},
    },
    glib::{
        self,
        object::{Cast, CastNone, IsA, ObjectExt},
        variant::{StaticVariantType, ToVariant},
    },
    prelude::{BoxExt, EventControllerExt, FilterExt, GestureSingleExt, ListItemExt, WidgetExt},
};

use crate::{
    config::RowLimits,
    history_item::HistoryItem,
    ui::{
        classes,
        pages::{PAGE_LEN, Pages},
        row_stagger::RowStagger,
        row_widgets::{self, RowWidgets},
    },
};

// the store's order: pinned first, then newest first
type SortKey = (bool, u64);

pub struct ItemList {
    item_list: gio::ListStore,
    query: Rc<RefCell<Query>>,
    match_mode: MatchMode,
    filter: CustomFilter,
    filtered: FilterListModel,
    item_page_slice: SliceListModel,
    pages: Pages,
    footer_actions: gtk4::Box,
    stagger: Rc<RowStagger>,
    sort_key_map: RefCell<HashMap<u64, SortKey>>,
    // the kind index of each switched entry; the others show index 0, the default
    row_selected_kind_indices: Rc<RefCell<HashMap<u64, usize>>>,
    rows: Rc<RefCell<Vec<Weak<RowWidgets>>>>,
    selection: SingleSelection,
    empty_label: gtk4::Label,
    list_view: ListView,
    // "row.pin", "row.delete" and "row.next-kind" - the row buttons' actions
    row_actions: gio::SimpleActionGroup,
    pub root: gtk4::Box,
    type_switcher: bool,
    _factory: SignalListItemFactory,
}

impl ItemList {
    pub fn new(match_mode: MatchMode, row_limits: RowLimits, type_switcher: bool) -> Self {
        let item_list = gio::ListStore::new::<glib::BoxedAnyObject>();
        let query = Rc::new(RefCell::new(Query::default()));
        let q = query.clone();
        let filter = CustomFilter::new(move |obj| {
            obj.downcast_ref::<glib::BoxedAnyObject>()
                .is_some_and(|boxed| q.borrow().matches(&history_item(boxed).search))
        });
        // Not incremental: GTK would filter in idle callbacks, a frame or more after the key.
        let filtered = FilterListModel::new(Some(item_list.clone()), Some(filter.clone()));
        let factory = SignalListItemFactory::new();
        let item_page_slice = SliceListModel::new(Some(filtered.clone()), 0, PAGE_LEN);
        let stagger = RowStagger::new(&item_page_slice);
        let selection = SingleSelection::new(Some(stagger.model().clone()));
        let list_view = ListView::builder().model(&selection).factory(&factory).build();
        // The search entry keeps the keyboard focus: a row can't take it, not even on a click.
        list_view.set_can_focus(false);
        stagger.attach(&list_view);

        // GTK's own single click activation also selects rows on hover, so a click activates here instead.
        // The row's own gesture handles the release first and selects the clicked row.
        let click = gtk4::GestureClick::new();
        click.set_button(gtk4::gdk::BUTTON_PRIMARY);
        click.connect_released(|g, n_press, x, y| {
            let Some(list_view) = g.widget().and_downcast::<ListView>() else {
                return;
            };

            // Check if we are clicking an actual list view item.
            // Prevents a click on a non-item area from selecting the last selected row.
            if n_press != 1 || !list_view.pick(x, y, gtk4::PickFlags::DEFAULT).is_some_and(|w| w.is_ancestor(&list_view)) {
                return;
            }
            if let Some(selection) = list_view.model().and_downcast::<SingleSelection>() {
                let _ = list_view.activate_action("list.activate-item", Some(&selection.selected().to_variant()));
            }
        });
        list_view.add_controller(click);
        let row_actions = gio::SimpleActionGroup::new();
        list_view.insert_action_group("row", Some(&row_actions));

        let rows: Rc<RefCell<Vec<Weak<RowWidgets>>>> = Rc::default();
        let row_selected_kind_indices: Rc<RefCell<HashMap<u64, usize>>> = Rc::default();
        let (r, s) = (rows.clone(), row_selected_kind_indices.clone());
        factory.connect_setup(move |_, obj| {
            let Some(list_item) = obj.downcast_ref::<gtk4::ListItem>() else { return };
            let row = Rc::new(RowWidgets::new(row_limits, type_switcher));
            r.borrow_mut().push(Rc::downgrade(&row));
            list_item.set_child(Some(&row.root));

            let kind_indices = s.clone();
            list_item.connect_item_notify(move |list_item| match list_item.item() {
                Some(obj) => {
                    if let Some(boxed) = obj.downcast_ref::<glib::BoxedAnyObject>() {
                        let summary = &history_item(boxed).summary;
                        row.fill(summary, kind_indices.borrow().get(&summary.id).copied().unwrap_or(0))
                    }
                }
                None => row.clear(),
            });
        });
        tick_times_while_mapped(&list_view, rows.clone());

        let empty_label = gtk4::Label::builder()
            .css_classes([classes::MESSAGE])
            .label("No history yet")
            .visible(false)
            .vexpand(true)
            .hexpand(true)
            .build();

        let pages = Pages::new();
        let footer_actions = gtk4::Box::builder().hexpand(true).halign(gtk4::Align::End).build();
        let footer_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        footer_row.append(&pages.count_label);
        footer_row.append(&footer_actions);
        let footer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes([classes::FOOTER])
            .valign(gtk4::Align::End)
            .build();
        footer.append(&pages.paginator.row);
        footer.append(&footer_row);
        pages.paginator.reserve_height(&footer);

        let list_window = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .css_classes([classes::LIST])
            .child(&list_view)
            .build();
        // the message is drawn over the empty list, which keeps its height - the pop-up doesn't resize
        let list_area = gtk4::Overlay::builder().child(&list_window).build();
        list_area.add_overlay(&empty_label);

        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .build();

        root.append(&list_area);
        root.append(&footer);

        Self {
            item_list,
            query,
            filter,
            filtered,
            item_page_slice,
            pages,
            footer_actions,
            match_mode,
            stagger,
            sort_key_map: RefCell::default(),
            row_selected_kind_indices,
            rows,
            selection,
            list_view,
            row_actions,
            type_switcher,
            _factory: factory,
            empty_label,
            root,
        }
    }

    pub fn reset(&self) {
        self.sort_key_map.borrow_mut().clear();
        self.row_selected_kind_indices.borrow_mut().clear();
        self.pages.set_unfetched(0);
        self.item_list.remove_all();
        self.pages.rewind();
        self.item_page_slice.set_offset(0);
        self.show_results();
    }

    /// The next older entries: its pinned ones below the pinned ones in the list, the rest below
    /// everything. The worker drops the changes to entries a page still has to bring, so none of
    /// these is in the list yet.
    pub fn append_page(&self, items: Vec<HistoryItem>, remaining: u64) {
        self.pages.set_unfetched(remaining);
        if items.is_empty() {
            self.update_labels();
            return;
        }
        let was_empty = self.item_list.n_items() == 0;
        let (pinned, page): (Vec<_>, Vec<_>) = items
            .into_iter()
            .map(|item| {
                self.sort_key_map
                    .borrow_mut()
                    .insert(item.summary.id, (item.summary.pinned, item.summary.seq));
                glib::BoxedAnyObject::new(item)
            })
            .partition(|obj| history_item(obj).summary.pinned);
        if was_empty {
            // the first page builds every row - staggered like a widening
            self.stagger.render_more_rows(&self.list_view);
        }
        if !pinned.is_empty() {
            self.item_list.splice(self.position_for((false, u64::MAX)), 0, &pinned);
        }
        self.item_list.splice(self.item_list.n_items(), 0, &page);
        if was_empty {
            self.show_results();
        } else {
            self.update_labels();
        }
    }

    /// A new or changed entry: moved to where its seq puts it.
    pub fn upsert(&self, item: HistoryItem) {
        let (id, key) = (item.summary.id, (item.summary.pinned, item.summary.seq));
        let on_top = matches!(self.selection.selected(), 0 | gtk4::INVALID_LIST_POSITION);
        let obj = glib::BoxedAnyObject::new(item);
        let old = self.sort_key_map.borrow_mut().insert(id, key);
        let pos = match old.and_then(|old_key| self.position_of(id, old_key).map(|pos| (pos, old_key))) {
            Some((pos, old_key)) if old_key == key => {
                self.item_list.splice(pos, 1, &[obj]);
                pos
            }
            old => {
                if let Some((old_pos, _)) = old {
                    self.item_list.remove(old_pos);
                }
                let pos = self.position_for(key);
                self.item_list.insert(pos, &obj);
                pos
            }
        };
        self.update_labels();
        // stick to the top for a new copy, unless navigated or searching
        if pos == 0 && on_top && self.pages.current() == 0 && self.query.borrow().is_empty() {
            self.list_view.scroll_to(0, ListScrollFlags::SELECT, None);
        }
    }

    pub fn remove(&self, id: u64) {
        self.row_selected_kind_indices.borrow_mut().remove(&id);
        let Some(key) = self.sort_key_map.borrow_mut().remove(&id) else { return };
        if let Some(pos) = self.position_of(id, key) {
            self.item_list.remove(pos);
        }
        if self.pages.clamp(self.filtered.n_items()) {
            self.stagger.recreate_all_rows(&self.list_view);
            self.item_page_slice.set_offset(self.pages.current_page_start_offset());
            self.show_results();
        } else {
            self.update_labels();
        }
    }

    // the number of entries sorted before "key"
    fn position_for(&self, key: SortKey) -> u32 {
        let (mut lo, mut hi) = (0, self.item_list.n_items());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.key_at(mid) > key {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    fn position_of(&self, id: u64, key: SortKey) -> Option<u32> {
        let pos = self.position_for(key);
        let boxed = self.item_list.item(pos).and_downcast::<glib::BoxedAnyObject>()?;
        (history_item(&boxed).summary.id == id).then_some(pos)
    }

    fn get_row_object_id(&self, id: u64) -> Option<glib::BoxedAnyObject> {
        let key = self.sort_key_map.borrow().get(&id).copied()?;
        let pos = self.position_of(id, key)?;
        self.item_list.item(pos).and_downcast::<glib::BoxedAnyObject>()
    }

    /// Shows the next (`step` 1) or previous (-1) restore kind of entry `id`, wrapping around.
    /// False when the entry has only one kind.
    pub fn step_kind(&self, id: u64, step: i32) -> bool {
        if !self.type_switcher {
            return false;
        }
        let Some(boxed) = self.get_row_object_id(id) else { return false };
        let summary = &history_item(&boxed).summary;
        let count = row_widgets::restore_kinds_count(summary);
        if count < 2 {
            return false;
        }
        let old = self.row_selected_kind_indices.borrow().get(&id).copied().unwrap_or(0);
        let new = (old as i64 + i64::from(step)).rem_euclid(count as i64) as usize;
        if new == 0 {
            self.row_selected_kind_indices.borrow_mut().remove(&id);
        } else {
            self.row_selected_kind_indices.borrow_mut().insert(id, new);
        }
        // "Default" and the default kind show the same type
        let shown = |index| row_widgets::shown_kind(summary, index).map(|t| t as *const TypeSummary);
        let preview_changed = shown(old) != shown(new);
        for row in self.rows.borrow().iter().filter_map(Weak::upgrade).filter(|r| r.is_showing_id(id)) {
            row.fill(summary, new);
            row.slide(step > 0, preview_changed);
        }
        true
    }

    /// The kind to restore for entry `id`: None (every type) unless it was switched to a kind.
    pub fn restore_kind(&self, id: u64) -> Option<Kind> {
        let kind_index = self.row_selected_kind_indices.borrow().get(&id).copied()?;
        let boxed = self.get_row_object_id(id)?;
        row_widgets::restore_kinds(&history_item(&boxed).summary)
            .nth(kind_index.checked_sub(1)?)
            .map(|s| s.kind)
    }

    /// Every switched entry back to its default.
    pub fn show_default_kinds(&self) {
        let switched = std::mem::take(&mut *self.row_selected_kind_indices.borrow_mut());
        for id in switched.into_keys() {
            let Some(boxed) = self.get_row_object_id(id) else { continue };
            let summary = &history_item(&boxed).summary;
            for row in self.rows.borrow().iter().filter_map(Weak::upgrade).filter(|r| r.is_showing_id(id)) {
                row.fill(summary, 0);
            }
        }
    }

    fn key_at(&self, pos: u32) -> SortKey {
        self.item_list
            .item(pos)
            .and_downcast::<glib::BoxedAnyObject>()
            .map_or((false, 0), |boxed| {
                let summary = &history_item(&boxed).summary;
                (summary.pinned, summary.seq)
            })
    }

    pub fn set_query(&self, text: &str) {
        let query = Query::new(text, self.match_mode);
        let change = query.change_from(&self.query.borrow());
        self.query.replace(query);
        let change = match change {
            QueryChange::Same => return,
            QueryChange::Narrower => FilterChange::MoreStrict,
            QueryChange::Wider => FilterChange::LessStrict,
            QueryChange::Different => FilterChange::Different,
        };
        // Before the filter: the slice must already be small when the rows come back. A narrower
        // query on page 0 only drops rows, a wider one keeps them and adds matches in between.
        if change == FilterChange::Different || self.pages.current() != 0 {
            self.stagger.recreate_all_rows(&self.list_view);
        } else if change == FilterChange::LessStrict {
            self.stagger.render_more_rows(&self.list_view);
        }
        self.pages.rewind();
        self.item_page_slice.set_offset(0);
        self.filter.changed(change);
        self.show_results();
    }

    pub fn connect_page_selected(&self, f: impl Fn(u32) + 'static) {
        self.pages.paginator.connect_select(f);
    }

    /// Shows `page`, clamped to the fetched ones, with its top entry selected.
    pub fn set_page(&self, page: u32) {
        if !self.pages.go_to(page, self.filtered.n_items()) {
            return;
        }
        self.stagger.recreate_all_rows(&self.list_view);
        self.item_page_slice.set_offset(self.pages.current_page_start_offset());
        self.show_results();
    }

    /// Page 0 with its top entry selected, also when it is already on page 0.
    pub fn rewind(&self) {
        if self.pages.current() == 0 {
            self.show_results();
        } else {
            self.set_page(0);
        }
    }

    pub fn turn_page(&self, delta: i32) {
        self.set_page(self.pages.current().saturating_add_signed(delta));
    }

    pub fn connect_activate(&self, f: impl Fn(u64) + 'static) {
        let shown = self.selection.clone();
        self.list_view.connect_activate(move |_, pos| {
            if let Some(boxed) = shown.item(pos).and_downcast::<glib::BoxedAnyObject>() {
                f(history_item(&boxed).summary.id);
            }
        });
    }

    pub fn move_selection(&self, delta: i32) {
        let shown = self.selection.n_items();
        if shown == 0 {
            return;
        }
        let selected = match self.selection.selected() {
            gtk4::INVALID_LIST_POSITION => 0,
            pos => pos,
        };
        let pos = selected.saturating_add_signed(delta).min(shown - 1);
        self.list_view.scroll_to(pos, ListScrollFlags::SELECT, None);
    }

    pub fn selected_id(&self) -> Option<u64> {
        self.selected_entry().map(|(id, _)| id)
    }

    pub fn selected_entry(&self) -> Option<(u64, bool)> {
        let boxed = self.selection.selected_item().and_downcast::<glib::BoxedAnyObject>()?;
        let summary = &history_item(&boxed).summary;
        Some((summary.id, summary.pinned))
    }

    pub fn connect_pin(&self, f: impl Fn(u64, bool) + 'static) {
        let action = gio::SimpleAction::new("pin", Some(&<(u64, bool)>::static_variant_type()));
        action.connect_activate(move |_, target| {
            if let Some((id, pinned)) = target.and_then(|t| t.get::<(u64, bool)>()) {
                f(id, pinned);
            }
        });
        self.row_actions.add_action(&action);
    }

    pub fn connect_delete(&self, f: impl Fn(u64) + 'static) {
        let action = gio::SimpleAction::new("delete", Some(&u64::static_variant_type()));
        action.connect_activate(move |_, target| {
            if let Some(id) = target.and_then(|t| t.get::<u64>()) {
                f(id);
            }
        });
        self.row_actions.add_action(&action);
    }

    pub fn connect_next_kind(&self, f: impl Fn(u64) + 'static) {
        let action = gio::SimpleAction::new("next-kind", Some(&u64::static_variant_type()));
        action.connect_activate(move |_, target| {
            if let Some(id) = target.and_then(|t| t.get::<u64>()) {
                f(id);
            }
        });
        self.row_actions.add_action(&action);
    }

    /// Selects the newest shown entry and updates the labels.
    fn show_results(&self) {
        self.update_labels();
        if self.filtered.n_items() > 0 {
            self.list_view.scroll_to(0, ListScrollFlags::SELECT, None);
        }
    }

    pub fn add_footer_action(&self, button: &impl IsA<gtk4::Widget>) {
        self.footer_actions.append(button);
    }

    fn update_labels(&self) {
        // All matches, not only the rows the stagger has let in so far.
        let (shown, loaded) = (self.filtered.n_items(), self.item_list.n_items());
        let empty = shown == 0;
        self.pages.count_label.set_visible(!empty);
        self.empty_label.set_visible(empty);
        self.empty_label.set_label(if loaded == 0 { "No history yet" } else { "No matches" });
        self.pages.update(shown, loaded, !self.query.borrow().is_empty());
    }
}

// the rows' "copied X ago" labels, refreshed on show and every minute while shown - no timer
// while hidden
fn tick_times_while_mapped(view: &ListView, rows: Rc<RefCell<Vec<Weak<RowWidgets>>>>) {
    let source = Rc::new(Cell::new(None::<glib::SourceId>));
    let s = source.clone();
    view.connect_map(move |view| {
        // after the first frame is sent: changed labels re-measure their rows, which would delay it.
        // after-paint is still before the send, so the refresh waits for the next idle.
        if let Some(clock) = view.frame_clock() {
            let rows = rows.clone();
            let handler = Rc::new(Cell::new(None));
            let h = handler.clone();
            handler.set(Some(clock.connect_after_paint(move |clock| {
                let rows = rows.clone();
                glib::idle_add_local_once(move || refresh_times(&rows));
                if let Some(id) = h.take() {
                    clock.disconnect(id);
                }
            })));
        }
        let rows = rows.clone();
        let id = glib::timeout_add_seconds_local(60, move || {
            refresh_times(&rows);
            glib::ControlFlow::Continue
        });
        if let Some(old) = s.replace(Some(id)) {
            old.remove();
        }
    });
    view.connect_unmap(move |_| {
        if let Some(id) = source.take() {
            id.remove();
        }
    });
}

// rows GTK has dropped are forgotten here
fn refresh_times(rows: &RefCell<Vec<Weak<RowWidgets>>>) {
    let now = row_widgets::now_ms();
    rows.borrow_mut()
        .retain(|row| row.upgrade().inspect(|row| row.refresh_time(now)).is_some());
}

/// The `HistoryItem` in a ListStore object. `BoxedAnyObject::borrow` panics on another type, so
/// this is the only place that names it.
fn history_item(boxed: &glib::BoxedAnyObject) -> Ref<'_, HistoryItem> {
    boxed.borrow::<HistoryItem>()
}

#[cfg(test)]
mod tests {
    //! The list's model state after each operation: the store, the page window, the selection and
    //! the footer. Needs a display: GTK runs on one thread of its own, initialized once, and each
    //! test runs there. Skipped unless CLIPLEAF_GTK_TEST_DISPLAY is set (CI, `gtk-tests.sh`, which
    //! start a private headless sway), so a plain `cargo test` never touches the desktop session.
    //! With it set, a GTK that can't initialize fails the test. Rows that grow in over frames
    //! (`RowStagger`) need frames, so only state that doesn't depend on ticks is checked.

    use std::{
        panic::{self, UnwindSafe},
        sync::{OnceLock, mpsc},
        thread,
    };

    use clipleaf_ipc::protocol::v1::models::{EntrySummary, Kind, TypeSummary};
    use gtk4::prelude::{ButtonExt, WidgetExt};

    use super::*;

    type Job = Box<dyn FnOnce() + Send>;

    /// The GTK thread, or None when GTK can't initialize.
    fn gtk_thread() -> Option<&'static mpsc::Sender<Job>> {
        static GTK: OnceLock<Option<mpsc::Sender<Job>>> = OnceLock::new();
        GTK.get_or_init(|| {
            let (jobs, rx) = mpsc::channel::<Job>();
            let (ready_tx, ready) = mpsc::channel();
            thread::Builder::new()
                .name("gtk-tests".into())
                .spawn(move || {
                    let ok = gtk4::init().is_ok();
                    ready_tx.send(ok).unwrap();
                    if ok {
                        for job in rx {
                            job();
                        }
                    }
                })
                .unwrap();
            ready.recv().unwrap().then_some(jobs)
        })
        .as_ref()
    }

    /// Runs `f` on the GTK thread and re-raises its panic here.
    fn gtk_test(f: impl FnOnce() + Send + UnwindSafe + 'static) {
        if std::env::var_os("CLIPLEAF_GTK_TEST_DISPLAY").is_none() {
            eprintln!("skipped: CLIPLEAF_GTK_TEST_DISPLAY is not set (see gtk-tests.sh)");
            return;
        }
        let gtk = gtk_thread().expect("CLIPLEAF_GTK_TEST_DISPLAY is set, but GTK can't initialize");
        let (tx, rx) = mpsc::sync_channel(1);
        gtk.send(Box::new(move || {
            let _ = tx.send(panic::catch_unwind(f));
        }))
        .unwrap();
        if let Err(panic) = rx.recv().expect("the GTK thread died") {
            panic::resume_unwind(panic);
        }
    }

    fn item(id: u64, seq: u64, text: &str) -> HistoryItem {
        HistoryItem::with_search_text(EntrySummary {
            id,
            seq,
            time_ms: 1_700_000_000_000 + seq,
            pinned: false,
            types: vec![TypeSummary {
                mime: "text/plain;charset=utf-8".into(),
                size: text.len() as u64,
                kind: Kind::Text,
                thumb: None,
                file_count: None,
                preview: text.as_bytes().to_vec(),
            }],
            score: None,
            file_op: None,
        })
    }

    /// Entries with id = seq and the text "entry <id>", newest first.
    fn items(newest: u64, oldest: u64) -> Vec<HistoryItem> {
        (oldest..=newest).rev().map(|i| item(i, i, &format!("entry {i}"))).collect()
    }

    fn ids_of(model: &impl glib::prelude::IsA<gio::ListModel>) -> Vec<u64> {
        let model = model.as_ref();
        (0..model.n_items())
            .map(|i| {
                let boxed = model.item(i).and_downcast::<glib::BoxedAnyObject>().unwrap();
                history_item(&boxed).summary.id
            })
            .collect()
    }

    fn range(newest: u64, oldest: u64) -> Vec<u64> {
        (oldest..=newest).rev().collect()
    }

    /// The store, newest first.
    fn stored(list: &ItemList) -> Vec<u64> {
        ids_of(&list.item_list)
    }

    /// The rows of the current page.
    fn page_rows(list: &ItemList) -> Vec<u64> {
        ids_of(&list.item_page_slice)
    }

    fn label(list: &ItemList) -> String {
        list.pages.count_label.label().to_string()
    }

    /// Page buttons shown, and how many of them can be picked.
    fn page_buttons(list: &ItemList) -> (usize, usize) {
        // the row holds the paginator box, which holds the buttons
        let mut child = list.pages.paginator.row.first_child().and_then(|root| root.first_child());
        let (mut shown, mut pickable) = (0, 0);
        while let Some(widget) = child {
            if let Some(button) = widget.downcast_ref::<gtk4::Button>()
                && button.label().is_some_and(|l| l.parse::<u32>().is_ok())
                && button.is_visible()
            {
                shown += 1;
                pickable += usize::from(button.is_sensitive());
            }
            child = widget.next_sibling();
        }
        (shown, pickable)
    }

    fn preview(list: &ItemList, pos: u32) -> Vec<u8> {
        let boxed = list.item_list.item(pos).and_downcast::<glib::BoxedAnyObject>().unwrap();
        history_item(&boxed).summary.types[0].preview.clone()
    }

    #[test]
    fn pages_are_appended_below_in_order_and_counted() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(5, 3), 2);
            list.append_page(items(2, 1), 0);
            assert_eq!(stored(&list), [5, 4, 3, 2, 1]);
            assert_eq!(label(&list), "5 items");
            assert_eq!(list.selected_id(), Some(5));
        });
    }

    #[test]
    fn a_new_newest_entry_is_inserted_at_the_top() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(3, 1), 0);
            list.upsert(item(4, 4, "new"));
            assert_eq!(stored(&list), [4, 3, 2, 1]);
            assert_eq!(label(&list), "4 items");
        });
    }

    #[test]
    fn an_entry_whose_seq_grew_moves_to_the_top() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(3, 1), 0);
            list.upsert(item(1, 9, "entry 1"));
            assert_eq!(stored(&list), [1, 3, 2]);
            assert_eq!(label(&list), "3 items");
        });
    }

    #[test]
    fn an_update_with_the_same_seq_replaces_the_entry_in_place() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(3, 1), 0);
            list.upsert(item(2, 2, "replaced"));
            assert_eq!(stored(&list), [3, 2, 1]);
            assert_eq!(preview(&list, 1), b"replaced");
        });
    }

    #[test]
    fn removing_an_unknown_id_changes_nothing_and_a_known_one_is_removed() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(3, 1), 0);
            list.remove(99);
            assert_eq!(stored(&list), [3, 2, 1]);
            list.remove(2);
            assert_eq!(stored(&list), [3, 1]);
            assert_eq!(label(&list), "2 items");
            // An id that is gone is unknown again.
            list.remove(2);
            assert_eq!(stored(&list), [3, 1]);
        });
    }

    #[test]
    fn with_250_entries_there_are_3_pages_and_a_page_past_the_end_shows_the_last_one() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(250, 151), 150);
            list.append_page(items(150, 51), 50);
            list.append_page(items(50, 1), 0);
            assert_eq!(page_rows(&list), range(250, 151));
            assert_eq!(page_buttons(&list), (3, 3));

            list.set_page(1);
            assert_eq!(list.pages.current(), 1);
            assert_eq!(page_rows(&list), range(150, 51), "entries 101-200");
            assert_eq!(list.selected_id(), Some(150), "the page's top row");
            assert_eq!(label(&list), "101-200 of 250");

            list.set_page(99);
            assert_eq!(list.pages.current(), 2);
            assert_eq!(page_rows(&list), range(50, 1));
            assert_eq!(list.selected_id(), Some(50));
            assert_eq!(label(&list), "201-250 of 250");
        });
    }

    #[test]
    fn when_the_last_page_empties_the_previous_page_is_shown_with_its_top_row_selected() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(250, 1), 0);
            list.set_page(2);
            for id in 1..50 {
                list.remove(id);
            }
            assert_eq!((list.pages.current(), page_rows(&list)), (2, vec![50]));
            list.remove(50);
            assert_eq!(list.pages.current(), 1);
            assert_eq!(page_rows(&list), range(150, 51));
            assert_eq!(list.selected_id(), Some(150));
            assert_eq!(page_buttons(&list), (2, 2));
        });
    }

    #[test]
    fn reset_empties_the_list_and_goes_back_to_page_0() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(250, 1), 0);
            list.set_page(2);
            list.reset();
            assert_eq!((stored(&list), list.pages.current()), (vec![], 0));
            assert_eq!(list.item_page_slice.offset(), 0);
            // assert!(list.empty_label.is_visible() && !list.list_window.is_visible());
            assert_eq!(list.empty_label.label(), "No history yet");

            // The next history starts on its first page.
            list.append_page(items(120, 1), 0);
            assert_eq!(page_rows(&list), range(120, 21));
            assert_eq!(list.selected_id(), Some(120));
        });
    }

    #[test]
    fn a_search_goes_back_to_page_0_and_counts_its_matches_among_the_loaded_entries() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(250, 1), 0);
            list.set_page(2);
            // "entry 2", "entry 20"-"entry 29", "entry 200"-"entry 250"
            list.set_query("entry 2");
            assert_eq!((list.pages.current(), list.item_page_slice.offset()), (0, 0));
            assert_eq!(label(&list), "62 of 250");
            assert_eq!(page_rows(&list)[..3], [250, 249, 248]);
            assert_eq!(list.selected_id(), Some(250));
            assert_eq!(page_buttons(&list), (0, 0));
        });
    }

    #[test]
    fn a_paged_history_is_labeled_with_the_shown_range_and_a_grouped_total() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(250, 1), 0);
            assert_eq!(label(&list), "1-100 of 250");

            let big = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            big.append_page(items(1300, 1201), 1134);
            assert_eq!(label(&big), "1-100 of 1,234");
        });
    }

    #[test]
    fn entries_not_fetched_yet_count_as_pages_that_cannot_be_picked_yet() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(250, 151), 150);
            assert_eq!(label(&list), "1-100 of 250");
            assert_eq!(page_buttons(&list), (3, 1));
            list.set_page(1);
            assert_eq!(list.pages.current(), 0, "only fetched pages can be shown");

            list.append_page(items(150, 51), 50);
            assert_eq!(page_buttons(&list), (3, 2));
            list.set_page(1);
            assert_eq!(page_rows(&list), range(150, 51));
        });
    }

    fn pinned(mut item: HistoryItem) -> HistoryItem {
        item.summary.pinned = true;
        item
    }

    #[test]
    fn a_pages_pinned_entries_join_the_pinned_ones_on_top_and_the_rest_go_below_everything() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(vec![item(6, 6, "6"), pinned(item(5, 5, "5")), item(4, 4, "4")], 3);
            assert_eq!(stored(&list), [5, 6, 4]);
            list.append_page(vec![pinned(item(3, 3, "3")), item(2, 2, "2"), item(1, 1, "1")], 0);
            assert_eq!(stored(&list), [5, 3, 6, 4, 2, 1]);
            // the first pin is the default row
            list.set_page(0);
            assert_eq!(list.selected_id(), Some(5));
        });
    }

    #[test]
    fn pinning_moves_an_entry_into_the_pinned_section_and_unpinning_moves_it_back_by_its_seq() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(3, 1), 0);
            list.upsert(pinned(item(1, 1, "entry 1")));
            assert_eq!(stored(&list), [1, 3, 2]);
            list.upsert(pinned(item(2, 2, "entry 2")));
            assert_eq!(stored(&list), [2, 1, 3]);
            list.upsert(item(1, 1, "entry 1"));
            assert_eq!(stored(&list), [2, 3, 1]);
            // a new copy goes below the pins
            list.upsert(item(4, 4, "entry 4"));
            assert_eq!(stored(&list), [2, 4, 3, 1]);
            list.remove(2);
            assert_eq!(stored(&list), [4, 3, 1]);
        });
    }

    #[test]
    fn rewind_selects_the_top_entry_again_also_when_already_on_page_0() {
        gtk_test(|| {
            let list = ItemList::new(MatchMode::Literal, RowLimits::default(), false);
            list.append_page(items(5, 1), 0);
            list.move_selection(2);
            assert_eq!(list.selected_id(), Some(3));
            list.rewind();
            assert_eq!(list.selected_id(), Some(5));
        });
    }
}
