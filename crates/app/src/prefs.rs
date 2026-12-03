//! The Triggers window: a small hand-built AppKit form that edits `Rules`.

use marathon_core::rules::{Day, Rules, Schedule};
use marathon_core::{Mode, Until};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadOnly, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSControlStateValueOff, NSControlStateValueOn, NSTextField,
    NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString, ns_string};

const WIDTH: f64 = 500.0;
const HEIGHT: f64 = 420.0;
const LEFT: f64 = 24.0;

/// The open window and the controls read back on Save.
pub struct Prefs {
    pub window: Retained<NSWindow>,
    apps: Retained<NSTextField>,
    ac: Retained<NSButton>,
    display: Retained<NSButton>,
    scheduled: Retained<NSButton>,
    days: Vec<Retained<NSButton>>,
    start: Retained<NSTextField>,
    end: Retained<NSTextField>,
    screen: Retained<NSButton>,
    battery: Retained<NSButton>,
    battery_pct: Retained<NSTextField>,
    pub problem: Retained<NSTextField>,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn place(content: &NSView, view: &NSView, frame: NSRect) {
    view.setFrame(frame);
    content.addSubview(view);
}

fn label(
    content: &NSView,
    text: &str,
    frame: NSRect,
    mtm: MainThreadMarker,
) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    place(content, &l, frame);
    l
}

fn field(
    content: &NSView,
    text: &str,
    hint: &str,
    frame: NSRect,
    mtm: MainThreadMarker,
) -> Retained<NSTextField> {
    let f = NSTextField::textFieldWithString(&NSString::from_str(text), mtm);
    f.setPlaceholderString(Some(&NSString::from_str(hint)));
    place(content, &f, frame);
    f
}

fn checkbox(
    content: &NSView,
    title: &str,
    on: bool,
    frame: NSRect,
    mtm: MainThreadMarker,
) -> Retained<NSButton> {
    // SAFETY: no target or action; the state is read back on Save.
    let b = unsafe {
        NSButton::checkboxWithTitle_target_action(&NSString::from_str(title), None, None, mtm)
    };
    b.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    place(content, &b, frame);
    b
}

fn checked(b: &NSButton) -> bool {
    b.state() == NSControlStateValueOn
}

fn text(f: &NSTextField) -> String {
    f.stringValue().to_string().trim().to_string()
}

impl Prefs {
    /// Builds the window for `rules`; Save and Cancel send `saveTriggers:`
    /// and `cancelTriggers:` to `target`.
    pub fn open(rules: &Rules, target: &AnyObject, mtm: MainThreadMarker) -> Prefs {
        // SAFETY: released-when-closed is turned off right below, and we
        // keep the window alive ourselves.
        let window = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(0.0, 0.0, WIDTH, HEIGHT),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            );
            w.setReleasedWhenClosed(false);
            w
        };
        window.setTitle(ns_string!("Marathon Triggers"));
        let content = window.contentView().expect("a window has a content view");
        let row = |n: f64| HEIGHT - 44.0 - n * 30.0;

        label(
            &content,
            "Keep the Mac awake by itself when:",
            rect(LEFT, row(0.0), 440.0, 20.0),
            mtm,
        );
        label(
            &content,
            "Any of these apps is running:",
            rect(LEFT + 20.0, row(1.0), 200.0, 20.0),
            mtm,
        );
        let apps = field(
            &content,
            &rules.apps.join(", "),
            "Xcode, Zoom, com.apple.Keynote",
            rect(LEFT + 210.0, row(1.0) - 2.0, 240.0, 24.0),
            mtm,
        );
        let ac = checkbox(
            &content,
            "The power adapter is connected",
            rules.on_ac_power,
            rect(LEFT + 18.0, row(2.0), 400.0, 20.0),
            mtm,
        );
        let display = checkbox(
            &content,
            "An external display is connected",
            rules.external_display,
            rect(LEFT + 18.0, row(3.0), 400.0, 20.0),
            mtm,
        );
        let schedule = rules.schedule.clone().unwrap_or(Schedule {
            days: Day::ALL[..5].to_vec(),
            start: jiff::civil::time(9, 0, 0, 0),
            end: jiff::civil::time(18, 0, 0, 0),
        });
        let scheduled = checkbox(
            &content,
            "On a schedule, from",
            rules.schedule.is_some(),
            rect(LEFT + 18.0, row(4.0), 160.0, 20.0),
            mtm,
        );
        let start = field(
            &content,
            &schedule.start.strftime("%H:%M").to_string(),
            "09:00",
            rect(LEFT + 180.0, row(4.0) - 2.0, 64.0, 24.0),
            mtm,
        );
        label(
            &content,
            "to",
            rect(LEFT + 252.0, row(4.0), 24.0, 20.0),
            mtm,
        );
        let end = field(
            &content,
            &schedule.end.strftime("%H:%M").to_string(),
            "18:00",
            rect(LEFT + 278.0, row(4.0) - 2.0, 64.0, 24.0),
            mtm,
        );
        let days = Day::ALL
            .iter()
            .enumerate()
            .map(|(i, d)| {
                checkbox(
                    &content,
                    d.short(),
                    schedule.days.contains(d),
                    rect(LEFT + 38.0 + i as f64 * 62.0, row(5.0), 60.0, 20.0),
                    mtm,
                )
            })
            .collect();

        let screen = checkbox(
            &content,
            "Let the screen turn off while a trigger keeps the Mac awake",
            rules.mode == Mode::System,
            rect(LEFT, row(6.5), 440.0, 20.0),
            mtm,
        );
        let battery = checkbox(
            &content,
            "On battery, turn everything off below",
            rules.stop_below_battery.is_some(),
            rect(LEFT, row(7.5), 270.0, 20.0),
            mtm,
        );
        let pct = rules.stop_below_battery.unwrap_or(20).to_string();
        let battery_pct = field(
            &content,
            &pct,
            "20",
            rect(LEFT + 272.0, row(7.5) - 2.0, 44.0, 24.0),
            mtm,
        );
        label(&content, "%", rect(LEFT + 320.0, row(7.5), 20.0, 20.0), mtm);

        let problem = label(&content, "", rect(LEFT, 52.0, 452.0, 20.0), mtm);
        // SAFETY: the target is the app controller, which outlives the window,
        // and both selectors are implemented by it.
        let (save, cancel) = unsafe {
            (
                NSButton::buttonWithTitle_target_action(
                    ns_string!("Save"),
                    Some(target),
                    Some(sel!(saveTriggers:)),
                    mtm,
                ),
                NSButton::buttonWithTitle_target_action(
                    ns_string!("Cancel"),
                    Some(target),
                    Some(sel!(cancelTriggers:)),
                    mtm,
                ),
            )
        };
        save.setKeyEquivalent(ns_string!("\r"));
        cancel.setKeyEquivalent(ns_string!("\u{1b}"));
        place(&content, &save, rect(WIDTH - 110.0, 14.0, 90.0, 30.0));
        place(&content, &cancel, rect(WIDTH - 206.0, 14.0, 90.0, 30.0));

        window.center();
        Prefs {
            window,
            apps,
            ac,
            display,
            scheduled,
            days,
            start,
            end,
            screen,
            battery,
            battery_pct,
            problem,
        }
    }

    /// The rules the form describes, or what to fix first.
    pub fn read(&self) -> Result<Rules, String> {
        let apps = text(&self.apps)
            .split(',')
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .map(str::to_owned)
            .collect();
        let schedule = if checked(&self.scheduled) {
            let time = |f: &NSTextField, what: &str| match Until::parse(&text(f)) {
                Ok(Until::At(t)) => Ok(t),
                _ => Err(format!(
                    "The schedule's {what} time should look like 09:00 or 6pm."
                )),
            };
            let days: Vec<Day> = Day::ALL
                .iter()
                .zip(&self.days)
                .filter(|(_, b)| checked(b))
                .map(|(d, _)| *d)
                .collect();
            if days.is_empty() {
                return Err("Pick at least one day for the schedule.".into());
            }
            Some(Schedule {
                days,
                start: time(&self.start, "start")?,
                end: time(&self.end, "end")?,
            })
        } else {
            None
        };
        let stop_below_battery = if checked(&self.battery) {
            match text(&self.battery_pct).trim_end_matches('%').parse::<u8>() {
                Ok(p @ 1..=99) => Some(p),
                _ => return Err("The battery level should be a number from 1 to 99.".into()),
            }
        } else {
            None
        };
        Ok(Rules {
            apps,
            on_ac_power: checked(&self.ac),
            external_display: checked(&self.display),
            schedule,
            stop_below_battery,
            mode: if checked(&self.screen) {
                Mode::System
            } else {
                Mode::Display
            },
        })
    }
}
