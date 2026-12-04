//! Marathon's menu bar app. A thin AppKit layer over `marathon-engine`:
//! click the icon to toggle, right-click (or Option/Control-click) for
//! the menu. The `marathon` CLI talks to this app over the engine's socket.

mod prefs;
mod settings;
mod triggers;

use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::c_void;
use std::io;
use std::time::Duration;

use dispatch2::{DispatchQoS, DispatchQueue, DispatchTime, GlobalQueueIdentifier};
use marathon_core::ai;
use marathon_core::protocol::{Holder, Request, Status};
use marathon_core::rules::{AI_REASON, Rules};
use marathon_core::{Snapshot, TimeZone, Timestamp, Until};
use marathon_engine::ipc::Server;
use marathon_engine::{Engine, store, walltime_at, walltime_in};
use marathon_sensors::activity;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationWillTerminateNotification,
    NSCellImagePosition, NSControlStateValueOff, NSControlStateValueOn, NSEventMask,
    NSEventModifierFlags, NSEventType, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength, NSWorkspace, NSWorkspaceDidWakeNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSKeyValueObservingOptions, NSNotification, NSNotificationCenter, NSObject,
    NSObjectNSKeyValueObserverRegistration, NSObjectProtocol, NSString, ns_string,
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
    /// Why the last attempt to turn on failed, shown until the next change.
    error: RefCell<Option<String>>,
    /// Why a trigger couldn't hold, until the next evaluation.
    trigger_error: RefCell<Option<String>>,
    rules: RefCell<Rules>,
    /// The schedule edge a timer is armed for; other timers do nothing.
    schedule_edge: Cell<Option<Timestamp>>,
    /// Whether an evaluation is queued, so bursts of events run one.
    evaluation_queued: Cell<bool>,
    prefs: RefCell<Option<Prefs>>,
    /// AI-aware mode: the activity tracker, why it holds, and a generation
    /// counter so samples from before a restart do nothing.
    ai: RefCell<ai::Watch>,
    ai_working: RefCell<Option<String>>,
    ai_tick: Cell<u64>,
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
            // Apply the new mode to a running session, keeping its end time,
            // and to a trigger hold.
            if let Some(s) = self.engine().status().session {
                self.start(s.until);
            }
            self.evaluate();
        }

        #[unsafe(method(toggleAIAgents:))]
        fn toggle_ai_agents(&self, _sender: &NSMenuItem) {
            self.change_ai(|r| r.ai_agents = !r.ai_agents);
        }

        #[unsafe(method(toggleLocalAI:))]
        fn toggle_local_ai(&self, _sender: &NSMenuItem) {
            self.change_ai(|r| r.ai_local = !r.ai_local);
        }

        /// "Choose Apps…" in the Triggers window.
        #[unsafe(method(chooseApps:))]
        fn choose_apps(&self, _sender: Option<&AnyObject>) {
            if let Some(p) = self.ivars().prefs.borrow().as_ref() {
                p.choose_apps(self.mtm());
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
            // A window closed with its close button is rebuilt from the
            // saved rules, so abandoned edits are gone.
            if !prefs.as_ref().is_some_and(|p| p.window.isVisible()) {
                *prefs = Some(Prefs::open(&self.ivars().rules.borrow(), self, mtm));
            }
            let Some(p) = prefs.as_ref() else { return };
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
            if let Err(e) = self.set_rules(rules) {
                let problem = format!("Couldn't save the triggers: {e}");
                if let Some(p) = self.ivars().prefs.borrow().as_ref() {
                    p.problem.setStringValue(&NSString::from_str(&problem));
                }
                return;
            }
            self.close_triggers_soon();
        }

        #[unsafe(method(cancelTriggers:))]
        fn cancel_triggers(&self, _sender: Option<&AnyObject>) {
            self.close_triggers_soon();
        }

        /// `runningApplications` changed: an app, including a background
        /// one, launched or quit.
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(
            &self,
            _key_path: Option<&NSString>,
            _object: Option<&AnyObject>,
            _change: Option<&AnyObject>,
            _context: *mut c_void,
        ) {
            evaluate_soon();
        }

        /// The Mac woke.
        #[unsafe(method(worldChanged:))]
        fn world_changed(&self, _note: &NSNotification) {
            evaluate_soon();
        }

        /// Quit from the menu: the user is done, so there is nothing to
        /// come back to. Next launch follows the settings.
        #[unsafe(method(quit:))]
        fn quit(&self, _sender: &NSMenuItem) {
            self.engine().discard();
            NSApplication::sharedApplication(self.mtm()).terminate(None);
        }

        /// Any orderly exit (Quit, logout, restart, an update) is not a
        /// crash. The saved state stays, so after a restart Marathon comes
        /// back as it was.
        #[unsafe(method(willTerminate:))]
        fn will_terminate(&self, _note: &NSNotification) {
            let _ = store::remove(&store::launches_path());
        }
    }
);

thread_local! {
    /// The one controller, reachable from blocks run on the main queue.
    static CONTROLLER: OnceCell<Retained<Controller>> = const { OnceCell::new() };
}

/// Runs `f` with the controller on the main thread, right away or at
/// `when`. Callable from any thread.
fn on_main(when: Option<DispatchTime>, f: impl FnOnce(&Controller) + Send + 'static) {
    let work = move || {
        CONTROLLER.with(|c| {
            if let Some(c) = c.get() {
                f(c);
            }
        });
    };
    match when {
        Some(when) => {
            let _ = DispatchQueue::main().after(when, work);
        }
        None => DispatchQueue::main().exec_async(work),
    }
}

/// Re-evaluates the triggers soon; a burst of events (a display plugged
/// in, several apps launching) runs one evaluation. Main thread only.
fn evaluate_soon() {
    CONTROLLER.with(|c| {
        if let Some(c) = c.get()
            && !c.ivars().evaluation_queued.replace(true)
        {
            on_main(Some(walltime_in(Duration::from_millis(100))), |c| {
                c.ivars().evaluation_queued.set(false);
                c.evaluate();
            });
        }
    });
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
            trigger_error: RefCell::new(None),
            rules: RefCell::new(store::load(&store::rules_path()).unwrap_or_default()),
            schedule_edge: Cell::new(None),
            evaluation_queued: Cell::new(false),
            prefs: RefCell::new(None),
            ai: RefCell::default(),
            ai_working: RefCell::new(None),
            ai_tick: Cell::new(0),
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
            on_main(Some(walltime_in(wait)), move |c| {
                if c.ivars().tick.get() == tick {
                    c.refresh();
                }
            });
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
        let rules = self.ivars().rules.borrow().clone();
        for (title, action, on, local) in [
            (
                "Awake While AI Agents Work",
                sel!(toggleAIAgents:),
                rules.ai_agents,
                false,
            ),
            (
                "Awake While Local AI Works",
                sel!(toggleLocalAI:),
                rules.ai_local,
                true,
            ),
        ] {
            let item = self.check(title, action, on);
            item.setToolTip(Some(&NSString::from_str(&ai_tooltip(&rules, local))));
            menu.addItem(&item);
        }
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
        let rules = self.ivars().rules.borrow();
        let world = triggers::world(&rules, self.ivars().ai_working.borrow().is_some());
        let result = self
            .engine()
            .apply(rules.evaluate(&world), settings::mode());
        *self.ivars().trigger_error.borrow_mut() = result
            .err()
            .map(|e| format!("A trigger couldn't turn on: {e}"));

        let tz = TimeZone::system();
        let edge = rules
            .schedule
            .as_ref()
            .and_then(|s| s.next_edge(world.now))
            .and_then(|edge| tz.to_timestamp(edge).ok());
        if edge != self.ivars().schedule_edge.replace(edge)
            && let Some(at) = edge
        {
            on_main(Some(walltime_at(at, Timestamp::now())), move |c| {
                if c.ivars().schedule_edge.get() == Some(at) {
                    c.ivars().schedule_edge.set(None);
                    c.evaluate();
                }
            });
        }
    }

    /// Starts up from the state saved before the last exit: after a crash
    /// or a restart, exactly as it was (the same session and end time, the
    /// same paused triggers). With nothing saved (first launch, or the user
    /// quit), or after repeated crashes, it follows the settings.
    fn resume(&self, saved: Option<Snapshot>, crash_loop: bool) {
        // A session just taken over from the CLI is newer than any file.
        if self.engine().status().active {
            return;
        }
        match saved {
            Some(snap) if !crash_loop => {
                if let Err(e) = self.engine().restore(snap) {
                    *self.ivars().error.borrow_mut() =
                        Some(format!("Couldn't resume the last session: {e}"));
                }
                return;
            }
            Some(_) => {
                *self.ivars().error.borrow_mut() = Some(
                    "Marathon restarted after crashing several times, so it started fresh".into(),
                );
            }
            None => {}
        }
        if settings::activate_at_launch() {
            self.start_for(settings::click_minutes());
        }
    }

    /// Flips an AI-aware category from the menu.
    fn change_ai(&self, change: impl FnOnce(&mut Rules)) {
        let mut rules = self.ivars().rules.borrow().clone();
        change(&mut rules);
        // An open Triggers window shows the change, so its Save keeps it.
        if let Some(p) = self.ivars().prefs.borrow().as_ref() {
            p.set_ai(&rules);
        }
        if let Err(e) = self.set_rules(rules) {
            *self.ivars().error.borrow_mut() = Some(format!("Couldn't save the setting: {e}"));
            self.refresh();
        }
    }

    /// Saves and applies new rules.
    fn set_rules(&self, rules: Rules) -> io::Result<()> {
        store::save(&store::rules_path(), &rules)?;
        self.apply_rules(rules);
        Ok(())
    }

    /// Reloads the triggers after the CLI changed them.
    fn reload_rules(&self) {
        let rules: Rules = store::load(&store::rules_path()).unwrap_or_default();
        if let Some(p) = self.ivars().prefs.borrow().as_ref() {
            p.set_ai(&rules);
        }
        self.apply_rules(rules);
        self.refresh();
    }

    /// Applies new rules.
    fn apply_rules(&self, rules: Rules) {
        let watched = |r: &Rules| (r.ai_agents, r.ai_local);
        let ai_flipped = watched(&self.ivars().rules.borrow()) != watched(&rules);
        let settings = rules.ai_settings();
        *self.ivars().rules.borrow_mut() = rules;
        // A change of categories starts afresh, so a hold from one no
        // longer watched ends; other edits keep the history and grace period.
        if ai_flipped {
            self.restart_ai();
        } else {
            self.ivars().ai.borrow_mut().set_settings(settings);
        }
        self.evaluate();
    }

    /// Starts or stops AI-aware sampling to match the rules.
    fn restart_ai(&self) {
        let ivars = self.ivars();
        ivars.ai_tick.set(ivars.ai_tick.get().wrapping_add(1));
        *ivars.ai.borrow_mut() = ai::Watch::new(ivars.rules.borrow().ai_settings());
        ivars.ai_working.take();
        if ivars.rules.borrow().ai_aware() {
            self.sample_ai_after(Duration::ZERO);
        }
    }

    /// Reads the process table off the main thread after `delay`, then
    /// hands the sample to `ai_sampled`.
    fn sample_ai_after(&self, delay: Duration) {
        let tick = self.ivars().ai_tick.get();
        let queue = DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
            DispatchQoS::Utility,
        ));
        let _ = queue.after(walltime_in(delay), move || {
            let (seen, gpu, cpu) = activity::look();
            on_main(None, move |c| c.ai_sampled(tick, &seen, gpu, cpu));
        });
    }

    fn ai_sampled(&self, tick: u64, seen: &[ai::Seen], gpu: Option<u8>, cpu: Option<ai::CpuTicks>) {
        let ivars = self.ivars();
        if tick != ivars.ai_tick.get() {
            return;
        }
        let first = ivars.ai.borrow().is_new();
        let reason = ivars
            .ai
            .borrow_mut()
            .sample(activity::now(), seen, gpu, cpu);
        let flipped = reason.is_some() != ivars.ai_working.borrow().is_some();
        *ivars.ai_working.borrow_mut() = reason;
        if flipped {
            self.evaluate();
        }
        // The first sample is only a baseline: look again soon.
        self.sample_ai_after(if first {
            Duration::from_secs(3)
        } else {
            ai::SAMPLE_EVERY
        });
    }

    /// Closes the Triggers window once the current action has returned,
    /// since the action's button lives in it.
    fn close_triggers_soon(&self) {
        on_main(None, |c| {
            if let Some(p) = c.ivars().prefs.borrow_mut().take() {
                p.window.close();
            }
        });
    }

    /// Re-evaluates on app launch and quit, wake, power and display changes.
    fn watch_world(&self) {
        let workspace = NSWorkspace::sharedWorkspace();
        // SAFETY: the controller lives for the whole process and implements
        // both `worldChanged:` and the KVO callback.
        unsafe {
            workspace
                .notificationCenter()
                .addObserver_selector_name_object(
                    self,
                    sel!(worldChanged:),
                    Some(NSWorkspaceDidWakeNotification),
                    None,
                );
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                self,
                sel!(willTerminate:),
                Some(NSApplicationWillTerminateNotification),
                None,
            );
            // Launch and quit notifications skip background apps; this
            // key covers every app.
            workspace.addObserver_forKeyPath_options_context(
                self,
                ns_string!("runningApplications"),
                NSKeyValueObservingOptions::empty(),
                std::ptr::null_mut(),
            );
        }
        marathon_sensors::watch_power(evaluate_soon);
        marathon_sensors::watch_displays(evaluate_soon);
    }

    /// The first line of the menu and the tooltip: the last error, if any,
    /// else what Marathon is doing.
    fn headline(&self, status: &Status) -> String {
        let ivars = self.ivars();
        if let Some(e) = ivars
            .error
            .borrow()
            .as_ref()
            .or(ivars.trigger_error.borrow().as_ref())
        {
            return e.clone();
        }
        match (
            &status.session,
            status.time_left(&TimeZone::system()),
            &status.trigger,
        ) {
            (Some(s), Some(when), _) => format!("{}: {when}", s.mode.describe()),
            (None, _, Some(t)) => {
                // Name the AI tool at work, which the trigger leaves out.
                let t = match self.ivars().ai_working.borrow().as_ref() {
                    Some(tool) => t.replace(AI_REASON, tool),
                    None => t.clone(),
                };
                format!("On by itself while {t}")
            }
            _ => match (&status.paused_trigger, status.battery_low) {
                (Some(p), _) => format!("Off; the trigger \"{p}\" is paused until that changes"),
                (None, Some(pct)) => format!("Turned off at {pct}% battery to save power"),
                (None, None) => "Marathon is off: your Mac sleeps normally".into(),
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

/// What an AI-aware category covers and when it lets the Mac sleep.
fn ai_tooltip(rules: &Rules, local: bool) -> String {
    let tools: Vec<_> = ai::labels(local).collect();
    let settings = rules.ai_settings();
    format!(
        "Covers {}, whether installed now or later. The Mac may sleep after {} minutes with AI \
         idle and CPU under {:.0}% (change both under Triggers).",
        tools.join(", "),
        settings.grace.as_secs() / 60,
        settings.idle_cpu * 100.0
    )
}

/// Launches in a row, each crashing within `CLEAN_RUN`, after which
/// Marathon starts from its settings instead of the saved state...
const SAFE_AFTER: usize = 3;
/// ...and after which it stops starting at all.
const GIVE_UP_AFTER: usize = 6;
const CLEAN_RUN: Duration = Duration::from_secs(60);

/// Makes `marathon` work in Terminal for people who dragged the app out
/// of the DMG. Runs once for each place the app is opened from.
fn set_up_command() {
    let Some(helper) = std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .ok()
        .and_then(|exe| Some(exe.parent()?.parent()?.join("Helpers/marathon")))
    else {
        return;
    };
    let done = store::command_setup_path();
    if store::load::<std::path::PathBuf>(&done).as_ref() == Some(&helper) {
        return;
    }
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let shell = std::env::var("SHELL").unwrap_or_default();
    match marathon_core::command::set_up(home.as_ref(), &helper, &shell) {
        Ok(_) => {
            let _ = store::save(&done, &helper);
        }
        Err(e) => eprintln!("Marathon: couldn't set up the marathon command: {e}"),
    }
}

fn main() {
    let mtm = MainThreadMarker::new().expect("runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let (engine, saved) = Engine::with_state_file(
        Holder::App,
        Box::new(|_| on_main(None, Controller::refresh)),
        store::state_path(),
    );
    engine.on_rules_changed(Box::new(|| on_main(None, Controller::reload_rules)));
    match Server::take_over(&engine) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return,
        Err(e) => eprintln!("Marathon: the CLI won't be able to reach the app: {e}"),
    }
    // Crash recovery: launches that crash within a minute add up. A few
    // in a row means something here keeps crashing, so start from the
    // settings rather than the saved state; many means give up (exit 0
    // tells launchd not to try again).
    let launches = store::record_launch(&store::launches_path(), Timestamp::now());
    if launches >= GIVE_UP_AFTER {
        eprintln!("Marathon: crashed {launches} times in a row; not starting again");
        // launchd stops here; opening it by hand later starts it afresh.
        let _ = store::remove(&store::launches_path());
        return;
    }
    let controller = Controller::new(mtm, engine.clone());
    CONTROLLER.with(|c| {
        let _ = c.set(controller.clone());
    });
    settings::migrate_open_at_login();
    controller.resume(saved, launches >= SAFE_AFTER);
    on_main(Some(walltime_in(CLEAN_RUN)), |_| {
        let _ = store::remove(&store::launches_path());
    });
    std::thread::spawn(set_up_command);
    controller.watch_world();
    controller.restart_ai();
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
