# Command-line tools

`clipleaf-copy` and `clipleaf-paste` work on their own: they don't need the history service (`clipleafd`) or the popup, and work the same when those run.

## `clipleaf-copy [options] [<text>...]`

Puts text or any data on the clipboard or the primary (middle-click) selection. It returns immediately while a background process keeps the data available, so other apps, Wayland and X11 alike, can paste it until something else is copied.

| Option | Meaning |
| --- | --- |
| `<text>...` | Copy the arguments, joined with spaces. Without arguments, stdin is copied. |
| `-t`, `--type <mime>` | Offer the data under this MIME type (default: the usual text types). |
| `-p`, `--primary` | Set the primary (middle-click) selection instead of the clipboard. |
| `-f`, `--foreground` | Keep serving in the foreground instead of returning right away. |
| `--temp-dir <dir>` | Where stdin over 128 KiB is kept (default: `$TMPDIR`, then `/tmp`). |
| `--` | Treat everything after it as text, even if it looks like an option. |
| `-h`, `--help` | Show help. |
| `-V`, `--version` | Show the version. |

## `clipleaf-paste [options]`

Writes the clipboard or the primary selection to stdout.

| Option | Meaning |
| --- | --- |
| `-t`, `--type <mime>` | Paste exactly this MIME type. If it isn't offered, the error lists what is. |
| `-p`, `--primary` | Paste the primary selection instead of the clipboard. |
| `-l`, `--list-types` | List the offered MIME types instead of pasting. |
| `-n`, `--no-newline` | Never add a trailing newline. By default one is added only when printing text to a terminal. |
| `-h`, `--help` | Show help. |
| `-V`, `--version` | Show the version. |

Without `--type`, `paste` picks the best text type (`text/plain;charset=utf-8` first), then other text such as HTML, then a file list, then an image, and otherwise the first offered type.

## Examples

```sh
# copy an argument
clipleaf-copy "hello world"

# or copy piped input
cat file.txt | clipleaf-copy

# copy an image under its MIME type
clipleaf-copy -t image/png < screenshot.png

# copy to the primary selection (middle-click paste)
clipleaf-copy -p "hello"

# stay in the foreground and serve until something else is copied (Ctrl+C clears the clipboard)
clipleaf-copy -f "hello"

# keep large input on disk instead of /tmp (often RAM-backed)
clipleaf-copy --temp-dir ~/.cache < big.iso

# copy text that would otherwise be read as a flag
clipleaf-copy -- "--primary"

# paste to stdout
clipleaf-paste

# list the offered types, then paste one of them
clipleaf-paste -l
clipleaf-paste -t image/png > shot.png

# paste the primary selection without a trailing newline
clipleaf-paste -p -n
```

On Wayland the owner of the clipboard has to serve the data itself, which is why `copy` leaves a background process running until something else is copied.

For debug output, set `CLIPLEAF_LOG=debug`, for example `CLIPLEAF_LOG=debug clipleaf-copy -f hello`. With `-f`, the serving process keeps its stderr.
