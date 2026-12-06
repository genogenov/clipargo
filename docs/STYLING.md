# Styling the popup

The popup, `clipleaf-default-gui`, is plain GTK 4, styled with GTK CSS. Put your rules in `style.css` next to the popup's `config.toml`: the first of `$XDG_CONFIG_HOME/clipleaf-default-gui/style.css`, `~/.config/clipleaf-default-gui/style.css` and `/etc/xdg/clipleaf-default-gui/style.css` (or the other `$XDG_CONFIG_DIRS`) that exists. Restart the popup (`clipleaf-default-gui-ctl quit`) to apply them. Parse errors are logged with the line and column.

## How it layers

- Your file is loaded on top of the built-in style ([assets/default.css](../crates/gui/assets/default.css)). Your rules always win over the built-in ones, whatever their specificity.
- When you change a property, restyle its states too. Your `.clipleaf-item-button { color: gray; }` also wins over the built-in hover colors of the pin and delete buttons, so add `:hover` rules of your own.
- Properties neither file sets come from your GTK theme. `~/.config/gtk-4.0/gtk.css` has the same priority as your `style.css`, so its rules also override the built-in style. For a clean slate, start with `.clipleaf-window * { all: unset; }`: then every property is yours.
- Every clipleaf class starts with `clipleaf-`, so a GTK theme can't restyle it by accident.

## Recolor

The built-in style takes all its colors from these variables:

| Variable | Default | Used for |
| --- | --- | --- |
| `--clipleaf-bg-color` | `#f6f8fa` | card background, text on the confirm button |
| `--clipleaf-fg-color` | `#1f2329` | text; borders, hover and the scrollbar as a transparent tint |
| `--clipleaf-dim-fg-color` | `#565f6b` | item info and time, count, icons, page buttons |
| `--clipleaf-faint-fg-color` | `#68717e` | messages, the search placeholder and icon |
| `--clipleaf-surface-color` | `#ffffff` | dialog, tooltips |
| `--clipleaf-accent-color` | `#0080ad` | pins, the selected item's outline, the active search border and cursor |
| `--clipleaf-selected-bg-color` | `alpha(#0670b8, 0.14)` | the selected item, the current page |
| `--clipleaf-destructive-color` | `#c62828` | delete and clear |
| `--clipleaf-warning-color` | `#9a6700` | the invalid-config banner |
| `--clipleaf-shadow-color` | `alpha(black, 0.18)` | the card's shadow |
| `--clipleaf-dimming-color` | `alpha(black, 0.3)` | the dimming under the dialog |

An example dark style is in [themes/dark.css](../crates/gui/themes/dark.css): copy it into your `style.css`, then add your own rules below it.

## The tree

```text
window.clipleaf-window                     full screen and transparent, a click on it closes the popup
╰── overlay
    ├── box.clipleaf-card                  the visible popup; :disabled while the dialog is open
    │   ├── box.clipleaf-header
    │   │   ╰── box.clipleaf-search
    │   │       ╰── entry.search.clipleaf-search-field   > image, text > placeholder
    │   ├── box.clipleaf-config-warning   > image, label   only while the config file is invalid
    │   ├── box                            the list area, hidden while not connected
    │   │   ├── scrolledwindow.clipleaf-list
    │   │   │   ├── listview
    │   │   │   │   ╰── row                one per item; :hover, :selected
    │   │   │   │       ╰── box.clipleaf-item.clipleaf-item-kind-(text|image|file|other)
    │   │   │   │           ├── picture.clipleaf-item-thumbnail       image items
    │   │   │   │           ├── label.clipleaf-item-text              all other items
    │   │   │   │           ╰── box.clipleaf-item-footer
    │   │   │   │               ├── button.clipleaf-kind-button > box   type_switcher only, items with more than one kind; the next restore kind on click
    │   │   │   │               │   ├── label.clipleaf-kind-default-dot  "●" on the default (every type), else "○"
    │   │   │   │               │   ╰── label                           "○●": one dot per kind, the shown one filled; the default type's kind last
    │   │   │   │               ├── label.clipleaf-item-kind-label    type_switcher only: "Text", "Image", the kind shown
    │   │   │   │               ├── label.clipleaf-item-info          "Text · 1.2 KB"; "1.2 KB" with type_switcher (the kind label names it)
    │   │   │   │               ├── label.clipleaf-item-time          " · 5 minutes ago", the exact time on hover
    │   │   │   │               ├── button.clipleaf-item-button.clipleaf-pin-button > image
    │   │   │   │               ╰── button.clipleaf-item-button.clipleaf-delete-button > image
    │   │   │   ╰── scrollbar > range > trough > slider
    │   │   ├── label.clipleaf-message     "No history yet", "No matches"
    │   │   ╰── box.clipleaf-footer
    │   │       ├── box                    the page buttons' row, kept while the history has more than one page
    │   │       │   ╰── box.clipleaf-pages
    │   │       │       ╰── button.clipleaf-page-button
    │   │       ╰── box
    │   │           ├── label.clipleaf-count
    │   │           ╰── box
    │   │               ├── button.toggle.clipleaf-auto-paste-button > image   :checked while auto-paste is on
    │   │               ╰── button.clipleaf-clear-button > image
    │   ╰── label.clipleaf-message         shown instead of the list while not connected
    ╰── box.clipleaf-dialog-dimming        only while the dialog is open
        ╰── box.clipleaf-dialog
            ├── label.clipleaf-dialog-text
            ╰── box.clipleaf-dialog-buttons
                ├── button.clipleaf-cancel-button
                ╰── button.clipleaf-confirm-button

tooltip > box > label.clipleaf-tooltip     every tooltip, in a window of its own
```

Unclassed container nodes are simplified in the tree: select by class, not by the path.

An item is one history entry. Its kind class says what it shows: `text` (also HTML, Markdown and passwords), `image`, `file` (a list of files) or `other`. An item with more than one kind (a browser image copy is an image and HTML) switches between them with ← → or its kind button (with `type_switcher`): the kind label and the preview (`.clipleaf-item-text`, `.clipleaf-item-thumbnail`) get `.clipleaf-slide-next` or `.clipleaf-slide-prev` for the slide-in animation, which a theme can restyle or turn off with `animation: none`.

The search field has no frame until you type or click it: then it gets the accent border, which fades in. Style the field itself; `:focus-within` is always on while the popup is open, so it tells nothing.

## States

| State | On | When |
| --- | --- | --- |
| `:hover`, `:selected` | `row` | the pointer is over it; it's the selected item |
| `:hover`, `:active` | any button | the pointer is over it; it's pressed |
| `:disabled` | `.clipleaf-card` and everything in it | the Clear dialog is open |
| `:disabled` | `.clipleaf-page-button` | that page isn't loaded yet; « and »: no earlier or later pages |
| `:checked` | `.clipleaf-auto-paste-button` | auto-paste is on |
| `:first-child`, `:last-child` | `.clipleaf-page-button` | the « and » buttons |
| `.pinned` | `.clipleaf-item` | the entry is pinned |
| `.pending` | `.clipleaf-item-thumbnail` | the thumbnail is still being made |
| `.unavailable` | `.clipleaf-item-thumbnail` | there is no thumbnail for this image |
| `.current` | `.clipleaf-page-button` | the page shown |

State classes are always written on a clipleaf class: `.clipleaf-item.pinned`, never `.pinned` alone.

## Rules of thumb

- Classes starting with `_` are internal and may change.
- `row`, `listview`, `scrollbar`, `entry > text` and `tooltip` are GTK 4's own documented nodes.
- GTK CSS has no `:has()`, so a part can't style the item around it. Style down from the item: `.clipleaf-item.pinned .clipleaf-pin-button`.
- `GTK_DEBUG=interactive clipleaf-default-gui` opens the GTK Inspector, which shows every node and class.

## Examples

```css
/* compact items, a stronger selection, the desktop dimmed behind the popup */
.clipleaf-item { padding: 3px 8px; }
.clipleaf-item-info { font-size: 0.8em; }
.clipleaf-list row:selected { background-color: alpha(var(--clipleaf-accent-color), 0.25); }
.clipleaf-window { background-color: alpha(black, 0.3); }
```

```css
/* by state and kind */
.clipleaf-item.pinned { box-shadow: inset 3px 0 0 var(--clipleaf-accent-color); }
.clipleaf-item-kind-image { padding: 2px; }
.clipleaf-item-kind-file .clipleaf-item-text { font-family: monospace; }
```
