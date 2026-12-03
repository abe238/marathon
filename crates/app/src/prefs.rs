//! The Triggers window: a small hand-built AppKit form that edits `Rules`.

use marathon_core::ai::{self, QUIET_CPU_PERCENT, QUIET_MINUTES, QUIET_MINUTES_MAX};
use marathon_core::rules::{Day, Rules, Schedule};
use marathon_core::{Until, format_time};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadOnly, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSControlStateValueOff, NSControlStateValueOn, NSModalResponseOK,
    NSOpenPanel, NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString, NSURL, ns_string};

const WIDTH: f64 = 520.0;
const HEIGHT: f64 = 450.0;
const LEFT: f64 = 24.0;

/// The open window and the controls read back on Save.
pub struct Prefs {
    pub window: Retained<NSWindow>,
    ai_agents: Retained<NSButton>,
    ai_local: Retained<NSButton>,
    quiet_minutes: Retained<NSTextField>,
    quiet_cpu: Retained<NSTextField>,
    apps: Retained<NSTextField>,
    ac: Retained<NSButton>,
    display: Retained<NSButton>,
    scheduled: Retained<NSButton>,
    days: Vec<Retained<NSButton>>,
    start: Retained<NSTextField>,
    end: Retained<NSTextField>,
    battery: Retained<NSButton>,
    battery_pct: Retained<NSTextField>,
    pub problem: Retained<NSTextField>,
}

/// Places controls in the window's content view. `x` counts from the left
/// margin; `row` counts 30 pt lines down from the top.
struct Form {
    content: Retained<NSView>,
    mtm: MainThreadMarker,
}

impl Form {
    fn frame(x: f64, row: f64, w: f64, h: f64) -> NSRect {
        let y = HEIGHT - 44.0 - row * 30.0 - (h - 20.0) / 2.0;
        NSRect::new(NSPoint::new(LEFT + x, y), NSSize::new(w, h))
    }

    fn place(&self, view: &NSView, frame: NSRect) {
        view.setFrame(frame);
        self.content.addSubview(view);
    }

    fn label(&self, text: &str, x: f64, row: f64, w: f64) -> Retained<NSTextField> {
        let l = NSTextField::labelWithString(&NSString::from_str(text), self.mtm);
        self.place(&l, Self::frame(x, row, w, 20.0));
        l
    }

    fn field(&self, text: &str, hint: &str, x: f64, row: f64, w: f64) -> Retained<NSTextField> {
        let f = NSTextField::textFieldWithString(&NSString::from_str(text), self.mtm);
        f.setPlaceholderString(Some(&NSString::from_str(hint)));
        self.place(&f, Self::frame(x, row, w, 24.0));
        f
    }

    fn checkbox(&self, title: &str, on: bool, x: f64, row: f64, w: f64) -> Retained<NSButton> {
        // SAFETY: no target or action; the state is read back on Save.
        let b = unsafe {
            NSButton::checkboxWithTitle_target_action(
                &NSString::from_str(title),
                None,
                None,
                self.mtm,
            )
        };
        set_checked(&b, on);
        self.place(&b, Self::frame(x, row, w, 20.0));
        b
    }
}

fn set_checked(b: &NSButton, on: bool) {
    b.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
}

fn checked(b: &NSButton) -> bool {
    b.state() == NSControlStateValueOn
}

fn text(f: &NSTextField) -> String {
    f.stringValue().to_string().trim().to_string()
}

/// A number from `range` in `f`, which may end in "%", or `err`.
fn number<T: std::str::FromStr + PartialOrd>(
    f: &NSTextField,
    range: std::ops::RangeInclusive<T>,
    err: &str,
) -> Result<T, String> {
    text(f)
        .trim_end_matches('%')
        .trim()
        .parse()
        .ok()
        .filter(|n| range.contains(n))
        .ok_or_else(|| err.to_string())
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
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT)),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable,
                NSBackingStoreType::Buffered,
                false,
            );
            w.setReleasedWhenClosed(false);
            w
        };
        window.setTitle(ns_string!("Marathon Triggers"));
        let form = Form {
            content: window.contentView().expect("a window has a content view"),
            mtm,
        };

        form.label("Keep the Mac awake by itself when:", 0.0, 0.0, 440.0);
        let ai_agents = form.checkbox(
            "AI agents work (Claude Code, Codex, Cursor, \u{2026})",
            rules.ai_agents,
            18.0,
            1.0,
            250.0,
        );
        let ai_local = form.checkbox(
            "Local AI works (Ollama, MLX, \u{2026})",
            rules.ai_local,
            272.0,
            1.0,
            200.0,
        );
        for (b, local) in [(&ai_agents, false), (&ai_local, true)] {
            let tools: Vec<_> = ai::labels(local).collect();
            b.setToolTip(Some(&NSString::from_str(&format!(
                "Covers {}, whether installed now or later.",
                tools.join(", ")
            ))));
        }
        form.label("Let the Mac sleep after", 38.0, 2.0, 150.0);
        let quiet_minutes = form.field(
            &rules.ai_quiet_minutes.to_string(),
            &QUIET_MINUTES.to_string(),
            186.0,
            2.0,
            40.0,
        );
        form.label("min with AI idle and CPU under", 230.0, 2.0, 200.0);
        let quiet_cpu = form.field(
            &rules.ai_quiet_cpu_percent.to_string(),
            &QUIET_CPU_PERCENT.to_string(),
            428.0,
            2.0,
            36.0,
        );
        form.label("%", 466.0, 2.0, 16.0);
        form.label("Any of these apps is running:", 20.0, 3.0, 200.0);
        let apps = form.field(
            &rules.apps.join(", "),
            "Xcode, Zoom, Keynote",
            210.0,
            3.0,
            166.0,
        );
        let ac = form.checkbox(
            "The power adapter is connected",
            rules.on_ac_power,
            18.0,
            4.0,
            400.0,
        );
        let display = form.checkbox(
            "An external display is connected",
            rules.external_display,
            18.0,
            5.0,
            400.0,
        );
        let schedule = rules.schedule.clone().unwrap_or_else(Schedule::workday);
        let scheduled = form.checkbox(
            "On a schedule, from",
            rules.schedule.is_some(),
            18.0,
            6.0,
            160.0,
        );
        let start = form.field(&format_time(schedule.start), "09:00", 180.0, 6.0, 64.0);
        form.label("to", 252.0, 6.0, 24.0);
        let end = form.field(&format_time(schedule.end), "18:00", 278.0, 6.0, 64.0);
        let days = Day::ALL
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let x = 38.0 + i as f64 * 62.0;
                form.checkbox(d.short(), schedule.days.contains(d), x, 7.0, 60.0)
            })
            .collect();

        let battery = form.checkbox(
            "On battery, turn everything off below",
            rules.stop_below_battery.is_some(),
            0.0,
            8.5,
            270.0,
        );
        let pct = rules
            .stop_below_battery
            .unwrap_or(Rules::SUGGESTED_BATTERY_STOP)
            .to_string();
        let battery_pct = form.field(&pct, &pct, 272.0, 8.5, 44.0);
        form.label("%", 320.0, 8.5, 20.0);
        form.label(
            "Menu setting \u{201c}Let Screen Turn Off\u{201d} applies to triggers too.",
            0.0,
            9.5,
            452.0,
        );

        let problem = form.label("", 0.0, 10.5, 452.0);
        // SAFETY: the target is the app controller, which outlives the window,
        // and all three selectors are implemented by it.
        let (choose, save, cancel) = unsafe {
            (
                NSButton::buttonWithTitle_target_action(
                    ns_string!("Choose\u{2026}"),
                    Some(target),
                    Some(sel!(chooseApps:)),
                    mtm,
                ),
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
        choose.setToolTip(Some(ns_string!("Pick apps from your Applications folder")));
        form.place(&choose, Form::frame(382.0, 3.0, 90.0, 30.0));
        save.setKeyEquivalent(ns_string!("\r"));
        cancel.setKeyEquivalent(ns_string!("\u{1b}"));
        let button = |x: f64| NSRect::new(NSPoint::new(x, 14.0), NSSize::new(90.0, 30.0));
        form.place(&save, button(WIDTH - 110.0));
        form.place(&cancel, button(WIDTH - 206.0));

        window.center();
        Prefs {
            window,
            ai_agents,
            ai_local,
            quiet_minutes,
            quiet_cpu,
            apps,
            ac,
            display,
            scheduled,
            days,
            start,
            end,
            battery,
            battery_pct,
            problem,
        }
    }

    /// Shows the AI-aware categories of `rules`, after a menu change.
    pub fn set_ai(&self, rules: &Rules) {
        set_checked(&self.ai_agents, rules.ai_agents);
        set_checked(&self.ai_local, rules.ai_local);
    }

    fn apps(&self) -> Vec<String> {
        text(&self.apps)
            .split(',')
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Lets the user pick apps from the Applications folder and adds them,
    /// by name, to the apps field.
    pub fn choose_apps(&self, mtm: MainThreadMarker) {
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(true);
        panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(ns_string!("/Applications"))));
        panel.setMessage(Some(ns_string!(
            "Choose apps that keep your Mac awake while they run."
        )));
        panel.setPrompt(Some(ns_string!("Add")));
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let mut apps = self.apps();
        for url in panel.URLs().iter() {
            let Some(name) = url
                .lastPathComponent()
                .and_then(|n| n.to_string().strip_suffix(".app").map(str::to_owned))
            else {
                continue;
            };
            if !apps.iter().any(|a| a.eq_ignore_ascii_case(&name)) {
                apps.push(name);
            }
        }
        self.apps
            .setStringValue(&NSString::from_str(&apps.join(", ")));
    }

    /// The rules the form describes, or what to fix first.
    pub fn read(&self) -> Result<Rules, String> {
        let apps = self.apps();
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
        let ai_quiet_minutes = number(
            &self.quiet_minutes,
            1..=QUIET_MINUTES_MAX,
            &format!("AI-aware quiet time should be 1 to {QUIET_MINUTES_MAX} minutes."),
        )?;
        let ai_quiet_cpu_percent = number(
            &self.quiet_cpu,
            1..=100,
            "AI-aware CPU level should be a number from 1 to 100.",
        )?;
        let stop_below_battery = if checked(&self.battery) {
            Some(number(
                &self.battery_pct,
                1..=99,
                "The battery level should be a number from 1 to 99.",
            )?)
        } else {
            None
        };
        Ok(Rules {
            apps,
            on_ac_power: checked(&self.ac),
            external_display: checked(&self.display),
            schedule,
            stop_below_battery,
            ai_agents: checked(&self.ai_agents),
            ai_local: checked(&self.ai_local),
            ai_quiet_minutes,
            ai_quiet_cpu_percent,
        })
    }
}
