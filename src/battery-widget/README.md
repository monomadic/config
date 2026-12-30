# battery-widget

macOS menu bar battery widget in the same family as `free-disk-space-widget`
and `system-uptime-widget`. Rust, talking to AppKit directly via
[objc2](https://github.com/madsmtm/objc2) — no wrapper library, no vendored
forks, no `.app` bundle requirement. The dropdown is a real `NSMenu` assigned
to the status item, so macOS presents it natively (instant, anchored to the
menu bar).

## Layout styles

Pick from the Style submenu; persisted to `~/.config/battery-widget/style`.

| Style | Menu bar |
|---|---|
| Text | `87%` |
| Icon and Text | Bolt and `87%` |
| Bar and Text | Bar then `87%` |
| Icon and Bar | Bolt then horizontal bar |
| Icon and Vertical Bar | Bolt then a vertical bar that fills from the bottom |
| Percentage and Bar | `87%` then bar |
| Bar | Bar only |
| Bar and Power | Bar and signed power |
| Smart Bar | Bolt, bar and signed power (default) |
| Smart Bar and Timer | Smart bar with a time estimate when available |
| Icon and Power | Bolt beside percentage and signed power on two lines |

The bolt is grey when discharging or idle and yellow while actively charging.
At **8% or lower**, a red percentage replaces the bolt even while charging.
Styles that already show a percentage display it once. Horizontal bars measure
24 × 6 points and the vertical bar measures 6 × 16 points. Both turn red at
the same threshold. Above it, Smart Bar uses yellow for the bar and wattage
in Low Power Mode.

Menu bar power readings use `+42w` for charging and `−8.4w` for discharging.
Idle and zero readings have no sign. The Style submenu previews use the
same readings and rendering as the menu bar.

## Battery menu

The first line shows the direction and rate, such as `Charging at 18w` or
`Discharging at 40w`. When macOS provides an estimate, the next line reads
`0:20 until full` or `0:20 until empty`. Hover over the widget for the exact
charge percentage, battery health and cycle count.

## Data sources

- `pmset -g batt` — percent, charge state, time estimate
- `ioreg -rn AppleSmartBattery` — amperage/voltage (power draw), cycle count,
  health (NominalChargeCapacity ÷ DesignCapacity)
- `pmset -g` — Low Power Mode state; toggling it runs `pmset -a lowpowermode`
  via an osascript admin prompt

## Build and install

```bash
scripts/install/install-battery-widget.sh
```

The installer builds the release binary, installs it in `~/.local/bin`
and restarts the `com.jayu.battery-widget` LaunchAgent.
