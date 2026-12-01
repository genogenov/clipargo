use gtk4::gio;

// in order of preference - the first one the icon theme has is shown.
// the last one is a freedesktop icon naming spec name, which every full theme has.
pub const PIN: &[&str] = &[
    "view-pin-symbolic",
    "pin-symbolic",
    "starred-symbolic",
    "bookmark-new-symbolic",
    "bookmark-new",
];
pub const TRASH: &[&str] = &["user-trash-symbolic", "user-trash"];
pub const PASTE: &[&str] = &["edit-paste-symbolic", "edit-paste"];
pub const WARNING: &[&str] = &["dialog-warning-symbolic", "dialog-warning"];
// the freedesktop spec has no "clear all" icon - the trash is the fallback every full theme has
pub const CLEAR_ALL: &[&str] = &[
    "edit-clear-history-symbolic",
    "edit-clear-all-symbolic",
    "edit-clear-all",
    "user-trash-symbolic",
    "user-trash",
];

pub fn image(names: &[&str]) -> gtk4::Image {
    gtk4::Image::from_gicon(&gio::ThemedIcon::from_names(names))
}
