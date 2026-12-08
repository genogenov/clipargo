use clipargo_core::{config_paths, log_debug, log_error};
use gtk4::gdk;

/// User stylesheet, relative to a config dir.
const USER_CSS: &str = "clipargo-default-gui/style.css";

/// Built-in CSS at APPLICATION priority, then the user's `style.css` (if it exists) at USER priority,
/// so any user rule wins over ours. Call from `startup` (needs an initialised display).
pub fn load(display: &gdk::Display) {
    add_provider(display, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION, |css| {
        css.load_from_string(include_str!("../assets/default.css"));
    });

    let Some((path, _)) = config_paths::get_best_config_file(USER_CSS) else {
        log_debug!("No user CSS found");
        return;
    };
    log_debug!("Loading user CSS from {}", path.display());
    add_provider(display, gtk4::STYLE_PROVIDER_PRIORITY_USER, |css| css.load_from_path(&path));
}

fn add_provider(display: &gdk::Display, priority: u32, load: impl FnOnce(&gtk4::CssProvider)) {
    let css = gtk4::CssProvider::new();
    // Before loading: a typo becomes a log line with file:line:col instead of a silently ignored rule.
    css.connect_parsing_error(|_, section, err| log_error!("CSS {}: {}", section.to_str(), err));
    load(&css);
    gtk4::style_context_add_provider_for_display(display, &css, priority);
}
