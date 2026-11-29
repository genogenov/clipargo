use std::{cell::Cell, rc::Rc};

use gtk4::prelude::{BoxExt, ButtonExt, WidgetExt};

use crate::ui::classes;

// page buttons shown at once - « and » jump a whole block
const BLOCK: u32 = 5;

pub struct Paginator {
    // a row of its own, kept while the whole history has more than one page - a search hiding the
    // buttons doesn't move the list
    pub row: gtk4::Box,
    root: gtk4::Box,
    prev_block: gtk4::Button,
    next_block: gtk4::Button,
    numbers: Vec<gtk4::Button>,
    current: Rc<Cell<u32>>,
    // what the buttons show now: (current, count, available)
    shown: Cell<Option<(u32, u32, u32)>>,
}

impl Paginator {
    pub fn new() -> Self {
        let root = gtk4::Box::builder()
            .css_classes([classes::PAGES])
            .halign(gtk4::Align::Center)
            .visible(false)
            .build();
        let prev_block = create_page_button("«");
        root.append(&prev_block);
        let numbers: Vec<_> = (0..BLOCK).map(|_| create_page_button("")).collect();
        for b in &numbers {
            root.append(b);
        }
        let next_block = create_page_button("»");
        root.append(&next_block);
        let row = gtk4::Box::builder().visible(false).build();
        row.append(&root);

        Self {
            row,
            root,
            prev_block,
            next_block,
            numbers,
            current: Rc::default(),
            shown: Cell::new(None),
        }
    }

    pub fn connect_select(&self, on_select: impl Fn(u32) + 'static) {
        let rc_on_select = Rc::new(on_select);
        let (current_page, select_fn) = (self.current.clone(), rc_on_select.clone());
        self.prev_block
            .connect_clicked(move |_| select_fn((current_page.get() / BLOCK).saturating_sub(1) * BLOCK));
        for (i, b) in (0..).zip(&self.numbers) {
            let (current_page, select_fn) = (self.current.clone(), rc_on_select.clone());
            b.connect_clicked(move |_| select_fn(current_page.get() / BLOCK * BLOCK + i));
        }
        let current_page = self.current.clone();
        self.next_block
            .connect_clicked(move |_| rc_on_select((current_page.get() / BLOCK + 1) * BLOCK));
    }

    /// Holds the row at the buttons' height, shown or not. The theme decides that height: measured
    /// once `parent` is styled. A button, not the row - a hidden widget measures 0.
    pub fn reserve_height(&self, parent: &gtk4::Box) {
        let (button, row) = (self.prev_block.clone(), self.row.clone());
        parent.connect_realize(move |_| {
            let (_, height, _, _) = button.measure(gtk4::Orientation::Vertical, -1);
            row.set_size_request(-1, height);
        });
    }

    pub fn set_row_visible(&self, visible: bool) {
        self.row.set_visible(visible);
    }

    pub fn update(&self, current: u32, count: u32, available: u32) {
        if self.shown.replace(Some((current, count, available))) == Some((current, count, available)) {
            return;
        }
        self.current.set(current);
        self.root.set_visible(count > 1);
        let first = current / BLOCK * BLOCK;
        for (p, b) in (first..).zip(&self.numbers) {
            b.set_visible(p < count);
            b.set_label(&(p + 1).to_string());
            b.set_sensitive(p < available);
            if p == current {
                b.add_css_class(classes::CURRENT);
            } else {
                b.remove_css_class(classes::CURRENT);
            }
        }
        self.prev_block.set_sensitive(first > 0);
        self.next_block.set_sensitive(first + BLOCK < available);
    }
}

fn create_page_button(label: &str) -> gtk4::Button {
    // the search entry keeps the keyboard focus, even on a click
    gtk4::Button::builder()
        .label(label)
        .can_focus(false)
        .focus_on_click(false)
        .css_classes([classes::PAGE_BUTTON, classes::FLAT])
        .build()
}
