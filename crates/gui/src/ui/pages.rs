use std::cell::Cell;

use crate::ui::{classes, paginator::Paginator};

pub const PAGE_LEN: u32 = 100;

pub struct Pages {
    page: Cell<u32>,
    unfetched: Cell<u64>,
    pub paginator: Paginator,
    pub count_label: gtk4::Label,
}

impl Pages {
    pub fn new() -> Self {
        Self {
            page: Cell::new(0),
            unfetched: Cell::new(0),
            paginator: Paginator::new(),
            count_label: gtk4::Label::builder().css_classes([classes::COUNT]).build(),
        }
    }

    pub fn current(&self) -> u32 {
        self.page.get()
    }

    pub fn current_page_start_offset(&self) -> u32 {
        self.page.get() * PAGE_LEN
    }

    pub fn set_unfetched(&self, unfetched: u64) {
        self.unfetched.set(unfetched);
    }

    pub fn rewind(&self) {
        self.page.set(0);
    }

    pub fn go_to(&self, page: u32, shown: u32) -> bool {
        let page = page.min(available_pages(shown).saturating_sub(1));
        self.page.replace(page) != page
    }

    pub fn clamp(&self, shown: u32) -> bool {
        let last = available_pages(shown).saturating_sub(1);
        self.page.get() > last && self.go_to(last, shown)
    }

    pub fn update(&self, shown: u32, loaded: u32, searching: bool) {
        let total = shown as u64 + if searching { 0 } else { self.unfetched.get() };
        let count = total.div_ceil(PAGE_LEN as u64) as u32;
        let page = self.page.get();
        self.paginator.set_row_visible(loaded as u64 + self.unfetched.get() > PAGE_LEN as u64);
        self.paginator.update(page, count, available_pages(shown));

        let label = if count > 1 {
            let first = page * PAGE_LEN + 1;
            let last = (page * PAGE_LEN + PAGE_LEN).min(shown);
            format!(
                "{}-{} of {}",
                stringify_count(first as u64),
                stringify_count(last as u64),
                stringify_count(total)
            )
        } else if searching {
            format!("{shown} of {}", stringify_count(loaded as u64))
        } else {
            format!("{loaded} item{}", if loaded == 1 { "" } else { "s" })
        };
        self.count_label.set_label(&label);
    }
}

fn available_pages(shown: u32) -> u32 {
    shown.div_ceil(PAGE_LEN)
}

// 4213 -> "4,213"
fn stringify_count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
