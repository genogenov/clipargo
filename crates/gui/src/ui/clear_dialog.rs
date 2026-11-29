use gtk4::prelude::{BoxExt, ButtonExt, WidgetExt};

pub struct ClearDialog {
    pub root: gtk4::Box,
    cancel: gtk4::Button,
    clear: gtk4::Button,
}

impl ClearDialog {
    pub fn new() -> Self {
        let text = gtk4::Label::builder()
            .label("Clear the history?\nPinned entries stay.")
            .justify(gtk4::Justification::Center)
            .css_classes(["clipleaf-clear-dialog-text"])
            .build();
        let cancel = gtk4::Button::builder().label("Cancel").hexpand(true).build();
        let clear = gtk4::Button::builder()
            .label("Clear")
            .hexpand(true)
            .css_classes(["destructive-action"])
            .build();
        let buttons = gtk4::Box::builder()
            .homogeneous(true)
            .css_classes(["clipleaf-clear-dialog-buttons"])
            .build();
        buttons.append(&cancel);
        buttons.append(&clear);

        let dialog = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .vexpand(true)
            .css_classes(["clipleaf-clear-dialog"])
            .build();
        dialog.append(&text);
        dialog.append(&buttons);

        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["clipleaf-clear-backdrop"])
            .visible(false)
            .build();
        root.append(&dialog);

        Self { root, cancel, clear }
    }

    pub fn connect_clear(&self, f: impl Fn() + 'static) {
        self.clear.connect_clicked(move |_| f());
    }

    pub fn connect_cancel(&self, f: impl Fn() + 'static) {
        self.cancel.connect_clicked(move |_| f());
    }

    pub fn open(&self) {
        self.root.set_visible(true);
        self.cancel.grab_focus();
    }

    pub fn close(&self) {
        self.root.set_visible(false);
    }

    pub fn is_open(&self) -> bool {
        self.root.is_visible()
    }
}
