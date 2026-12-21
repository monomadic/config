# cpu-usage-widget

macOS menu bar CPU (and optionally GPU) load meter, in the same family as
`battery-widget` and `free-disk-space-widget`. Rust, talking to AppKit directly
via [objc2](https://github.com/madsmtm/objc2) — no wrapper library, no vendored
forks, no `.app` bundle. The dropdown is a real `NSMenu` assigned to the status
item, so macOS presents it natively and rebuilds it from the latest sample each
time it opens.

## Where the numbers come from

**CPU** — one `host_processor_info` / `PROCESSOR_CPU_LOAD_INFO` call every two
seconds, differenced against the previous sample. No `top`, no `ps`, so the
meter itself costs microseconds a tick. Utilization is a rate rather than a
reading, so the first tick after launch reports zero: that is the baseline being
primed.

**GPU** — the headline is *load*, not busy time. `Device Utilization %`, the
number Activity Monitor's GPU History plots, is the share of time the GPU was
doing anything at whatever clock it happened to be running: a GPU parked in
its lowest performance state reads 90% while drawing half a watt. So the time
spent in each performance state is weighted by that state's clock, as a share
of the top one — 90% busy at 338 MHz on a 1578 MHz part is 19%. Three sources,
none needing root, all undocumented:

- `libIOReport` (the private library `powermetrics` sits on): the `GPUPH`
  channel is residency per performance state, `GPU Energy` is cumulative
  joules. Both are differenced between ticks, which gives busy time, average
  clock and watts.
- `voltage-states9` on the power manager's device tree node: the frequency of
  each of those states.
- The accelerator's user-client entries in the IO registry: one per process
  with a GPU context, carrying its pid and accumulated GPU time.

Each degrades on its own. Without the residency channel, or with a frequency
table that does not line up with the states, load falls back to `Device
Utilization %`; without the energy channel there are no watts; without the
client entries the GPU process list is empty. These are rates, so the GPU is
sampled every tick whether or not it is showing, and the first tick after
launch has no reading. A tick costs a few milliseconds.

**Top processes** — the dropdown names the three of your processes that used
the most CPU over the last interval. Each tick reads every process's cumulative
user+system time with `proc_pidinfo` and differences it against the previous
tick, the way `top` does; that is a millisecond or two for a few hundred
processes, and only the winners have their names and icons resolved. Without
root only your own processes are readable — `top` and `ps` are setuid root,
which is how they see `kernel_task`, `WindowServer` and `coreaudiod` — so those
never appear here. Rolling what they use into a row of its own was tried and
dropped: it topped the list nearly always and said nothing you could act on.

The list can show the GPU instead. Each process's GPU time over the interval
is scaled by the same clock factor as the headline, so the rows add up to it;
the driver does not say which process ran at which clock, so all of them get
the interval's average. Unlike the CPU list this one covers every user's
processes, so `WindowServer` appears in it.

## The dropdown

The top of the menu is a dashboard drawn by two custom views (`dashboard.rs`),
designed in Figma first: the Mac's name, a **CPU** badge over its load as a big
number, one pill per core (red when a core is at 80% or more), and, when the
GPU is shown, a **GPU** badge and its load on the right over three pills —
load (red at 80% or more), then in grey the two factors behind it, busy time
and clock — and a caption with the power and clock, `0.5W @ 338MHz`. Below a
rule, **Top processes** has a small **CPU / GPU** switch in its heading (the
choice is remembered) and lists each process
with its app icon (from the `.app` bundle around its executable, via
`NSWorkspace`), a meter and its share in Activity Monitor's convention — 100%
is one core, the meter stops there, and the number keeps counting; a process
holding a whole core or more gets the hot colour. Hovering a row shows its executable's full path as a tooltip and swaps its
meter for two buttons: **Quit** asks the app to quit (its own quit for an
app, `SIGTERM` for anything else) and **Kill** forces it (`SIGKILL`, or
AppKit's force-terminate for an app). Rows for processes you could not signal
— root's, in the GPU list — have no buttons. Under that, **Style** and
**Show** are native submenus whose rows also show the current choice, then
**Open Activity Monitor** and **Quit**.

Nothing in the dashboard is a fixed point size: every dimension is a ratio of
the menu font's size, and every colour is a system semantic or accent colour,
so it follows the system text size and light/dark appearance.

## Layout styles

Pick from the Style submenu.

| Style | Menu bar |
|---|---|
| Per-core Bars (default) | one vertical bar per core, height ∝ that core's load |
| Aggregate Bar | a single fill bar for overall utilization |
| Aggregate Bar and Text | the bar plus a percentage |
| Percentage Text | overall utilization as text only |

## Showing the GPU

The Show submenu picks which meters share the item: **CPU**, **GPU**, or **CPU
and GPU**. With both, every style stacks two rows in one image — CPU always on
top — and the two text layouts pick up a leading `C` / `G` so it is clear which
row is which.

Per-core Bars is the exception. There is no per-GPU-core load to draw: the
driver publishes the core count as static configuration (`num_cores` in
`GPUConfigurationVariable`), but every utilization figure it reports is
whole-device, and `powermetrics` has no per-core breakdown either. So the GPU
contributes three columns after a wider gap — load, then busy time and clock,
the same three as the dropdown's pills. Every other style shows load.

If the machine reports no accelerator, the GPU meter simply drops out and the
CPU keeps the item to itself; the dropdown says so.

## Sizing

There are no hardcoded point sizes. The font is whatever macOS reports as the
menu bar font, the canvas is the status bar's own thickness, and every bar, gap
and pad is a ratio of the font's metrics — change the system text size and the
widget follows. Everything drawn is a template image, so macOS tints it to
match the menu bar in light and dark appearance.

## Settings

Selections are saved as `key=value` lines to:

```text
~/.config/cpu-usage-widget/settings
```

The Go implementation kept a `settings.json` under
`~/Library/Application Support/cpu-usage-widget/`; that file is no longer read.

## Build

```bash
cargo build --release
```

To update the repo-managed startup binary:

```bash
cargo build --release && cp target/release/cpu-usage-widget ../../vendor/bin/cpu-usage-widget
```

## Run on login

From the dotfiles repo:

```bash
scripts/install/install-cpu-usage-widget.sh
```

This installs the repo-managed binary to `~/.local/bin/cpu-usage-widget`, writes
`~/Library/LaunchAgents/com.jayu.cpu-usage-widget.plist`, and starts it with
`launchctl`.
