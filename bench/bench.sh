#!/usr/bin/env bash
# Times clipleaf's copy and paste with hyperfine and prints a markdown table of medians and memory use,
# then measures its history service and popup.
set -uo pipefail

usage() {
  cat <<'EOF'
Usage: bench/bench.sh [--compositor sway|host] [--runs N] [--idle-secs N] [--shows N] [--skip-gui]

1. Times clipleaf-copy and clipleaf-paste with hyperfine, measures their memory
   and prints a markdown table of the medians. Each paste reads from a
   clipleaf-copy of the same data.
2. With the private sway only: starts clipleafd and the popup in a fresh sway and
   measures a 100 MiB paste from the history, how long the popup takes to open,
   the memory of both, and how often each wakes up while idle.
For stable numbers pin it to fast cores, e.g. `taskset -c 0-15 bench/bench.sh`.

  --compositor sway   a private headless sway (default; needs sway 1.11+)
  --compositor host   the running compositor, part 1 only. This overwrites the clipboard, and a
                      clipboard manager, if any, records every benchmark copy in its history
  --runs N            runs per case up to 1 MiB (default 100); 100 MiB cases use N/5, at least 5
  --idle-secs N       how long the idle history service and the hidden popup are watched (default 30)
  --shows N           how many times the popup is opened (default 20)
  --skip-gui          skip the popup (it needs the GTK 4 and gtk4-layer-shell development files to build)
EOF
}

compositor=sway
runs=100
idle_secs=30
shows=20
skip_gui=false
while (($#)); do
  case $1 in
    --compositor) compositor=${2:-}; shift 2 ;;
    --runs) runs=${2:-}; shift 2 ;;
    --idle-secs) idle_secs=${2:-}; shift 2 ;;
    --shows) shows=${2:-}; shift 2 ;;
    --skip-gui) skip_gui=true; shift ;;
    -h | --help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done
[[ $compositor == sway || $compositor == host ]] || { usage >&2; exit 2; }
for n in "$runs" "$idle_secs" "$shows"; do [[ $n =~ ^[0-9]+$ ]] && ((n > 0)) || { usage >&2; exit 2; }; done
big_runs=$((runs / 5 > 5 ? runs / 5 : 5))

# hint <tool>: what to install for it
hint() {
  case $1 in
    hyperfine) echo "hyperfine (Arch, Debian/Ubuntu, Fedora: hyperfine)" ;;
    cargo) echo "a Rust toolchain: https://rustup.rs (or Arch: rust, Debian/Ubuntu, Fedora: cargo)" ;;
    time) echo "GNU time (Arch, Debian/Ubuntu, Fedora: time)" ;;
    pgrep | pkill) echo "procps (Arch, Fedora: procps-ng, Debian/Ubuntu: procps)" ;;
    sway) echo "sway 1.11+ (Arch, Debian/Ubuntu, Fedora: sway), or run with --compositor host" ;;
  esac
}
missing=()
for tool in hyperfine cargo pgrep pkill; do
  command -v "$tool" > /dev/null || missing+=("$tool")
done
gnu_time=$(type -P time) || missing+=(time)
[[ $compositor == host ]] || command -v sway > /dev/null || missing+=(sway)
if ((${#missing[@]})); then
  echo "Missing tools, install them and run again:" >&2
  for tool in "${missing[@]}"; do echo "  $tool: $(hint "$tool")" >&2; done
  exit 1
fi

root=$(cd "$(dirname "$0")/.." && pwd)
cargo build --release --quiet --manifest-path "$root/Cargo.toml" || exit 1
C=$root/target/release/clipleaf-copy
P=$root/target/release/clipleaf-paste
D=$root/target/release/clipleafd
G=$root/target/release/clipleaf-default-gui
GC=$root/target/release/clipleaf-default-gui-ctl
if [[ $compositor == sway ]] && ! $skip_gui; then
  cargo build --release --quiet --manifest-path "$root/Cargo.toml" -p clipleaf-default-gui || {
    echo "Building the popup failed: it needs the GTK 4 (4.18+) and gtk4-layer-shell (1.0.4+) development files" >&2
    echo "(Arch: gtk4 gtk4-layer-shell, Debian/Ubuntu: libgtk-4-dev libgtk4-layer-shell-dev, Fedora: gtk4-devel gtk4-layer-shell-devel)," >&2
    echo "or run with --skip-gui" >&2
    exit 1
  }
fi

W=$(mktemp -d "${TMPDIR:-/tmp}/clipleaf-bench.XXXXXX")
compositor_pid=""
daemon_pid=""
gui_pid=""

# start_sway <name> [renderer]: a private headless sway with its own runtime dir; renderer empty = wlroots' default
start_sway() {
  local name=$1 renderer=${2:-}
  mkdir -m 700 "$W/$name"
  : > "$W/sway.conf"
  env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="$W/$name" \
    WLR_BACKENDS=headless ${renderer:+WLR_RENDERER=$renderer} WLR_LIBINPUT_NO_DEVICES=1 \
    sway -c "$W/sway.conf" > "$W/$name.log" 2>&1 &
  compositor_pid=$!
  local socket=""
  for _ in $(seq 100); do
    socket=$(find "$W/$name" -maxdepth 1 -type s -name 'wayland-*' -printf '%f\n' | head -1)
    [[ -n $socket ]] && break
    kill -0 "$compositor_pid" 2>/dev/null || break
    sleep 0.05
  done
  [[ -n $socket ]] || { echo "sway did not start:" >&2; tail -5 "$W/$name.log" >&2; exit 1; }
  export XDG_RUNTIME_DIR="$W/$name" WAYLAND_DISPLAY="$socket"
  unset DISPLAY
  # The socket file appears just before sway listens on it. Once it serves clients, a paste from the
  # empty clipboard answers "No offered MIME types".
  for _ in $(seq 50); do [[ $("$P" -l 2>&1) == *'No offered MIME types'* ]] && return; sleep 0.05; done
  echo "sway is not answering" >&2
  exit 1
}

start_host() {
  [[ -n ${WAYLAND_DISPLAY:-} ]] || { echo "WAYLAND_DISPLAY is not set" >&2; exit 1; }
  echo "warning: overwriting the clipboard; a clipboard manager, if any, will record every benchmark copy" >&2
}

stop() { [[ -n $1 ]] && kill "$1" 2>/dev/null && wait "$1" 2>/dev/null; }

cleanup() {
  stop "$gui_pid"
  stop "$daemon_pid"
  if [[ -n $compositor_pid ]]; then
    kill "$compositor_pid" 2>/dev/null
    wait "$compositor_pid" 2>/dev/null
  fi
  rm -rf "$W"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

if [[ $compositor == sway ]]; then start_sway run pixman; else start_host; fi

# Payloads, by size.
words="hello from the clipleaf bench"
printf '%s 1234567890' "$words" > "$W/40B"
text_bytes() { head -c "$1" /dev/urandom | base64 -w 0 | head -c "$1"; }
text_bytes 100 > "$W/100B"
text_bytes 1024 > "$W/1KiB"
text_bytes $((1024 * 1024)) > "$W/1MiB"
{ head -c $((100 * 1024 * 1024 - 1)) /dev/urandom; printf x; } > "$W/100MiB"
sizes=(40B 100B 1KiB 1MiB 100MiB)
label() { sed -E 's/^([0-9]+)/\1 /' <<< "$1"; } # 1KiB -> "1 KiB"
runs_for() { if [[ $1 == 100MiB ]]; then echo "$big_runs"; else echo "$runs"; fi; }

# measure <id> <runs> <hyperfine options and command>: medians end up in $W/<id>.csv
measure() {
  local id=$1 n=$2
  shift 2
  echo "  $id" >&2
  hyperfine -N --style none --warmup 3 --runs "$n" --export-csv "$W/$id.csv" "$@" > /dev/null 2> "$W/$id.err" ||
    { echo "hyperfine failed for $id:" >&2; tail -3 "$W/$id.err" >&2; exit 1; }
}

# By header name: hyperfine 1.x calls the column "median", 2.x "time_wall_clock_median" (column 4 became stddev).
median_ms() { awk -F, 'NR == 1 { for (i = 1; i <= NF; i++) if ($i == "median" || $i == "time_wall_clock_median") c = i } NR == 2 { if (!c) exit 1; printf "%.2f", $c * 1000 }' "$W/$1.csv"; }

median() { sort -n | awk '{ a[NR] = $1 } END { print a[int((NR + 1) / 2)] }'; }

# owner_kb: resident memory in KiB of the newest background clipleaf-copy process
owner_kb() {
  local pid
  sleep 0.1
  pid=$(pgrep -n -f "^$C( |$)")
  [[ -n $pid ]] || { echo "no background clipleaf-copy process found" >&2; exit 1; }
  awk '/^VmRSS:/ { print $2 }' "/proc/$pid/status"
}

# peak_kb <output> <command...>: median peak resident memory in KiB of 5 runs
peak_kb() {
  local out=$1
  shift
  for _ in 1 2 3 4 5; do "$gnu_time" -f %M -o "$W/peak" "$@" > "$out" && cat "$W/peak"; done | median
}

# measure_copy <id> <runs> <hyperfine options and command>: also records the background process's memory
measure_copy() {
  measure "$@"
  owner_kb > "$W/$1.mem"
}

# check_paste <expected file> <command...>
check_paste() {
  local expected=$1
  shift
  "$@" > "$W/out" && cmp -s "$W/out" "$expected" ||
    { echo "wrong paste: $* (expected $expected)" >&2; tail -3 "$W/owner.err" >&2; exit 1; }
}

echo "copy..." >&2
measure_copy copy-args "$runs" --prepare "sleep 0.05" "'$C' '$words'"
for size in "${sizes[@]}"; do
  pause=0.05
  [[ $size == 100MiB ]] && pause=0.1
  measure_copy "copy-$size" "$(runs_for "$size")" --prepare "sleep $pause" --input "$W/$size" "'$C'"
done

echo "paste..." >&2
for file in "${sizes[@]}"; do
  # The copy keeps serving in the background, so its stderr must not be the terminal: it reports the compositor exiting.
  "$C" < "$W/$file" 2>> "$W/owner.err"
  check_paste "$W/$file" "$P" -t text/plain
  measure "paste-$file" "$(runs_for "$file")" --output "$W/out" "'$P' -t text/plain"
  peak_kb "$W/out" "$P" -t text/plain > "$W/paste-$file.mem"
done

case $compositor in
  sway) where="headless $(sway --version | head -1)" ;;
  host) where="${XDG_CURRENT_DESKTOP:-the host compositor}" ;;
esac
cpu=$(awk -F': ' '/model name/ { print $2; exit }' /proc/cpuinfo)

mem_mib() { awk '{ printf "%.1f", $1 / 1024 }' "$W/$1.mem"; }
# row <case> <id> <command>
row() { printf '| %s<br>`%s` | %s ms | %s MiB |\n' "$1" "$3" "$(median_ms "$2")" "$(mem_mib "$2")"; }
echo
echo "| | Time | Memory |"
echo "| --- | ---: | ---: |"
row "Copy a ${#words} B text argument" copy-args 'clipleaf-copy <text>'
for size in "${sizes[@]}"; do
  row "Copy $(label "$size") from stdin" "copy-$size" clipleaf-copy
done
for size in "${sizes[@]}"; do
  row "Paste $(label "$size") to a file" "paste-$size" 'clipleaf-paste -t text/plain'
done
echo
echo "Median of $runs runs ($big_runs for 100 MiB) with $(hyperfine --version), $where, $cpu, Linux $(uname -r)."
echo "Memory is resident memory: for copies, of the background process that keeps the copy available; for pastes, the median peak of 5 runs."

# 2. The history service (clipleafd) and the popup. They need the private sway.
if [[ $compositor != sway ]]; then
  echo
  echo "The history service and the popup are only measured in the private sway (without --compositor host)."
  exit 0
fi

echo >&2
echo "history service..." >&2
stop "$compositor_pid"
compositor_pid=""
# A fresh sway with wlroots' default renderer, so the popup draws the way it does on a desktop.
start_sway run2
mkdir -m 700 "$W/state" "$W/config"
export XDG_STATE_HOME="$W/state" XDG_CONFIG_HOME="$W/config"
unset DBUS_SESSION_BUS_ADDRESS

# wait_for <command...>: retries it for up to 5 s
wait_for() { for _ in $(seq 100); do "$@" && return; sleep 0.05; done; return 1; }
rss_kb() { awk '/^VmRSS:/ { print $2 }' "/proc/$1/status"; }
# Private memory: resident memory that isn't a mapped file, so without the shared libraries (GTK, graphics drivers).
anon_kb() { awk '/^RssAnon:/ { print $2 }' "/proc/$1/status"; }
kib_mib() { awk -v k="$1" 'BEGIN { printf "%.1f", k / 1024 }'; }

"$D" > "$W/daemon.log" 2>&1 &
daemon_pid=$!
wait_for test -S "$XDG_RUNTIME_DIR/clipleaf/daemon.sock" ||
  { echo "clipleafd did not start:" >&2; tail -5 "$W/daemon.log" >&2; exit 1; }

# A history in use: 100 text entries of about 100 B.
for i in $(seq 100); do "$C" "entry $i: $(text_bytes 90)" 2>> "$W/owner.err"; sleep 0.02; done
sleep 1

# Idle: every wakeup of one of its threads is a context switch.
# idle <pid>: prints "<wakeups>, <CPU time> ms" over --idle-secs
switches() { cat /proc/"$1"/task/*/status | awk '/ctxt_switches:/ { s += $2 } END { print s }'; }
cpu_ticks() { awk '{ print $14 + $15 }' "/proc/$1/stat"; }
idle() {
  local s0 t0
  s0=$(switches "$1")
  t0=$(cpu_ticks "$1")
  sleep "$idle_secs"
  echo "$(($(switches "$1") - s0)), $((($(cpu_ticks "$1") - t0) * 1000 / $(getconf CLK_TCK))) ms"
}
echo "  idle for $idle_secs s" >&2
daemon_idle=$(idle "$daemon_pid")
daemon_rss_100=$(rss_kb "$daemon_pid")
daemon_anon_100=$(anon_kb "$daemon_pid")

# 100 MiB from the history: copied, stored by clipleafd, then the copy exits and clipleafd takes the clipboard over.
echo "  100 MiB from the history" >&2
"$C" < "$W/100MiB" 2>> "$W/owner.err"
big=$(stat -c %s "$W/100MiB")
stored() { find "$W/state/clipleaf/payloads" -type f -size "${big}c" 2> /dev/null | grep -q .; }
wait_for stored || wait_for stored ||
  { echo "clipleafd did not store the 100 MiB copy:" >&2; tail -5 "$W/daemon.log" >&2; exit 1; }
sleep 0.5
pkill -n -f "^$C( |\$)"
owned() { "$P" -l 2> /dev/null | grep -q '^x-clipleaf/'; }
wait_for owned || { echo "clipleafd did not take the clipboard over:" >&2; tail -5 "$W/daemon.log" >&2; exit 1; }
check_paste "$W/100MiB" "$P" -t text/plain
measure history-100MiB "$big_runs" --output "$W/out" "'$P' -t text/plain"
daemon_rss_big=$(rss_kb "$daemon_pid")
daemon_anon_big=$(anon_kb "$daemon_pid")

if ! $skip_gui; then
  echo "popup..." >&2
  mkdir "$W/config/clipleaf-default-gui"
  # Centered: at the pointer it first asks the compositor where the pointer is, and a headless sway has none.
  printf 'position = "center"\n' > "$W/config/clipleaf-default-gui/config.toml"
  WAYLAND_DEBUG=1 "$G" > "$W/gui.log" 2> "$W/gui.wl" &
  gui_pid=$!
  wait_for test -S "$XDG_RUNTIME_DIR/clipleaf-default-gui/gui.sock" ||
    { echo "the popup did not start:" >&2; grep -v '^\[' "$W/gui.wl" | tail -5 >&2; exit 1; }
  sleep 2 # it draws itself once at startup, hidden
  for _ in $(seq "$shows"); do
    date -u +%T.%6N >> "$W/shows"
    "$GC" show
    sleep 0.5
    "$GC" hide
    sleep 0.3
  done
  sleep 1 # past the hide transitions
  echo "  popup hidden, idle for $idle_secs s" >&2
  gui_idle=$(idle "$gui_pid")
  gui_rss=$(rss_kb "$gui_pid")
  gui_anon=$(anon_kb "$gui_pid")
  # Per show: from the command to the first frame the popup hands to the compositor, that is a buffer attached to
  # a surface and that surface committed, timed by libwayland's WAYLAND_DEBUG log (UTC time of day, microseconds).
  awk '
    function secs(s) { split(s, a, ":"); return a[1] * 3600 + a[2] * 60 + a[3] }
    FNR == NR { start[++n] = secs($1); next }
    match($0, /-> wl_surface#[0-9]+\.attach\(wl_buffer#/) { split(substr($0, RSTART + 3), p, "."); surface = p[1]; next }
    surface != "" && index($0, "-> " surface ".commit()") { frame[++m] = secs(substr($1, 2, 15)); surface = "" }
    END {
      j = 1
      for (i = 1; i <= n; i++) {
        while (j <= m && frame[j] < start[i]) j++
        if (j <= m) printf "%.2f\n", (frame[j] - start[i]) * 1000
      }
    }' "$W/shows" "$W/gui.wl" > "$W/show.ms"
  [[ $(wc -l < "$W/show.ms") -eq $shows ]] ||
    { echo "found $(wc -l < "$W/show.ms") of $shows popup frames in the Wayland log ($W/gui.wl)" >&2; exit 1; }
  show_median=$(median < "$W/show.ms")
  show_max=$(sort -n "$W/show.ms" | tail -1)
fi

echo
echo "| History service and popup | |"
echo "| --- | ---: |"
echo "| Paste 100 MiB from the history to a file<br>\`clipleaf-paste -t text/plain\` | $(median_ms history-100MiB) ms |"
$skip_gui ||
  echo "| Open the popup: from \`clipleaf-default-gui-ctl show\` to its first frame (median, slowest of $shows) | $show_median ms ($show_max ms) |"
echo "| Memory of the history service with 100 entries: private (resident) | $(kib_mib "$daemon_anon_100") MiB ($(kib_mib "$daemon_rss_100") MiB) |"
echo "| Memory of the history service after serving 100 MiB: private (resident) | $(kib_mib "$daemon_anon_big") MiB ($(kib_mib "$daemon_rss_big") MiB) |"
$skip_gui || echo "| Memory of the popup while hidden: private (resident) | $(kib_mib "$gui_anon") MiB ($(kib_mib "$gui_rss") MiB) |"
echo "| The idle history service over $idle_secs s: wakeups, CPU time | $daemon_idle |"
$skip_gui || echo "| The hidden popup over $idle_secs s: wakeups, CPU time | $gui_idle |"
echo
echo "Median of $big_runs runs for the pastes, in a fresh headless $(sway --version | head -1) with its default renderer, $cpu, Linux $(uname -r)."
$skip_gui || echo "The popup opens centered (a headless sway has no pointer); WAYLAND_DEBUG is on to timestamp its frames."
echo "Private memory is resident memory that isn't a mapped file; resident memory also counts the shared libraries, which for the popup are GTK and the graphics drivers."
