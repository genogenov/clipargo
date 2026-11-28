#!/usr/bin/env bash
# Runs the GUI's GTK unit tests (ui::item_list) against a private headless sway: its own
# XDG_RUNTIME_DIR and WAYLAND_DISPLAY, never the desktop session. CLIPLEAF_GTK_TEST_DISPLAY=1
# makes a test fail, not skip, when GTK can't initialize.
#
#   crates/gui/tests/common/gtk-tests.sh [extra cargo test args...]
#
# Needs sway. Extra arguments go to `cargo test` (e.g. --release).
set -euo pipefail

repo=$(cd "$(dirname "$0")/../../../.." && pwd)
# Short: the Wayland socket path must fit in sun_path.
work=$(mktemp -d /tmp/cl-gtk.XXXXXX)
mkdir -m 700 "$work/run"
: > "$work/sway.conf"

env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="$work/run" WLR_BACKENDS=headless \
    WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 sway -c "$work/sway.conf" > "$work/sway.log" 2>&1 &
sway_pid=$!
cleanup() {
    kill "$sway_pid" 2>/dev/null || true
    wait "$sway_pid" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT

socket=
for _ in $(seq 1 500); do
    socket=$(find "$work/run" -maxdepth 1 -name 'wayland-*' ! -name '*.lock' -printf '%f\n' 2>/dev/null | head -n 1)
    [ -n "$socket" ] && break
    kill -0 "$sway_pid" 2>/dev/null || { cat "$work/sway.log" >&2; echo "sway exited" >&2; exit 1; }
    sleep 0.01
done
[ -n "$socket" ] || { cat "$work/sway.log" >&2; echo "no sway socket" >&2; exit 1; }

cd "$repo"
env -u DISPLAY XDG_RUNTIME_DIR="$work/run" WAYLAND_DISPLAY="$socket" GDK_BACKEND=wayland \
    GSK_RENDERER=cairo CLIPLEAF_GTK_TEST_DISPLAY=1 \
    cargo test -p clipleaf-default-gui --bin clipleaf-default-gui "$@" -- ui::item_list
