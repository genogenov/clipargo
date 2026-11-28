use std::{
    cell::{Ref, RefCell},
    collections::HashMap,
    rc::Rc,
};

use clipleaf_ipc::search::{MatchMode, Query, QueryChange};

use gtk4::{
    CustomFilter, FilterChange, FilterListModel, ListScrollFlags, ListView, ScrolledWindow, SignalListItemFactory, SingleSelection,
    gio::{self, prelude::ListModelExt},
    glib::{
        self,
        object::{Cast, CastNone},
        variant::ToVariant,
    },
    prelude::{BoxExt, EventControllerExt, FilterExt, GestureSingleExt, ListItemExt, WidgetExt},
};

use crate::{
    history_item::HistoryItem,
    ui::{row_stagger::RowStagger, row_widgets::RowWidgets},
};

// TODO: replace with the match mode setting
const MATCH_MODE: MatchMode = MatchMode::Literal;

pub struct ItemList {
    item_list: gio::ListStore,
    query: Rc<RefCell<Query>>,
    filter: CustomFilter,
    filtered: FilterListModel,
    stagger: Rc<RowStagger>,
    // id -> seq of every entry in the store, to find one by binary search
    seqs: RefCell<HashMap<u64, u64>>,
    selection: SingleSelection,
    list_window: ScrolledWindow,
    empty_label: gtk4::Label,
    list_view: ListView,
    count_label: gtk4::Label,
    pub root: gtk4::Box,
    _factory: SignalListItemFactory,
}

impl ItemList {
    pub fn new() -> Self {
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
        let stagger = RowStagger::new(&filtered);
        let selection = SingleSelection::new(Some(stagger.model().clone()));
        let list_view = ListView::builder()
            .model(&selection)
            .factory(&factory)
            .css_classes(["clipleaf-item-list"])
            .build();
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

        factory.connect_setup(|_, obj| {
            let Some(list_item) = obj.downcast_ref::<gtk4::ListItem>() else { return };
            let row = RowWidgets::new();
            list_item.set_child(Some(&row.root));

            list_item.connect_item_notify(move |list_item| match list_item.item() {
                Some(obj) => {
                    if let Some(boxed) = obj.downcast_ref::<glib::BoxedAnyObject>() {
                        row.fill(&history_item(boxed).summary)
                    }
                }
                None => row.clear(),
            });
        });

        let empty_label = gtk4::Label::builder()
            .css_classes(["clipleaf-item-list-empty-label"])
            .label("No history yet")
            .visible(false)
            .vexpand(true)
            .hexpand(true)
            .build();

        let count_label = gtk4::Label::builder()
            .css_classes(["clipleaf-item-list-count-label"])
            .valign(gtk4::Align::End)
            .halign(gtk4::Align::Center)
            .build();

        let list_window = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .css_classes(["clipleaf-item-list-window"])
            .child(&list_view)
            .visible(false)
            .build();

        let root = gtk4::Box::builder()
            .css_classes(["clipleaf-item-list-root"])
            .orientation(gtk4::Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .build();

        root.append(&list_window);
        root.append(&empty_label);
        root.append(&count_label);

        Self {
            item_list,
            query,
            filter,
            filtered,
            stagger,
            seqs: RefCell::default(),
            selection,
            list_window,
            list_view,
            _factory: factory,
            empty_label,
            root,
            count_label,
        }
    }

    pub fn reset(&self) {
        self.seqs.borrow_mut().clear();
        self.item_list.remove_all();
        self.show_results();
    }

    /// The next older entries, below everything in the list.
    pub fn append_page(&self, items: Vec<HistoryItem>) {
        let was_empty = self.item_list.n_items() == 0;
        let mut page = Vec::with_capacity(items.len());
        let mut seqs = self.seqs.borrow_mut();
        for item in items {
            let (id, seq) = (item.summary.id, item.summary.seq);
            if seqs.contains_key(&id) {
                self.upsert(item);
                continue;
            }
            seqs.insert(id, seq);
            page.push(glib::BoxedAnyObject::new(item));
        }
        let Some(first) = page.first() else { return };
        let pos = self.position_for(history_item(first).summary.seq);
        if was_empty {
            // the first page builds every row - staggered like a widening
            self.stagger.widen(&self.list_view);
        }
        self.item_list.splice(pos, 0, &page);
        if was_empty {
            self.show_results();
        } else {
            self.update_labels();
        }
    }

    /// A new or changed entry: moved to where its seq puts it.
    pub fn upsert(&self, item: HistoryItem) {
        let (id, seq) = (item.summary.id, item.summary.seq);
        let on_top = matches!(self.selection.selected(), 0 | gtk4::INVALID_LIST_POSITION);
        let obj = glib::BoxedAnyObject::new(item);
        let old = self.seqs.borrow_mut().insert(id, seq);
        let pos = match old.and_then(|old_seq| self.position_of(id, old_seq).map(|pos| (pos, old_seq))) {
            Some((pos, old_seq)) if old_seq == seq => {
                self.item_list.splice(pos, 1, &[obj]);
                pos
            }
            old => {
                if let Some((old_pos, _)) = old {
                    self.item_list.remove(old_pos);
                }
                let pos = self.position_for(seq);
                self.item_list.insert(pos, &obj);
                pos
            }
        };
        self.update_labels();
        // stick to the top for a new copy, unless navigated or searching
        if pos == 0 && on_top && self.query.borrow().is_empty() {
            self.list_view.scroll_to(0, ListScrollFlags::SELECT, None);
        }
    }

    pub fn remove(&self, id: u64) {
        let Some(seq) = self.seqs.borrow_mut().remove(&id) else { return };
        if let Some(pos) = self.position_of(id, seq) {
            self.item_list.remove(pos);
        }
        self.update_labels();
    }

    // the store is newest first: the number of entries with a higher seq
    fn position_for(&self, seq: u64) -> u32 {
        let (mut lo, mut hi) = (0, self.item_list.n_items());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.seq_at(mid) > seq {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    fn position_of(&self, id: u64, seq: u64) -> Option<u32> {
        let pos = self.position_for(seq);
        let boxed = self.item_list.item(pos).and_downcast::<glib::BoxedAnyObject>()?;
        (history_item(&boxed).summary.id == id).then_some(pos)
    }

    fn seq_at(&self, pos: u32) -> u64 {
        self.item_list
            .item(pos)
            .and_downcast::<glib::BoxedAnyObject>()
            .map_or(0, |boxed| history_item(&boxed).summary.seq)
    }

    pub fn set_query(&self, text: &str) {
        let query = Query::new(text, MATCH_MODE);
        let change = query.change_from(&self.query.borrow());
        self.query.replace(query);
        let change = match change {
            QueryChange::Same => return,
            QueryChange::Narrower => FilterChange::MoreStrict,
            QueryChange::Wider => FilterChange::LessStrict,
            QueryChange::Different => FilterChange::Different,
        };
        // Before the filter: the slice must already be small when the rows come back.
        if change != FilterChange::MoreStrict {
            self.stagger.widen(&self.list_view);
        }
        self.filter.changed(change);
        self.show_results();
    }

    pub fn connect_activate(&self, f: impl Fn(u64) + 'static) {
        let shown = self.selection.clone();
        self.list_view.connect_activate(move |_, pos| {
            if let Some(boxed) = shown.item(pos).and_downcast::<glib::BoxedAnyObject>() {
                f(history_item(&boxed).summary.id);
            }
        });
    }

    /// Moves the selection by `delta` rows, clamped to the shown ones.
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
        let boxed = self.selection.selected_item().and_downcast::<glib::BoxedAnyObject>()?;
        Some(history_item(&boxed).summary.id)
    }

    /// Selects the newest shown entry and updates the labels.
    fn show_results(&self) {
        self.update_labels();
        if self.filtered.n_items() > 0 {
            self.list_view.scroll_to(0, ListScrollFlags::SELECT, None);
        }
    }

    fn update_labels(&self) {
        // All matches, not only the rows the stagger has let in so far.
        let (shown, loaded) = (self.filtered.n_items(), self.item_list.n_items());
        let empty = shown == 0;
        self.list_window.set_visible(!empty);
        self.count_label.set_visible(!empty);
        self.empty_label.set_visible(empty);
        self.empty_label.set_label(if loaded == 0 { "No history yet" } else { "No matches" });
        if self.query.borrow().is_empty() {
            self.count_label.set_label(&format!("{loaded} items"));
        } else {
            self.count_label.set_label(&format!("{shown} of {loaded}"));
        }
    }
}

/// The `HistoryItem` in a ListStore object. `BoxedAnyObject::borrow` panics on another type, so
/// this is the only place that names it.
fn history_item(boxed: &glib::BoxedAnyObject) -> Ref<'_, HistoryItem> {
    boxed.borrow::<HistoryItem>()
}
