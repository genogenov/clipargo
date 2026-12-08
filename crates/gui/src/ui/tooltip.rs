use gtk4::prelude::{IsA, WidgetExt};

use crate::ui::classes;

// our label instead of GTK's default one, so every tooltip is styled by `clipargo-tooltip`
pub fn set(widget: &impl IsA<gtk4::Widget>, text: &str) -> gtk4::Label {
    let label = gtk4::Label::builder().label(text).css_classes([classes::TOOLTIP]).build();
    let l = label.clone();
    widget.set_has_tooltip(true);
    widget.connect_query_tooltip(move |_, _x, _y, _keyboard, tooltip| {
        tooltip.set_custom(Some(&l));
        true // true = show the tooltip
    });
    label
}

// the text is made on hover - `text` gives None for no tooltip
pub fn set_lazy(widget: &impl IsA<gtk4::Widget>, text: impl Fn() -> Option<String> + 'static) {
    let label = gtk4::Label::builder().css_classes([classes::TOOLTIP]).build();
    widget.set_has_tooltip(true);
    widget.connect_query_tooltip(move |_, _x, _y, _keyboard, tooltip| {
        let Some(text) = text() else {
            return false;
        };
        label.set_label(&text);
        tooltip.set_custom(Some(&label));
        true
    });
}
