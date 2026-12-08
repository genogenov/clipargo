# Benchmarks

| Command-line paste | Open the popup | Idle CPU | History service memory |
| :---: | :---: | :---: | :---: |
| **< 1 ms** | **~7 ms** | **0 wakeups** | **0.7 MiB** |

Everything below is measured with [`bench/bench.sh`](bench/bench.sh) in a private headless sway, so anyone can repeat it (see [Reproduce](#reproduce)). Command times are medians measured with [hyperfine](https://github.com/sharkdp/hyperfine); the popup's open time is taken from its Wayland messages (see below).

## Copy and paste

`clipargo-copy` and `clipargo-paste` are clipargo's command-line copy and paste tools; the history service and the popup aren't running in this part.

The 40 B payload is a fixed sentence, the 100 B to 1 MiB payloads are random base64 text, and the 100 MiB payload is random bytes. Copies of up to 128 KiB are kept in memory, and larger ones are written to a temporary file, so the 1 MiB and 100 MiB rows take the file path. Each paste reads from a `clipargo-copy` of the same data.

| | Time | Memory |
| --- | ---: | ---: |
| Copy a 29 B text argument<br>`clipargo-copy <text>` | 2.44 ms | 1.0 MiB |
| Copy 40 B from stdin<br>`clipargo-copy` | 2.40 ms | 0.9 MiB |
| Copy 100 B from stdin<br>`clipargo-copy` | 2.42 ms | 0.9 MiB |
| Copy 1 KiB from stdin<br>`clipargo-copy` | 2.38 ms | 0.9 MiB |
| Copy 1 MiB from stdin<br>`clipargo-copy` | 3.17 ms | 1.0 MiB |
| Copy 100 MiB from stdin<br>`clipargo-copy` | 28.77 ms | 0.9 MiB |
| Paste 40 B to a file<br>`clipargo-paste -t text/plain` | 0.96 ms | 2.0 MiB |
| Paste 100 B to a file<br>`clipargo-paste -t text/plain` | 0.70 ms | 2.0 MiB |
| Paste 1 KiB to a file<br>`clipargo-paste -t text/plain` | 0.68 ms | 2.0 MiB |
| Paste 1 MiB to a file<br>`clipargo-paste -t text/plain` | 1.02 ms | 2.0 MiB |
| Paste 100 MiB to a file<br>`clipargo-paste -t text/plain` | 19.64 ms | 2.0 MiB |

A copy's time is until the command returns; the copy then keeps the data available from a small background process, whose resident memory is the copy's Memory column. A paste's memory is the median peak resident memory of 5 runs.

## History service and popup

The history service `clipargod` holds 100 text entries. The history paste is served by the service after the original copy has exited.

| | |
| --- | ---: |
| Paste 100 MiB from the history to a file<br>`clipargo-paste -t text/plain` | 20.23 ms |
| Open the popup: from `clipargo-default-gui-ctl show` to its first frame (median, slowest of 20) | 7.38 ms (27.13 ms) |
| Memory of the history service with 100 entries: private (resident) | 0.7 MiB (4.4 MiB) |
| Memory of the history service after serving 100 MiB: private (resident) | 0.7 MiB (4.4 MiB) |
| Memory of the popup while hidden: private (resident) | 45.3 MiB (346.3 MiB) |
| The idle history service over 30 s: wakeups, CPU time | 0, 0 ms |
| The hidden popup over 30 s: wakeups, CPU time | 0, 0 ms |

- **Wakeups** count every context switch of every thread of the process. When nothing happens, both sleep in the kernel: no timers, no polling.
- **Private memory** is resident memory that isn't a mapped file. Resident memory also counts shared libraries, which every program using them shares; for the popup that is mostly GTK and the graphics driver.
- **The popup's first frame** is timed from the Wayland messages it sends, so it is when the frame is handed to the compositor. The popup opens centered here, because a headless sway has no pointer.

## Setup

- **Runs:** 100 per case, 20 for 100 MiB. 20 popup opens.
- **Machine:** Intel Core i9-14900HX, pinned to its performance cores. Linux 7.3.6, sway 1.12, hyperfine 2.0.0.
- **Compositors:** copy and paste use sway's software renderer; the history service and popup get a fresh sway with its default renderer, so the popup draws the way it does on a desktop.

## Reproduce

```sh
bench/bench.sh                  # on hybrid CPUs, pin it to the performance cores (lscpu --extended lists them),
                                # e.g. taskset -c 0-15 bench/bench.sh on the machine above
```

It needs sway 1.11+, hyperfine, GNU time, procps and a Rust toolchain, and lists anything missing with the package to install. The popup also needs the GTK 4 and gtk4-layer-shell development files; `--skip-gui` skips it. `bench/bench.sh --help` lists the options.
