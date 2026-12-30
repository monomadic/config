mod battery;

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use battery::{BatteryInfo, BatteryState, read_battery};
use objc2::Message;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSAttributedStringAttachmentConveniences,
    NSAttributedStringNSStringDrawing, NSBezierPath, NSCellImagePosition, NSColor,
    NSCompositingOperation, NSControlStateValueOff, NSControlStateValueOn, NSFont,
    NSFontAttributeName, NSFontWeightRegular, NSForegroundColorAttributeName, NSGraphicsContext,
    NSImage, NSImageSymbolConfiguration, NSMenu, NSMenuItem, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSRectFillUsingOperation, NSStatusBar, NSStatusItem,
    NSStringDrawing, NSTextAlignment, NSTextAttachment, NSTextTab, NSVariableStatusItemLength,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSMutableAttributedString, NSMutableDictionary, NSObject, NSPoint,
    NSRange, NSRect, NSSize, NSString, NSTimer, ns_string,
};

const TITLE_FONT_SIZE: f64 = 14.0;
const LOW_BATTERY_THRESHOLD: i32 = 8;
const UPDATE_INTERVAL_SECONDS: f64 = 10.0;

// Bar image geometry, in points. The button centers image+title as one block,
// but the bar image is full-bleed while the title's glyphs carry side bearing,
// so the content ends up sitting left of centre in its capsule. BAR_OUTER_PAD
// is transparent padding added to the image's outer edge (away from the text)
// to cancel that out.
const BAR_TRACK_WIDTH: f64 = 24.0;
const BAR_OUTER_PAD: f64 = 3.0;
const BAR_IMAGE_HEIGHT: f64 = 16.0;
const BAR_THICKNESS: f64 = 6.0;
const BAR_RADIUS: f64 = BAR_THICKNESS / 2.0;

const BAR_BOLT_SIZE: f64 = 9.0;
const BAR_ICON_GAP: f64 = 2.0;
const ICON_TEXT_GAP: f64 = 4.0;

/// Which edge of the bar image gets the balancing padding.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BarPad {
    None,
    Leading,
    Trailing,
}

impl BarPad {
    fn extra_width(self) -> f64 {
        match self {
            BarPad::None => 0.0,
            _ => BAR_OUTER_PAD,
        }
    }

    fn track_x(self) -> f64 {
        match self {
            BarPad::Leading => BAR_OUTER_PAD,
            _ => 0.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayoutStyle {
    Text,
    IconText,
    BarText,
    IconBar,
    IconVerticalBar,
    PercentBar,
    Bar,
    BarPower,
    SmartBar,
    SmartBarTimer,
    IconPower,
}

const ALL_STYLES: [LayoutStyle; 11] = [
    LayoutStyle::Text,
    LayoutStyle::IconText,
    LayoutStyle::BarText,
    LayoutStyle::IconBar,
    LayoutStyle::IconVerticalBar,
    LayoutStyle::PercentBar,
    LayoutStyle::Bar,
    LayoutStyle::BarPower,
    LayoutStyle::SmartBar,
    LayoutStyle::SmartBarTimer,
    LayoutStyle::IconPower,
];

impl LayoutStyle {
    fn label(self) -> &'static str {
        match self {
            LayoutStyle::Text => "Text",
            LayoutStyle::IconText => "Icon and Text",
            LayoutStyle::BarText => "Bar and Text",
            LayoutStyle::IconBar => "Icon and Bar",
            LayoutStyle::IconVerticalBar => "Icon and Vertical Bar",
            LayoutStyle::PercentBar => "Percentage and Bar",
            LayoutStyle::Bar => "Bar",
            LayoutStyle::BarPower => "Bar and Power",
            LayoutStyle::SmartBar => "Smart Bar",
            LayoutStyle::SmartBarTimer => "Smart Bar and Timer",
            LayoutStyle::IconPower => "Icon and Power",
        }
    }

    fn key(self) -> &'static str {
        match self {
            LayoutStyle::Text => "text",
            LayoutStyle::IconText => "icon_text",
            LayoutStyle::BarText => "bar_text",
            LayoutStyle::IconBar => "icon_bar",
            LayoutStyle::IconVerticalBar => "icon_vertical_bar",
            LayoutStyle::PercentBar => "percent_bar",
            LayoutStyle::Bar => "bar",
            LayoutStyle::BarPower => "bar_power",
            LayoutStyle::SmartBar => "smart_bar",
            LayoutStyle::SmartBarTimer => "smart_bar_timer",
            LayoutStyle::IconPower => "icon_power",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        ALL_STYLES.iter().copied().find(|s| s.key() == key)
    }
}

fn style_config_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/battery-widget/style"))
}

fn load_style() -> LayoutStyle {
    style_config_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|key| LayoutStyle::from_key(key.trim()))
        .unwrap_or(LayoutStyle::SmartBar)
}

fn save_style(style: LayoutStyle) {
    let Some(path) = style_config_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Err(err) = fs::write(&path, style.key()) {
        eprintln!("error saving style: {err}");
    }
}

/// One styled segment of the menu bar title.
struct Run {
    text: String,
    color: Option<Retained<NSColor>>,
    monospaced: bool,
}

impl Run {
    fn plain(text: impl Into<String>) -> Self {
        Run {
            text: text.into(),
            color: None,
            monospaced: false,
        }
    }

    fn colored(text: impl Into<String>, color: Retained<NSColor>) -> Self {
        Run {
            color: Some(color),
            ..Run::plain(text)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarLayout {
    Plain,
    Icon,
    VerticalIcon,
}

impl BarLayout {
    fn track_size(self) -> NSSize {
        match self {
            Self::VerticalIcon => NSSize::new(BAR_THICKNESS, BAR_IMAGE_HEIGHT),
            Self::Plain | Self::Icon => NSSize::new(BAR_TRACK_WIDTH, BAR_THICKNESS),
        }
    }

    fn filled_size(self, percent: i32) -> NSSize {
        let mut size = self.track_size();
        let fraction = percent.clamp(0, 100) as f64 / 100.0;
        if self == Self::VerticalIcon {
            size.height *= fraction;
        } else {
            size.width *= fraction;
            if fraction > 0.0 {
                size.width = size.width.max(BAR_THICKNESS);
            }
        }
        size
    }
}

struct BarSpec {
    layout: BarLayout,
    percent: i32,
    fill: Option<Retained<NSColor>>, // None = template image, adapts to menu bar
    leading: Option<Retained<NSImage>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Indicator {
    GreyBolt,
    YellowBolt,
    LowPercent,
}

impl Indicator {
    fn for_reading(info: &BatteryInfo) -> Self {
        if info.percent <= LOW_BATTERY_THRESHOLD {
            Self::LowPercent
        } else if info.state == BatteryState::Charging {
            Self::YellowBolt
        } else {
            Self::GreyBolt
        }
    }

    // Styles that already show a percentage drop the bolt when low.
    fn bolt(self, points: f64) -> Option<Retained<NSImage>> {
        let color = match self {
            Self::GreyBolt => NSColor::systemGrayColor(),
            Self::YellowBolt => NSColor::systemYellowColor(),
            Self::LowPercent => return None,
        };
        let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("bolt.fill"),
            None,
        )
        .expect("standard bolt SF Symbol");
        let config =
            NSImageSymbolConfiguration::configurationWithPointSize_weight(points, unsafe {
                NSFontWeightRegular
            });
        let icon = symbol
            .imageWithSymbolConfiguration(&config)
            .unwrap_or(symbol);
        Some(tinted(&icon, color))
    }
}

struct TitleSpec {
    image: Option<Retained<NSImage>>,
    runs: Vec<Run>,
    bar: Option<BarSpec>,
    bar_on_left: bool,
}

fn attributed_title(runs: &[Run]) -> Retained<NSMutableAttributedString> {
    attributed_runs(runs, None)
}

/// The runs, set. `fallback` colours the runs that carry no colour of their
/// own — the menu bar wants them left alone, so the status item passes `None`
/// and lets AppKit take the title as the bar's own; a preview drawn into an
/// image has no such owner, so it passes the label colour and gets ink that
/// tracks the appearance instead of the default black.
fn attributed_runs(
    runs: &[Run],
    fallback: Option<&NSColor>,
) -> Retained<NSMutableAttributedString> {
    let result = NSMutableAttributedString::new();
    for run in runs {
        let weight = unsafe { NSFontWeightRegular };
        let font = if run.monospaced {
            NSFont::monospacedSystemFontOfSize_weight(TITLE_FONT_SIZE, weight)
        } else {
            NSFont::monospacedDigitSystemFontOfSize_weight(TITLE_FONT_SIZE, weight)
        };

        let attrs = NSMutableDictionary::<NSString, AnyObject>::new();
        unsafe {
            attrs.setObject_forKey(&font, ProtocolObject::from_ref(NSFontAttributeName));
            if let Some(color) = run.color.as_deref().or(fallback) {
                attrs.setObject_forKey(
                    color,
                    ProtocolObject::from_ref(NSForegroundColorAttributeName),
                );
            }
        }

        let piece = unsafe {
            NSMutableAttributedString::initWithString_attributes(
                NSMutableAttributedString::alloc(),
                &NSString::from_str(&run.text),
                Some(&attrs),
            )
        };
        result.appendAttributedString(&piece);
    }
    result
}

/// How far the previews sit from the longest label, in ems of the menu font.
const STYLE_ROW_GAP_RATIO: f64 = 2.0;

/// Between the bar and the text inside a preview — the gap the menu bar item
/// itself gets from `NSCellImagePosition`, which a composed image has to
/// supply for itself.
const PREVIEW_INNER_GAP: f64 = 4.0;

/// The menu font — the one macOS sets menu item titles in, a size apart from
/// the menu *bar* font the status item is drawn at.
fn menu_font() -> Retained<NSFont> {
    NSFont::menuFontOfSize(0.0)
}

/// How wide `text` sets as a menu item title.
fn menu_label_width(text: &str) -> f64 {
    let attrs = NSMutableDictionary::<NSString, AnyObject>::new();
    unsafe {
        attrs.setObject_forKey(&menu_font(), ProtocolObject::from_ref(NSFontAttributeName));
        NSString::from_str(text)
            .sizeWithAttributes(Some(&attrs))
            .width
    }
}

/// Where the previews' right edge belongs: past the longest label, with room
/// for the widest preview. One figure for the whole menu is what puts the
/// previews in a column rather than leaving each to sit where its own label
/// ends.
fn style_column_right_edge(widest_label: f64, widest_preview: f64) -> f64 {
    widest_label + menu_font().pointSize() * STYLE_ROW_GAP_RATIO + widest_preview
}

/// Composed images need explicit tinting because AppKit applies the menu
/// bar tint only to the final template, which would also recolour the bolt.
fn tinted(image: &NSImage, color: Retained<NSColor>) -> Retained<NSImage> {
    let source = image.retain();
    let handler = block2::RcBlock::new(move |bounds: NSRect| -> objc2::runtime::Bool {
        source.drawInRect(bounds);
        color.set();
        NSRectFillUsingOperation(bounds, NSCompositingOperation::SourceAtop);
        objc2::runtime::Bool::YES
    });

    NSImage::imageWithSize_flipped_drawingHandler(image.size(), false, &handler)
}

/// What the menu bar item would look like in `style`, as one image, for the
/// style menu to show beside that style's name.
///
/// The item itself splits its appearance between an attributed title and an
/// image, and lets `NSCellImagePosition` put the two together. A menu row has
/// only the one slot, so the preview has to compose them here: bar and text
/// side by side, in the order the style asks for, centred on each other.
///
/// The preview is the style drawn from the live reading, not a mock of it, so
/// a row shows exactly what picking it would install in the menu bar.
fn preview_image(info: &BatteryInfo, style: LayoutStyle) -> Retained<NSImage> {
    let spec = title_spec(info, style);

    if let Some(image) = &spec.image {
        return image.clone();
    }

    let title = attributed_runs(&spec.runs, Some(&NSColor::labelColor()));
    let title_size = if spec.runs.is_empty() {
        NSSize {
            width: 0.0,
            height: 0.0,
        }
    } else {
        title.size()
    };

    let bar = spec.bar.as_ref().map(|bar| {
        let image = bar_image(bar, BarPad::None);
        // A neutral bar comes back as a template; inside a composed image it
        // has to carry its own colour.
        if image.isTemplate() {
            tinted(&image, NSColor::labelColor())
        } else {
            image
        }
    });
    let bar_size = bar.as_ref().map(|bar| bar.size()).unwrap_or(NSSize {
        width: 0.0,
        height: 0.0,
    });

    let gap = if bar.is_some() && !spec.runs.is_empty() {
        PREVIEW_INNER_GAP
    } else {
        0.0
    };
    let size = NSSize {
        width: title_size.width + gap + bar_size.width,
        height: title_size.height.max(bar_size.height).max(BAR_IMAGE_HEIGHT),
    };

    let bar_on_left = spec.bar_on_left;
    let handler = block2::RcBlock::new(move |_bounds: NSRect| -> objc2::runtime::Bool {
        let (bar_x, title_x) = if bar_on_left {
            (0.0, bar_size.width + gap)
        } else {
            (title_size.width + gap, 0.0)
        };

        if let Some(bar) = &bar {
            bar.drawInRect(NSRect {
                origin: NSPoint {
                    x: bar_x,
                    y: (size.height - bar_size.height) / 2.0,
                },
                size: bar_size,
            });
        }

        title.drawAtPoint(NSPoint {
            x: title_x,
            y: (size.height - title_size.height) / 2.0,
        });

        objc2::runtime::Bool::YES
    });

    NSImage::imageWithSize_flipped_drawingHandler(size, false, &handler)
}

/// A style menu row: the label flush left, the preview flush right against the
/// column's edge.
///
/// A right-aligned tab stop is what does it — the label, a tab, then the
/// preview as an attachment, so every preview finishes on the same line
/// however wide it is and however short its label. The alternative, a custom
/// `NSView` per row, would cost the rows their native highlight and checkmark.
fn style_row_title(label: &str, preview: &NSImage) -> Retained<NSMutableAttributedString> {
    let font = menu_font();

    let attachment = NSTextAttachment::new();
    attachment.setImage(Some(preview));

    // An attachment sits on the baseline, which hangs the preview below the
    // label it shares a row with. Drop it by half the difference so the two
    // centre on each other.
    let size = preview.size();
    attachment.setBounds(NSRect {
        origin: NSPoint {
            x: 0.0,
            y: font.capHeight() / 2.0 - size.height / 2.0,
        },
        size,
    });

    let title = NSMutableAttributedString::initWithString(
        NSMutableAttributedString::alloc(),
        &NSString::from_str(&format!("{label}\t")),
    );
    title.appendAttributedString(&NSAttributedString::attributedStringWithAttachment(
        &attachment,
    ));
    title
}

/// The paragraph style the rows share: one right-aligned tab stop, at the
/// column's right edge.
fn style_row_paragraph(right_edge: f64) -> Retained<NSMutableParagraphStyle> {
    let paragraph = NSMutableParagraphStyle::new();
    let tab = unsafe {
        NSTextTab::initWithTextAlignment_location_options(
            NSTextTab::alloc(),
            NSTextAlignment::Right,
            right_edge,
            &NSMutableDictionary::new(),
        )
    };
    paragraph.setTabStops(Some(&NSArray::from_retained_slice(&[tab])));
    paragraph
}

/// Stamp the shared paragraph style over a whole row title.
fn apply_style_row_paragraph(
    title: &NSMutableAttributedString,
    paragraph: &NSMutableParagraphStyle,
) {
    unsafe {
        title.addAttribute_value_range(
            NSParagraphStyleAttributeName,
            paragraph,
            NSRange {
                location: 0,
                length: title.length(),
            },
        );
    }
}

/// A coloured indicator and the track share one image so AppKit centres them
/// together. Only plain bars can use the menu bar's template tint.
fn bar_image(spec: &BarSpec, pad: BarPad) -> Retained<NSImage> {
    let leading = spec.leading.clone();
    let lead_width = leading
        .as_ref()
        .map_or(0.0, |image| image.size().width.ceil() + BAR_ICON_GAP);
    let layout = spec.layout;
    let track = layout.track_size();
    let size = NSSize::new(
        track.width + pad.extra_width() + lead_width,
        BAR_IMAGE_HEIGHT,
    );
    let lead_x = pad.track_x();
    let origin = NSPoint::new(lead_x + lead_width, (BAR_IMAGE_HEIGHT - track.height) / 2.0);
    let track_rect = NSRect::new(origin, track);
    let fill_rect = NSRect::new(origin, layout.filled_size(spec.percent));
    let is_template = spec.fill.is_none();
    let fill = spec.fill.clone().unwrap_or_else(NSColor::blackColor);

    let handler = block2::RcBlock::new(move |_bounds: NSRect| -> objc2::runtime::Bool {
        let pill = |rect| {
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, BAR_RADIUS, BAR_RADIUS)
        };
        let outline = pill(track_rect);
        fill.colorWithAlphaComponent(0.3).set();
        outline.fill();

        if fill_rect.size.width > 0.0 && fill_rect.size.height > 0.0 {
            fill.set();
            if layout == BarLayout::VerticalIcon {
                // In unflipped coordinates the origin is the bottom. Clip the
                // fill so a low charge can be smaller than the rounded end.
                let context = NSGraphicsContext::currentContext().unwrap();
                context.saveGraphicsState();
                outline.addClip();
                NSRectFillUsingOperation(fill_rect, NSCompositingOperation::SourceOver);
                context.restoreGraphicsState();
            } else {
                pill(fill_rect).fill();
            }
        }

        if let Some(image) = &leading {
            let size = image.size();
            image.drawInRect(NSRect {
                origin: NSPoint {
                    x: lead_x,
                    y: (BAR_IMAGE_HEIGHT - size.height) / 2.0,
                },
                size,
            });
        }

        objc2::runtime::Bool::YES
    });

    let image = NSImage::imageWithSize_flipped_drawingHandler(size, false, &handler);
    image.setTemplate(is_template);
    image
}

fn styled_text(text: &str, font_size: f64, color: &NSColor) -> Retained<NSAttributedString> {
    let attrs = NSMutableDictionary::<NSString, AnyObject>::new();
    let font = NSFont::systemFontOfSize(font_size);
    unsafe {
        attrs.setObject_forKey(&font, ProtocolObject::from_ref(NSFontAttributeName));
        attrs.setObject_forKey(
            color,
            ProtocolObject::from_ref(NSForegroundColorAttributeName),
        );
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &NSString::from_str(text),
            Some(&attrs),
        )
    }
}

fn power_magnitude(info: &BatteryInfo) -> String {
    if info.watts >= 10.0 {
        format!("{:.0}", info.watts)
    } else {
        format!("{:.1}", info.watts)
    }
}

fn power_text(info: &BatteryInfo) -> String {
    let magnitude = power_magnitude(info);
    let prefix = if magnitude == "0.0" {
        ""
    } else {
        match info.state {
            BatteryState::Charging => "+",
            BatteryState::Discharging => "−",
            BatteryState::Idle => "",
        }
    };
    format!("{prefix}{magnitude}w")
}

fn menu_lines(info: &BatteryInfo) -> (String, Option<String>) {
    let (action, target) = match info.state {
        BatteryState::Charging => ("Charging", "full"),
        BatteryState::Discharging => ("Discharging", "empty"),
        BatteryState::Idle => {
            let status = if info.percent == 100 {
                "Fully charged".to_string()
            } else {
                format!("Not charging · {}%", info.percent)
            };
            return (status, None);
        }
    };
    let status = format!("{action} at {}w", power_magnitude(info));
    let estimate = info
        .time_remaining
        .as_ref()
        .map(|time| format!("{time} until {target}"));
    (status, estimate)
}

fn update_menu_lines(info: &BatteryInfo, info_status: &NSMenuItem, info_time: &NSMenuItem) {
    let (status, estimate) = menu_lines(info);
    info_status.setTitle(&NSString::from_str(&status));
    if let Some(time) = &estimate {
        info_time.setTitle(&NSString::from_str(time));
    }
    info_time.setHidden(estimate.is_none());
}

/// Icon and Text and Icon and Power already include the percentage. The same
/// single-line percentage also takes the bolt's place beside a low bar.
fn icon_text_image(info: &BatteryInfo, with_power: bool) -> Retained<NSImage> {
    let indicator = Indicator::for_reading(info);
    let icon = indicator.bolt(if with_power { 16.0 } else { 12.0 });
    let ink = if indicator == Indicator::LowPercent {
        NSColor::systemRedColor()
    } else {
        NSColor::labelColor()
    };
    let percent = styled_text(
        &format!("{}%", info.percent),
        if with_power { 11.0 } else { 13.0 },
        &ink,
    );
    let power = with_power.then(|| styled_text(&power_text(info), 9.0, &ink));
    let text_width = percent
        .size()
        .width
        .max(power.as_ref().map_or(0.0, |text| text.size().width));
    let text_x = icon
        .as_ref()
        .map_or(0.0, |image| image.size().width + ICON_TEXT_GAP);
    let size = NSSize {
        width: (text_x + text_width).ceil(),
        height: if with_power { 22.0 } else { BAR_IMAGE_HEIGHT },
    };
    let handler = block2::RcBlock::new(move |_bounds: NSRect| -> objc2::runtime::Bool {
        if let Some(icon) = &icon {
            icon.drawInRect(NSRect {
                origin: NSPoint {
                    x: 0.0,
                    y: (size.height - icon.size().height) / 2.0,
                },
                size: icon.size(),
            });
        }
        let y = size.height - percent.size().height;
        percent.drawAtPoint(NSPoint {
            x: text_x,
            y: if with_power { y } else { y / 2.0 },
        });
        if let Some(text) = &power {
            text.drawAtPoint(NSPoint { x: text_x, y: 0.0 });
        }
        objc2::runtime::Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(size, false, &handler)
}

fn bar_spec(info: &BatteryInfo, layout: BarLayout) -> BarSpec {
    let indicator = Indicator::for_reading(info);
    let leading = (layout != BarLayout::Plain).then(|| {
        indicator
            .bolt(BAR_BOLT_SIZE)
            .unwrap_or_else(|| icon_text_image(info, false))
    });
    let fill = if indicator == Indicator::LowPercent {
        Some(NSColor::systemRedColor())
    } else {
        leading.as_ref().map(|_| NSColor::labelColor())
    };
    BarSpec {
        layout,
        percent: info.percent,
        fill,
        leading,
    }
}

fn smart_title(info: &BatteryInfo, with_timer: bool) -> TitleSpec {
    let mut bar = bar_spec(info, BarLayout::Icon);
    if info.low_power_mode && info.percent > LOW_BATTERY_THRESHOLD {
        bar.fill = Some(NSColor::systemYellowColor());
    }
    let accented = |text: String| match &bar.fill {
        Some(color) => Run::colored(text, color.clone()),
        None => Run::plain(text),
    };

    let mut runs = vec![accented(power_text(info))];
    if with_timer
        && info.state != BatteryState::Idle
        && let Some(time) = &info.time_remaining
    {
        runs.push(Run::colored(
            " · ".to_string(),
            NSColor::tertiaryLabelColor(),
        ));
        runs.push(Run {
            monospaced: true,
            ..Run::colored(time.clone(), NSColor::secondaryLabelColor())
        });
    }

    TitleSpec {
        image: None,
        runs,
        bar: Some(bar),
        bar_on_left: true,
    }
}

fn title_spec(info: &BatteryInfo, style: LayoutStyle) -> TitleSpec {
    let percent = || {
        let text = format!("{}%", info.percent);
        if info.percent <= LOW_BATTERY_THRESHOLD {
            Run::colored(text, NSColor::systemRedColor())
        } else {
            Run::plain(text)
        }
    };
    let text_only = |runs: Vec<Run>| TitleSpec {
        image: None,
        runs,
        bar: None,
        bar_on_left: true,
    };

    match style {
        LayoutStyle::Text => text_only(vec![percent()]),
        LayoutStyle::IconText | LayoutStyle::IconPower => TitleSpec {
            image: Some(icon_text_image(info, style == LayoutStyle::IconPower)),
            ..text_only(Vec::new())
        },
        LayoutStyle::BarText => TitleSpec {
            image: None,
            runs: vec![percent()],
            bar: Some(bar_spec(info, BarLayout::Plain)),
            bar_on_left: true,
        },
        // Bolt and bar are one image, so the button has nothing to centre but
        // that image — no title run, no side bearing, no lopsided capsule.
        LayoutStyle::IconBar | LayoutStyle::IconVerticalBar => {
            let layout = if style == LayoutStyle::IconVerticalBar {
                BarLayout::VerticalIcon
            } else {
                BarLayout::Icon
            };
            TitleSpec {
                bar: Some(bar_spec(info, layout)),
                ..text_only(Vec::new())
            }
        }
        LayoutStyle::PercentBar => TitleSpec {
            image: None,
            runs: vec![percent()],
            bar: Some(bar_spec(info, BarLayout::Plain)),
            bar_on_left: false,
        },
        LayoutStyle::Bar => TitleSpec {
            image: None,
            runs: Vec::new(),
            bar: Some(bar_spec(info, BarLayout::Plain)),
            bar_on_left: true,
        },
        LayoutStyle::BarPower => TitleSpec {
            image: None,
            runs: vec![Run::plain(power_text(info))],
            bar: Some(bar_spec(info, BarLayout::Plain)),
            bar_on_left: true,
        },
        LayoutStyle::SmartBar => smart_title(info, false),
        LayoutStyle::SmartBarTimer => smart_title(info, true),
    }
}

/// Everything the drawn widget depends on, at the precision it is drawn:
/// `power_text` folds the constantly-moving wattage down to the string that
/// actually reaches the menu bar, so a flickering third decimal does not count
/// as a change. Nothing here varies with time, which is what makes an
/// unchanged key proof that a redraw would be a no-op.
#[derive(PartialEq)]
struct DrawKey {
    style: LayoutStyle,
    percent: i32,
    state: BatteryState,
    on_ac: bool,
    low_power_mode: bool,
    time_remaining: Option<String>,
    power_text: String,
    health_percent: i64,
    cycle_count: i64,
}

impl DrawKey {
    fn new(info: &BatteryInfo, style: LayoutStyle) -> Self {
        DrawKey {
            style,
            percent: info.percent,
            state: info.state,
            on_ac: info.on_ac,
            low_power_mode: info.low_power_mode,
            time_remaining: info.time_remaining.clone(),
            power_text: power_text(info),
            health_percent: info.health_percent,
            cycle_count: info.cycle_count,
        }
    }
}

struct Ui {
    status_item: Retained<NSStatusItem>,
    info_status: Retained<NSMenuItem>,
    info_time: Retained<NSMenuItem>,
    lpm_item: Retained<NSMenuItem>,
    style_items: Vec<Retained<NSMenuItem>>,
    style: LayoutStyle,
    last_info: Option<BatteryInfo>,
    last_key: Option<DrawKey>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Widget does not
    // implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<Ui>>]
    struct Widget;

    impl Widget {
        #[unsafe(method(tick:))]
        fn tick(&self, _timer: &NSTimer) {
            self.update();
        }

        #[unsafe(method(styleAction:))]
        fn style_action(&self, sender: &NSMenuItem) {
            let style = ALL_STYLES[sender.tag() as usize];
            if let Some(ui) = self.ivars().borrow_mut().as_mut() {
                ui.style = style;
            }
            save_style(style);
            self.refresh_style_checks();
            // The style is part of the draw key, so this lands as a change and
            // redraws without re-reading the battery.
            self.refresh();
        }

        #[unsafe(method(lpmAction:))]
        fn lpm_action(&self, _sender: &NSMenuItem) {
            let enabled = self
                .ivars()
                .borrow()
                .as_ref()
                .and_then(|ui| ui.last_info.as_ref().map(|i| i.low_power_mode))
                .unwrap_or(false);
            std::thread::spawn(move || toggle_low_power_mode(enabled));
        }
    }
);

impl Widget {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new(None));
        unsafe { msg_send![super(this), init] }
    }

    fn build_ui(&self, mtm: MainThreadMarker) {
        let status_bar = NSStatusBar::systemStatusBar();
        let status_item = status_bar.statusItemWithLength(NSVariableStatusItemLength);

        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);

        let info_item = |title: &str| {
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(title));
            item.setEnabled(false);
            menu.addItem(&item);
            item
        };
        let info_status = info_item("Reading battery…");
        let info_time = info_item("");
        info_time.setHidden(true);
        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let style_menu = NSMenu::new(mtm);
        style_menu.setAutoenablesItems(false);
        let mut style_items = Vec::new();
        for (index, style) in ALL_STYLES.iter().enumerate() {
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(style.label()));
            item.setTag(index as isize);
            item.setEnabled(true);
            unsafe {
                item.setTarget(Some(self.as_ref()));
                item.setAction(Some(sel!(styleAction:)));
            }
            style_menu.addItem(&item);
            style_items.push(item);
        }
        let style_root = NSMenuItem::new(mtm);
        style_root.setTitle(ns_string!("Style"));
        style_root.setEnabled(true);
        style_root.setSubmenu(Some(&style_menu));
        menu.addItem(&style_root);

        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let lpm_item = NSMenuItem::new(mtm);
        lpm_item.setTitle(ns_string!("Low Power Mode: Off"));
        lpm_item.setEnabled(true);
        unsafe {
            lpm_item.setTarget(Some(self.as_ref()));
            lpm_item.setAction(Some(sel!(lpmAction:)));
        }
        menu.addItem(&lpm_item);

        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let quit_item = NSMenuItem::new(mtm);
        quit_item.setTitle(ns_string!("Quit"));
        quit_item.setEnabled(true);
        unsafe { quit_item.setAction(Some(sel!(terminate:))) };
        menu.addItem(&quit_item);

        // The native menu path: macOS anchors and presents it instantly.
        status_item.setMenu(Some(&menu));

        *self.ivars().borrow_mut() = Some(Ui {
            status_item,
            info_status,
            info_time,
            lpm_item,
            style_items,
            style: load_style(),
            last_info: None,
            last_key: None,
        });
        self.refresh_style_checks();
    }

    /// Re-read the battery and redraw if the reading moved.
    fn update(&self) {
        let info = match read_battery() {
            Ok(info) => info,
            Err(err) => {
                eprintln!("error reading battery: {err}");
                return;
            }
        };

        {
            let mut ivars = self.ivars().borrow_mut();
            let Some(ui) = ivars.as_mut() else { return };
            ui.last_info = Some(info);
        }
        self.refresh();
    }

    /// Redraw the item and the menu from the cached reading — but only when
    /// the result would differ from what is already on screen. Nothing here
    /// animates, so an unchanged `DrawKey` means every pixel is already
    /// correct, and the poll costs nothing beyond reading the battery.
    fn refresh(&self) {
        let (info, style) = {
            let ivars = self.ivars().borrow();
            let Some(ui) = ivars.as_ref() else { return };
            let Some(info) = ui.last_info.clone() else {
                return;
            };
            (info, ui.style)
        };

        {
            let key = DrawKey::new(&info, style);
            let mut ivars = self.ivars().borrow_mut();
            let Some(ui) = ivars.as_mut() else { return };
            if ui.last_key.as_ref() == Some(&key) {
                return;
            }
            ui.last_key = Some(key);
        }

        self.render();

        let ivars = self.ivars().borrow();
        let Some(ui) = ivars.as_ref() else { return };

        update_menu_lines(&info, &ui.info_status, &ui.info_time);
        ui.lpm_item
            .setTitle(&NSString::from_str(if info.low_power_mode {
                "Low Power Mode: On"
            } else {
                "Low Power Mode: Off"
            }));

        // Each style row carries the item that style would install, drawn from
        // the live reading. The previews go in the title rather than in the
        // item's own image well,
        // which is what lets them sit in a right-hand column — an item image is
        // drawn hard against the label, ragged down the menu as labels vary.
        let previews: Vec<Retained<NSImage>> = ALL_STYLES
            .iter()
            .map(|style| preview_image(&info, *style))
            .collect();

        // The column is measured across the whole menu, not row by row, so
        // every preview shares one right edge. Widths move with the reading —
        // "100%" is wider than "9%" — so this is remeasured on each update.
        let widest_label = ALL_STYLES
            .iter()
            .map(|style| menu_label_width(style.label()))
            .fold(0.0, f64::max);
        let widest_preview = previews
            .iter()
            .map(|preview| preview.size().width)
            .fold(0.0, f64::max);
        let paragraph = style_row_paragraph(style_column_right_edge(widest_label, widest_preview));

        for (index, item) in ui.style_items.iter().enumerate() {
            let title = style_row_title(ALL_STYLES[index].label(), &previews[index]);
            apply_style_row_paragraph(&title, &paragraph);
            item.setAttributedTitle(Some(&title));
        }
    }

    /// Redraw the menu bar item from the cached reading. `update` re-reads the
    /// battery; `refresh` decides whether calling this is worth it at all.
    fn render(&self) {
        let (info, style) = {
            let ivars = self.ivars().borrow();
            let Some(ui) = ivars.as_ref() else { return };
            let Some(info) = ui.last_info.clone() else {
                return;
            };
            (info, ui.style)
        };

        let spec = title_spec(&info, style);
        let title = attributed_title(&spec.runs);

        let ivars = self.ivars().borrow();
        let Some(ui) = ivars.as_ref() else { return };
        let Some(button) = ui.status_item.button(MainThreadMarker::new().unwrap()) else {
            return;
        };
        button.setToolTip(Some(&NSString::from_str(&format!(
            "Battery: {}% · Health: {}% · {} cycles",
            info.percent, info.health_percent, info.cycle_count
        ))));
        button.setAttributedTitle(&title);
        if let Some(image) = &spec.image {
            button.setImage(Some(image));
            button.setImagePosition(NSCellImagePosition::ImageOnly);
            return;
        }
        match &spec.bar {
            Some(bar) => {
                let (position, pad) = if spec.runs.is_empty() {
                    (NSCellImagePosition::ImageOnly, BarPad::None)
                } else if spec.bar_on_left {
                    (NSCellImagePosition::ImageLeft, BarPad::Leading)
                } else {
                    (NSCellImagePosition::ImageRight, BarPad::Trailing)
                };
                button.setImage(Some(&bar_image(bar, pad)));
                button.setImagePosition(position);
            }
            None => {
                button.setImage(None);
                button.setImagePosition(NSCellImagePosition::NoImage);
            }
        }
    }

    fn refresh_style_checks(&self) {
        let ivars = self.ivars().borrow();
        let Some(ui) = ivars.as_ref() else { return };
        for (index, item) in ui.style_items.iter().enumerate() {
            item.setState(if ALL_STYLES[index] == ui.style {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
    }
}

fn toggle_low_power_mode(currently_enabled: bool) {
    let target = if currently_enabled { "0" } else { "1" };
    let script =
        format!("do shell script \"pmset -a lowpowermode {target}\" with administrator privileges");
    if let Err(err) = Command::new("osascript").args(["-e", &script]).status() {
        eprintln!("error toggling low power mode: {err}");
    }
}

fn main() {
    let mtm = MainThreadMarker::new().expect("must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let widget = Widget::new(mtm);
    widget.build_ui(mtm);
    widget.update();

    unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            UPDATE_INTERVAL_SECONDS,
            &widget,
            sel!(tick:),
            None,
            true,
        );
    }

    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(state: BatteryState, watts: f64) -> BatteryInfo {
        BatteryInfo {
            percent: 72,
            state,
            time_remaining: Some("0:48".into()),
            watts,
            health_percent: 96,
            cycle_count: 124,
            low_power_mode: false,
            on_ac: state != BatteryState::Discharging,
        }
    }

    #[test]
    fn power_signs_follow_battery_state_and_keep_existing_precision() {
        for (watts, charge, draw) in [
            (0.0, "0.0w", "0.0w"),
            (0.01, "0.0w", "0.0w"),
            (0.1, "+0.1w", "−0.1w"),
            (8.4, "+8.4w", "−8.4w"),
            (42.3, "+42w", "−42w"),
        ] {
            assert_eq!(power_text(&reading(BatteryState::Charging, watts)), charge);
            assert_eq!(power_text(&reading(BatteryState::Discharging, watts)), draw);
        }
        assert_eq!(power_text(&reading(BatteryState::Idle, 0.0)), "0.0w");
        assert_eq!(power_text(&reading(BatteryState::Idle, 1.2)), "1.2w");
        let mut adapter_draw = reading(BatteryState::Discharging, 8.4);
        adapter_draw.on_ac = true;
        assert_eq!(power_text(&adapter_draw), "−8.4w");
    }

    #[test]
    fn every_menu_style_has_a_unique_persistent_key() {
        let mut keys = std::collections::HashSet::new();
        for style in ALL_STYLES {
            assert!(keys.insert(style.key()));
            assert!(LayoutStyle::from_key(style.key()) == Some(style));
        }
        assert!(LayoutStyle::from_key("icon_power") == Some(LayoutStyle::IconPower));
        assert_eq!(LayoutStyle::IconPower.label(), "Icon and Power");
    }

    #[test]
    fn vertical_bar_fills_by_height_and_keeps_the_horizontal_thickness() {
        let vertical = BarLayout::VerticalIcon;
        assert_eq!(BarLayout::Icon.track_size(), NSSize::new(24.0, 6.0));
        assert_eq!(vertical.track_size(), NSSize::new(6.0, 16.0));
        for (percent, height) in [(0, 0.0), (8, 1.28), (50, 8.0), (100, 16.0)] {
            assert_eq!(vertical.filled_size(percent), NSSize::new(6.0, height));
        }
    }

    #[test]
    fn indicator_follows_actual_charge_state_until_low() {
        for (state, expected) in [
            (BatteryState::Charging, Indicator::YellowBolt),
            (BatteryState::Discharging, Indicator::GreyBolt),
            (BatteryState::Idle, Indicator::GreyBolt),
        ] {
            let mut info = reading(state, 18.0);
            info.on_ac = true;
            for percent in [100, 61, 60, 9, 8, 1, 0, 9] {
                info.percent = percent;
                assert_eq!(
                    Indicator::for_reading(&info),
                    if percent <= 8 {
                        Indicator::LowPercent
                    } else {
                        expected
                    }
                );
            }
        }
    }

    #[test]
    fn menu_names_the_direction_and_target_without_power_signs() {
        let mut info = reading(BatteryState::Charging, 18.2);
        info.time_remaining = Some("0:20".into());
        assert_eq!(
            menu_lines(&info),
            ("Charging at 18w".into(), Some("0:20 until full".into()))
        );
        info.state = BatteryState::Discharging;
        info.watts = 40.0;
        assert_eq!(
            menu_lines(&info),
            ("Discharging at 40w".into(), Some("0:20 until empty".into()))
        );
        info.time_remaining = None;
        info.watts = 4.3;
        assert_eq!(menu_lines(&info), ("Discharging at 4.3w".into(), None));
    }

    #[test]
    fn idle_has_no_rate_or_estimate() {
        let mut info = reading(BatteryState::Idle, 0.0);
        assert_eq!(menu_lines(&info), ("Not charging · 72%".into(), None));
        info.percent = 100;
        assert_eq!(menu_lines(&info), ("Fully charged".into(), None));
    }
}
