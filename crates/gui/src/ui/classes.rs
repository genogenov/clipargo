// CSS classes - the public ones are documented in STYLING.md, a rename breaks user styles.

pub const WINDOW: &str = "clipleaf-window";
pub const CARD: &str = "clipleaf-card";
pub const HEADER: &str = "clipleaf-header";
pub const CONFIG_WARNING: &str = "clipleaf-config-warning";
pub const SEARCH: &str = "clipleaf-search";
pub const SEARCH_FIELD: &str = "clipleaf-search-field";
pub const CLEAR_BUTTON: &str = "clipleaf-clear-button";
pub const AUTO_PASTE_BUTTON: &str = "clipleaf-auto-paste-button";
pub const TOOLTIP: &str = "clipleaf-tooltip";
pub const MESSAGE: &str = "clipleaf-message";

pub const LIST: &str = "clipleaf-list";
pub const ITEM: &str = "clipleaf-item";
pub const ITEM_KIND_TEXT: &str = "clipleaf-item-kind-text";
pub const ITEM_KIND_IMAGE: &str = "clipleaf-item-kind-image";
pub const ITEM_KIND_FILE: &str = "clipleaf-item-kind-file";
pub const ITEM_KIND_OTHER: &str = "clipleaf-item-kind-other";
pub const ITEM_THUMBNAIL: &str = "clipleaf-item-thumbnail";
pub const ITEM_TEXT: &str = "clipleaf-item-text";
pub const ITEM_FOOTER: &str = "clipleaf-item-footer";
pub const ITEM_KIND_LABEL: &str = "clipleaf-item-kind-label";
pub const KIND_BUTTON: &str = "clipleaf-kind-button";
pub const KIND_DEFAULT_DOT: &str = "clipleaf-kind-default-dot";
pub const SLIDE_NEXT: &str = "clipleaf-slide-next";
pub const SLIDE_PREV: &str = "clipleaf-slide-prev";
pub const SLIDE_ALT: &str = "_clipleaf-slide-alt";
pub const ITEM_INFO: &str = "clipleaf-item-info";
pub const ITEM_TIME: &str = "clipleaf-item-time";
pub const ITEM_BUTTON: &str = "clipleaf-item-button";
pub const PIN_BUTTON: &str = "clipleaf-pin-button";
pub const DELETE_BUTTON: &str = "clipleaf-delete-button";

pub const FOOTER: &str = "clipleaf-footer";
pub const COUNT: &str = "clipleaf-count";
pub const PAGES: &str = "clipleaf-pages";
pub const PAGE_BUTTON: &str = "clipleaf-page-button";

pub const DIALOG_DIMMING: &str = "clipleaf-dialog-dimming";
pub const DIALOG: &str = "clipleaf-dialog";
pub const DIALOG_TEXT: &str = "clipleaf-dialog-text";
pub const DIALOG_BUTTONS: &str = "clipleaf-dialog-buttons";
pub const CANCEL_BUTTON: &str = "clipleaf-cancel-button";
pub const CONFIRM_BUTTON: &str = "clipleaf-confirm-button";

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
