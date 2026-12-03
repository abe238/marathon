//! Marathon's menu bar app. A thin AppKit layer over `marathon-engine`:
//! click the icon to toggle, right-click (or Option/Control-click) for
//! the menu. The `marathon` CLI talks to this app over the engine's socket.

mod prefs;
mod settings;
mod triggers;

use std::cell::{Cell, OnceCell, RefCell};
use std::io;
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchTime};
use marathon_core::protocol::{Holder, Request, Status};
use marathon_core::rules::{Rules, Verdict};
use marathon_core::{RuleHold, TimeZone, Timestamp, Until};
use marathon_engine::Engine;
use marathon_engine::ipc::Server;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSCellImagePosition, NSControlStateValueOff,
    NSControlStateValueOn, NSEventMask, NSEventModifierFlags, NSEventType, NSImage, NSMenu,
    NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength, NSWorkspace,
    NSWorkspaceDidLaunchApplicationNotification, NSWorkspaceDidTerminateApplicationNotification,
    NSWorkspaceDidWakeNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSObject, NSObjectProtocol, NSString, ns_string,
};

use prefs::Prefs;
use settings::{PRESETS, preset_label};

/// Menu bar icons for: off, on with no end time, on with a timer.
struct Icons {
    off: Option<Retained<NSImage>>,
    on: Option<Retained<NSImage>>,
    timed: Option<Retained<NSImage>>,
    trigger: Option<Retained<NSImage>>,
}

struct Ivars {
    engine: Engine,
    item: Retained<NSStatusItem>,
    icons: Icons,
    /// Bumped on every refresh so stale countdown ticks do nothing.
    tick: Cell<u64>,
    /// Something to tell the user (a failed turn-on, a battery stop),
    /// shown atop the menu until the next toggle.
    error: RefCell<Option<String>>,
    rules: RefCell<Rules>,
    /// Whether the last verdict was a battery stop, so it acts once.
    battery_low: Cell<bool>,
    /// Bumped on every evaluation so stale schedule timers do nothing.
    schedule_tick: Cell<u64>,
    prefs: RefCell<Option<Prefs>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Controller has no Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Controller;

    // SAFETY: NSObjectProtocol has no safety requirements.
    unsafe impl NSObjectProtocol for Controller {}

    // SAFETY: each method has the signature of an AppKit action.
    impl Controller {
        #[unsafe(method(statusClicked:))]
        fn status_clicked(&self, _sender: Option<&AnyObject>) {
            if self.menu_requested() {
                self.show_menu();
            } else {
                self.toggle();
            }
        }

        #[unsafe(method(toggle:))]
        fn toggle_action(&self, _sender: &NSMenuItem) {
            self.toggle();
        }

        /// A "Keep Awake" preset; the item's tag is its minutes.
        #[unsafe(method(keepFor:))]
        fn keep_for(&self, sender: &NSMenuItem) {
            self.start_for(minutes_of(sender));
        }

        /// A "Clicking the Icon Turns On" preset; the tag is its minutes.
        #[unsafe(method(clickFor:))]
        fn click_for(&self, sender: &NSMenuItem) {
            settings::set_click_minutes(minutes_of(sender));
        }

        #[unsafe(method(toggleScreen:))]
        fn toggle_screen(&self, _sender: &NSMenuItem) {
            settings::flip_let_screen_sleep();
            // Apply the new mode to a running session, keeping its end time.
            if let Some(s) = self.engine().status().session {
                self.start(s.until);
            }
        }

        #[unsafe(method(toggleAtLaunch:))]
        fn toggle_at_launch(&self, _sender: &NSMenuItem) {
            settings::flip_activate_at_launch();
        }

        #[unsafe(method(toggleAtLogin:))]
        fn toggle_at_login(&self, _sender: &NSMenuItem) {
            settings::flip_open_at_login();
        }

        #[unsafe(method(about:))]
        fn about(&self, _sender: &NSMenuItem) {
            let app = NSApplication::sharedApplication(self.mtm());
            app.activate();
            app.orderFrontStandardAboutPanel(None);
        }

        #[unsafe(method(openTriggers:))]
        fn open_triggers(&self, _sender: &NSMenuItem) {
            let mtm = self.mtm();
            let mut prefs = self.ivars().prefs.borrow_mut();
            let p = prefs.get_or_insert_with(|| Prefs::open(&self.ivars().rules.borrow(), self, mtm));
            let app = NSApplication::sharedApplication(mtm);
            app.activate();
            p.window.makeKeyAndOrderFront(None);
        }

        #[unsafe(method(saveTriggers:))]
        fn save_triggers(&self, _sender: Option<&AnyObject>) {
            let rules = match self.ivars().prefs.borrow().as_ref().map(Prefs::read) {
                Some(Ok(rules)) => rules,
                Some(Err(problem)) => {
                    if let Some(p) = self.ivars().prefs.borrow().as_ref() {
                        p.problem.setStringValue(&NSString::from_str(&problem));
                    }
                    return;
                }
                None => return,
            };
            if let Err(e) = triggers::save(&rules) {
                *self.ivars().error.borrow_mut() = Some(format!("Couldn't save triggers: {e}"));
            }
            *self.ivars().rules.borrow_mut() = rules;
            self.close_triggers();
            self.evaluate();
        }

        #[unsafe(method(cancelTriggers:))]
        fn cancel_triggers(&self, _sender: Option<&AnyObject>) {
            self.close_triggers();
        }

        /// Any watched app launched or quit, or the Mac woke.
        #[unsafe(method(worldChanged:))]
        fn world_changed(&self, _note: &NSNotification) {
            self.evaluate();
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: &NSMenuItem) {
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }
    }
);

thread_local! {
    /// The one controller, reachable from blocks run on the main queue.
    static CONTROLLER: OnceCell<Retained<Controller>> = const { OnceCell::new() };
}

/// Refreshes the controller on the main thread if `tick` is still current
/// (or always, for `None`). Callable from any thread.
fn refresh_on_main(tick: Option<u64>, after: Option<DispatchTime>) {
    let work = move || {
        CONTROLLER.with(|c| {
            if let Some(c) = c.get()
                && tick.is_none_or(|t| t == c.ivars().tick.get())
            {
                c.refresh();
            }
        });
    };
    match after {
        Some(when) => {
            let _ = DispatchQueue::main().after(when, work);
        }
        None => DispatchQueue::main().exec_async(work),
    }
}

fn minutes_of(item: &NSMenuItem) -> u64 {
    u64::try_from(item.tag()).unwrap_or(0)
}

impl Controller {
    fn new(mtm: MainThreadMarker, engine: Engine) -> Retained<Self> {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let icons = Icons {
            off: symbol(&["shoe", "figure.stand"], "Marathon is off"),
            on: symbol(&["figure.run"], "Marathon is on"),
            timed: symbol(&["stopwatch", "timer"], "Marathon is on with a timer"),
            trigger: symbol(
                &["flag.checkered", "flag"],
                "Marathon is on because of a trigger",
            ),
        };
        let this = Self::alloc(mtm).set_ivars(Ivars {
            engine,
            item,
            icons,
            tick: Cell::new(0),
            error: RefCell::new(None),
            rules: RefCell::new(triggers::load()),
            battery_low: Cell::new(false),
            schedule_tick: Cell::new(0),
            prefs: RefCell::new(None),
        });
        // SAFETY: NSObject's init has this signature.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        if let Some(button) = this.ivars().item.button(mtm) {
            // SAFETY: `this` lives for the whole process (it is kept in
            // CONTROLLER), and the selector is implemented above.
            unsafe {
                button.setTarget(Some(&this));
                button.setAction(Some(sel!(statusClicked:)));
            }
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
            button.setImagePosition(NSCellImagePosition::ImageLeft);
        }
        this
    }

    fn engine(&self) -> &Engine {
        &self.ivars().engine
    }

    fn menu_requested(&self) -> bool {
        let Some(event) = NSApplication::sharedApplication(self.mtm()).currentEvent() else {
            return false;
        };
        event.r#type() == NSEventType::RightMouseUp
            || event
                .modifierFlags()
                .intersects(NSEventModifierFlags::Option | NSEventModifierFlags::Control)
    }

    fn toggle(&self) {
        self.ivars().error.take();
        if self.engine().status().active {
            self.engine().stop();
        } else {
            self.start_for(settings::click_minutes());
        }
    }

    /// Starts a session from the menu; `minutes` 0 means no end time.
    fn start_for(&self, minutes: u64) {
        let until = match minutes {
            0 => Until::Indefinite,
            m => Until::For(Duration::from_secs(m * 60)),
        };
        self.start(until.resolve(Timestamp::now(), &TimeZone::system()));
    }

    fn start(&self, until: Option<Timestamp>) {
        let req = Request::On {
            mode: settings::mode(),
            until,
            source: "menu".into(),
        };
        let error = self.engine().handle(req).err();
        *self.ivars().error.borrow_mut() = error.map(|e| format!("Couldn't turn on: {e}"));
        self.refresh();
    }

    /// Updates the icon, countdown and tooltip, and schedules the next
    /// countdown tick for when the shown minute changes.
    fn refresh(&self) {
        let status = self.engine().status();
        let tick = self.ivars().tick.get().wrapping_add(1);
        self.ivars().tick.set(tick);
        let Some(button) = self.ivars().item.button(self.mtm()) else {
            return;
        };
        let icons = &self.ivars().icons;
        let remaining = status
            .session
            .as_ref()
            .and_then(|s| s.remaining(Timestamp::now()));
        let (icon, label) = match (&status.session, remaining, &status.trigger) {
            (Some(_), Some(left), _) => (&icons.timed, countdown(left)),
            (Some(_), None, _) => (&icons.on, String::new()),
            (None, _, Some(_)) => (&icons.trigger, String::new()),
            (None, _, None) => (&icons.off, String::new()),
        };
        button.setImage(icon.as_deref());
        button.setTitle(&NSString::from_str(&label));
        button.setToolTip(Some(&NSString::from_str(&self.headline(&status))));

        if let Some(left) = remaining {
            // Redraw just after the shown (rounded-up) minute changes.
            let wait = next_minute_change(left) + Duration::from_millis(50);
            let nanos = i64::try_from(wait.as_nanos()).unwrap_or(i64::MAX);
            refresh_on_main(Some(tick), Some(DispatchTime::WALLTIME_NOW.time(nanos)));
        }
    }

    fn show_menu(&self) {
        let menu = self.build_menu();
        let item = &self.ivars().item;
        item.setMenu(Some(&menu));
        if let Some(button) = item.button(self.mtm()) {
            // SAFETY: a plain performClick on our own status item button.
            unsafe { button.performClick(None) };
        }
        item.setMenu(None);
    }

    fn build_menu(&self) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let status = self.engine().status();
        let click = settings::click_minutes();
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);

        let headline = self.item(&self.headline(&status), None);
        headline.setEnabled(false);
        menu.addItem(&headline);
        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let toggle_title = match (status.active, click) {
            (true, _) => "Turn Off".to_string(),
            (false, 0) => "Turn On".to_string(),
            (false, m) => format!("Turn On for {}", preset_label(m)),
        };
        menu.addItem(&self.item(&toggle_title, Some(sel!(toggle:))));
        menu.addItem(&self.presets("Keep Awake", sel!(keepFor:), None));
        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let screen = self.check(
            "Let Screen Turn Off",
            sel!(toggleScreen:),
            settings::let_screen_sleep(),
        );
        screen.setToolTip(Some(ns_string!(
            "Keep the Mac awake but let the screen turn off as usual."
        )));
        menu.addItem(&screen);
        menu.addItem(&self.presets("Clicking the Icon Turns On", sel!(clickFor:), Some(click)));
        menu.addItem(&self.check(
            "Turn On When Marathon Opens",
            sel!(toggleAtLaunch:),
            settings::activate_at_launch(),
        ));
        let triggers = self.item("Triggers…", Some(sel!(openTriggers:)));
        triggers.setKeyEquivalent(ns_string!(","));
        menu.addItem(&triggers);
        menu.addItem(&self.check(
            "Open at Login",
            sel!(toggleAtLogin:),
            settings::open_at_login(),
        ));
        menu.addItem(&NSMenuItem::separatorItem(mtm));

        menu.addItem(&self.item("About Marathon", Some(sel!(about:))));
        let quit = self.item("Quit Marathon", Some(sel!(quit:)));
        quit.setKeyEquivalent(ns_string!("q"));
        menu.addItem(&quit);
        menu
    }

    /// Runs the rules on the current world and applies the verdict, then
    /// arms a timer for the schedule's next start or end.
    fn evaluate(&self) {
        let rules = self.ivars().rules.borrow().clone();
        let world = triggers::world(&rules);
        let verdict = rules.evaluate(&world);
        let low = matches!(verdict, Verdict::BatteryLow(_));
        let result = match verdict {
            Verdict::Hold(reason) => self.engine().set_rule(Some(RuleHold {
                mode: rules.mode,
                reason,
            })),
            Verdict::Idle => self.engine().set_rule(None),
            // Act once, when the charge first drops below the line, so the
            // user can still turn Marathon on by hand afterwards.
            Verdict::BatteryLow(pct) => {
                if !self.ivars().battery_low.get() {
                    self.engine().stop();
                    *self.ivars().error.borrow_mut() =
                        Some(format!("Turned off: battery at {pct}%"));
                }
                self.engine().set_rule(None)
            }
        };
        self.ivars().battery_low.set(low);
        if let Err(e) = result {
            *self.ivars().error.borrow_mut() = Some(format!("A trigger couldn't turn on: {e}"));
        }

        let tick = self.ivars().schedule_tick.get().wrapping_add(1);
        self.ivars().schedule_tick.set(tick);
        let tz = TimeZone::system();
        let next = rules
            .schedule
            .as_ref()
            .and_then(|s| s.next_edge(world.now))
            .and_then(|edge| tz.to_timestamp(edge).ok());
        if let Some(at) = next {
            let nanos = i64::try_from(at.duration_since(Timestamp::now()).as_nanos())
                .unwrap_or(i64::MAX)
                .max(0);
            let _ =
                DispatchQueue::main().after(DispatchTime::WALLTIME_NOW.time(nanos), move || {
                    CONTROLLER.with(|c| {
                        if let Some(c) = c.get()
                            && c.ivars().schedule_tick.get() == tick
                        {
                            c.evaluate();
                        }
                    });
                });
        }
    }

    fn close_triggers(&self) {
        if let Some(p) = self.ivars().prefs.borrow_mut().take() {
            p.window.close();
        }
    }

    /// Re-evaluates on app launch and quit, wake, power and display changes.
    fn watch_world(&self) {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: the controller lives for the whole process, and
        // `worldChanged:` takes one NSNotification.
        unsafe {
            for name in [
                NSWorkspaceDidLaunchApplicationNotification,
                NSWorkspaceDidTerminateApplicationNotification,
                NSWorkspaceDidWakeNotification,
            ] {
                center.addObserver_selector_name_object(
                    self,
                    sel!(worldChanged:),
                    Some(name),
                    None,
                );
            }
        }
        fn evaluate_now() {
            CONTROLLER.with(|c| {
                if let Some(c) = c.get() {
                    c.evaluate();
                }
            });
        }
        marathon_sensors::watch_power(evaluate_now);
        marathon_sensors::watch_displays(evaluate_now);
    }

    /// The first line of the menu and the tooltip: the last error, if any,
    /// else what Marathon is doing.
    fn headline(&self, status: &Status) -> String {
        if let Some(e) = self.ivars().error.borrow().as_ref() {
            return e.clone();
        }
        match (
            &status.session,
            status.time_left(&TimeZone::system()),
            &status.trigger,
        ) {
            (Some(s), Some(when), _) => format!("{}: {when}", s.mode.describe()),
            (None, _, Some(t)) => format!("On by itself while {t}"),
            _ => match &status.paused_trigger {
                Some(p) => format!("Off; the trigger \"{p}\" is paused until that changes"),
                None => "Marathon is off: your Mac sleeps normally".into(),
            },
        }
    }

    /// A menu item that sends `action` to this controller.
    fn item(&self, title: &str, action: Option<Sel>) -> Retained<NSMenuItem> {
        // SAFETY: every action is implemented by this controller, which
        // lives for the whole process.
        unsafe {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm()),
                &NSString::from_str(title),
                action,
                ns_string!(""),
            );
            item.setTarget(Some(self));
            item
        }
    }

    fn check(&self, title: &str, action: Sel, on: bool) -> Retained<NSMenuItem> {
        let item = self.item(title, Some(action));
        item.setState(if on {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        item
    }

    /// An item whose submenu lists the duration presets; each preset's tag
    /// is its minutes, and the one equal to `checked` gets a check mark.
    fn presets(&self, title: &str, action: Sel, checked: Option<u64>) -> Retained<NSMenuItem> {
        let sub = NSMenu::new(self.mtm());
        sub.setAutoenablesItems(false);
        for &m in &PRESETS {
            let item = self.check(&preset_label(m), action, checked == Some(m));
            item.setTag(isize::try_from(m).unwrap_or(0));
            sub.addItem(&item);
        }
        let item = self.item(title, None);
        item.setSubmenu(Some(&sub));
        item
    }
}

/// The first SF Symbol in `names` this macOS has, as a template image.
fn symbol(names: &[&str], description: &str) -> Option<Retained<NSImage>> {
    let description = NSString::from_str(description);
    names.iter().find_map(|n| {
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(n),
            Some(&description),
        )?;
        image.setTemplate(true);
        Some(image)
    })
}

/// Menu bar countdown: `1:05` for an hour or more, else `45m`; minutes
/// rounded up so it never shows 0 while time is left.
fn countdown(left: Duration) -> String {
    let minutes = shown_minutes(left);
    if minutes >= 60 {
        format!(" {}:{:02}", minutes / 60, minutes % 60)
    } else {
        format!(" {minutes}m")
    }
}

fn shown_minutes(left: Duration) -> u64 {
    left.as_millis().div_ceil(60_000) as u64
}

/// How long until `shown_minutes` drops by one.
fn next_minute_change(left: Duration) -> Duration {
    let next = Duration::from_secs(shown_minutes(left).saturating_sub(1) * 60);
    left.saturating_sub(next)
}

fn main() {
    let mtm = MainThreadMarker::new().expect("runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let engine = Engine::new(Holder::App, Box::new(|_| refresh_on_main(None, None)));
    match Server::take_over(&engine) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return,
        Err(e) => eprintln!("Marathon: the CLI won't be able to reach the app: {e}"),
    }
    let controller = Controller::new(mtm, engine.clone());
    CONTROLLER.with(|c| {
        let _ = c.set(controller.clone());
    });
    if settings::activate_at_launch() && !engine.status().active {
        controller.start_for(settings::click_minutes());
    }
    controller.watch_world();
    controller.evaluate();
    controller.refresh();
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_rounds_up() {
        let s = Duration::from_secs;
        assert_eq!(countdown(s(1)), " 1m");
        assert_eq!(countdown(s(60)), " 1m");
        assert_eq!(countdown(Duration::from_millis(60_500)), " 2m");
        assert_eq!(countdown(s(3599)), " 1:00");
        assert_eq!(countdown(s(3900)), " 1:05");
    }

    #[test]
    fn ticks_when_the_shown_minute_changes() {
        let ms = Duration::from_millis;
        assert_eq!(next_minute_change(ms(120_900)), ms(900));
        assert_eq!(next_minute_change(ms(120_000)), ms(60_000));
        assert_eq!(next_minute_change(ms(30_000)), ms(30_000));
    }
}
