// CSS classes - the public ones are documented in STYLING.md, a rename breaks user styles.

pub const WINDOW: &str = "clipargo-window";
pub const CARD: &str = "clipargo-card";
pub const HEADER: &str = "clipargo-header";
pub const CONFIG_WARNING: &str = "clipargo-config-warning";
pub const SEARCH: &str = "clipargo-search";
pub const SEARCH_FIELD: &str = "clipargo-search-field";
pub const CLEAR_BUTTON: &str = "clipargo-clear-button";
pub const AUTO_PASTE_BUTTON: &str = "clipargo-auto-paste-button";
pub const TOOLTIP: &str = "clipargo-tooltip";
pub const MESSAGE: &str = "clipargo-message";

pub const LIST: &str = "clipargo-list";
pub const ITEM: &str = "clipargo-item";
pub const ITEM_KIND_TEXT: &str = "clipargo-item-kind-text";
pub const ITEM_KIND_IMAGE: &str = "clipargo-item-kind-image";
pub const ITEM_KIND_FILE: &str = "clipargo-item-kind-file";
pub const ITEM_KIND_OTHER: &str = "clipargo-item-kind-other";
pub const ITEM_THUMBNAIL: &str = "clipargo-item-thumbnail";
pub const ITEM_TEXT: &str = "clipargo-item-text";
pub const ITEM_FOOTER: &str = "clipargo-item-footer";
pub const ITEM_KIND_LABEL: &str = "clipargo-item-kind-label";
pub const KIND_BUTTON: &str = "clipargo-kind-button";
pub const KIND_DEFAULT_DOT: &str = "clipargo-kind-default-dot";
pub const SLIDE_NEXT: &str = "clipargo-slide-next";
pub const SLIDE_PREV: &str = "clipargo-slide-prev";
pub const SLIDE_ALT: &str = "_clipargo-slide-alt";
pub const ITEM_INFO: &str = "clipargo-item-info";
pub const ITEM_TIME: &str = "clipargo-item-time";
pub const ITEM_BUTTON: &str = "clipargo-item-button";
pub const PIN_BUTTON: &str = "clipargo-pin-button";
pub const DELETE_BUTTON: &str = "clipargo-delete-button";

pub const FOOTER: &str = "clipargo-footer";
pub const COUNT: &str = "clipargo-count";
pub const PAGES: &str = "clipargo-pages";
pub const PAGE_BUTTON: &str = "clipargo-page-button";

pub const DIALOG_DIMMING: &str = "clipargo-dialog-dimming";
pub const DIALOG: &str = "clipargo-dialog";
pub const DIALOG_TEXT: &str = "clipargo-dialog-text";
pub const DIALOG_BUTTONS: &str = "clipargo-dialog-buttons";
pub const CANCEL_BUTTON: &str = "clipargo-cancel-button";
pub const CONFIRM_BUTTON: &str = "clipargo-confirm-button";

// states - always on one of the classes above
pub const PINNED: &str = "pinned";
pub const PENDING: &str = "pending";
pub const UNAVAILABLE: &str = "unavailable";
pub const CURRENT: &str = "current";
pub const CONNECTING: &str = "connecting";
pub const CONNECTED: &str = "connected";
pub const DISCONNECTED: &str = "disconnected";

// internal - not documented, may change
pub const STATUS: &str = "_status";
pub const IDLE: &str = "_idle";
pub const INSTANT: &str = "_instant";

// GTK's own - system themes style them
pub const FLAT: &str = "flat";
pub const IMAGE_BUTTON: &str = "image-button";
pub const DESTRUCTIVE_ACTION: &str = "destructive-action";
