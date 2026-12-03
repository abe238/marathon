//! Marathon's menu bar app. A thin AppKit layer over `marathon-engine`:
//! click the icon to toggle, right-click (or Option/Control-click) for
//! the menu. The `marathon` CLI talks to this app over the engine's socket.

mod settings;

use std::cell::{Cell, OnceCell};
use std::io;
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchTime};
use marathon_core::protocol::{Holder, Request, Status};
use marathon_core::{Session, TimeZone, Timestamp, format_clock, format_remaining};
use marathon_engine::Engine;
use marathon_engine::ipc::{self, Server};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSCellImagePosition, NSControlStateValueOff,
    NSControlStateValueOn, NSEventModifierFlags, NSEventType, NSImage, NSMenu, NSMenuItem,
    NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSString, ns_string};

use settings::{PRESETS, Settings, preset_label};

// Menu item tags; the action handler dispatches on them.
const TAG_TOGGLE: isize = 1;
const TAG_KEEP_FOR: isize = 100; // + preset index
const TAG_SCREEN: isize = 200;
const TAG_CLICK_FOR: isize = 300; // + preset index
const TAG_AT_LAUNCH: isize = 400;
const TAG_AT_LOGIN: isize = 401;
const TAG_ABOUT: isize = 900;
const TAG_QUIT: isize = 999;

struct Ivars {
    engine: Engine,
    item: Retained<NSStatusItem>,
    /// Bumped on every refresh so stale countdown ticks do nothing.
    tick: Cell<u64>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Controller has no Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Controller;

    // SAFETY: NSObjectProtocol has no safety requirements.
    unsafe impl NSObjectProtocol for Controller {}

    impl Controller {
        // SAFETY: the signature matches an AppKit action method.
        #[unsafe(method(statusClicked:))]
        fn status_clicked(&self, _sender: Option<&AnyObject>) {
            if self.menu_requested() {
                self.show_menu();
            } else {
                self.toggle();
            }
        }

        // SAFETY: the signature matches an AppKit action method.
        #[unsafe(method(menuAction:))]
        fn menu_action(&self, sender: &NSMenuItem) {
            self.handle_tag(sender.tag());
        }
    }
);

thread_local! {
    /// The one controller, reachable from blocks run on the main queue.
    static CONTROLLER: OnceCell<Retained<Controller>> = const { OnceCell::new() };
}

/// Runs `f` with the controller on the main thread, from any thread.
fn on_main(f: impl FnOnce(&Controller) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        CONTROLLER.with(|c| {
            if let Some(c) = c.get() {
                f(c);
            }
        });
    });
}

impl Controller {
    fn new(mtm: MainThreadMarker, engine: Engine) -> Retained<Self> {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let this = Self::alloc(mtm).set_ivars(Ivars {
            engine,
            item,
            tick: Cell::new(0),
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
            button.sendActionOn(
                objc2_app_kit::NSEventMask::LeftMouseUp | objc2_app_kit::NSEventMask::RightMouseUp,
            );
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
        if self.engine().status().active {
            self.engine().stop();
        } else {
            self.start_for(Settings::click_minutes());
        }
    }

    /// Starts a session from the menu; `minutes` 0 means no end time.
    fn start_for(&self, minutes: u64) {
        let now = Timestamp::now();
        let until = (minutes > 0).then(|| {
            now.checked_add(Duration::from_secs(minutes * 60))
                .unwrap_or(Timestamp::MAX)
        });
        self.start(until);
    }

    fn start(&self, until: Option<Timestamp>) {
        let session = Session {
            mode: Settings::mode(),
            started: Timestamp::now(),
            until,
            source: "menu".into(),
        };
        if let Err(e) = self.engine().start(session) {
            eprintln!("Marathon: can't keep the Mac awake: {e}");
        }
    }

    fn handle_tag(&self, tag: isize) {
        let preset = |base: isize| PRESETS.get(usize::try_from(tag - base).ok()?).copied();
        match tag {
            TAG_TOGGLE => self.toggle(),
            TAG_SCREEN => {
                Settings::set_let_screen_sleep(!Settings::let_screen_sleep());
                // Apply the new mode to a running session, keeping its end time.
                if let Some(s) = self.engine().status().session {
                    self.start(s.until);
                }
            }
            TAG_AT_LAUNCH => Settings::set_activate_at_launch(!Settings::activate_at_launch()),
            TAG_AT_LOGIN => settings::set_open_at_login(!settings::open_at_login()),
            TAG_ABOUT => {
                let app = NSApplication::sharedApplication(self.mtm());
                app.activate();
                app.orderFrontStandardAboutPanel(None);
            }
            TAG_QUIT => NSApplication::sharedApplication(self.mtm()).terminate(None),
            t if (TAG_CLICK_FOR..TAG_AT_LAUNCH).contains(&t) => {
                if let Some(m) = preset(TAG_CLICK_FOR) {
                    Settings::set_click_minutes(m);
                }
            }
            t if (TAG_KEEP_FOR..TAG_SCREEN).contains(&t) => {
                if let Some(m) = preset(TAG_KEEP_FOR) {
                    self.start_for(m);
                }
            }
            _ => {}
        }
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
        let (symbols, label): (&[&str], _) = match (&status.session, status.remaining_secs) {
            (None, _) => (&["shoe", "figure.stand"], String::new()),
            (Some(_), None) => (&["figure.run"], String::new()),
            (Some(_), Some(secs)) => (&["stopwatch", "timer"], countdown(secs)),
        };
        button.setImage(symbol(symbols, &describe(&status)).as_deref());
        button.setTitle(&NSString::from_str(&label));
        button.setToolTip(Some(&NSString::from_str(&describe(&status))));

        if let Some(secs) = status.remaining_secs {
            // The label shows whole minutes rounded up; it changes when
            // the remaining seconds cross the next multiple of 60.
            let wait = match secs % 60 {
                0 => 60,
                r => r,
            };
            let delta = i64::try_from(Duration::from_secs(wait).as_nanos()).unwrap_or(i64::MAX);
            let when = DispatchTime::WALLTIME_NOW.time(delta.saturating_add(50_000_000));
            let _ = DispatchQueue::main().after(when, move || {
                CONTROLLER.with(|c| {
                    if let Some(c) = c.get().filter(|c| c.ivars().tick.get() == tick) {
                        c.refresh();
                    }
                });
            });
        }
    }

    fn show_menu(&self) {
        let mtm = self.mtm();
        let menu = self.build_menu();
        let item = &self.ivars().item;
        item.setMenu(Some(&menu));
        if let Some(button) = item.button(mtm) {
            // SAFETY: a plain performClick on our own status item button.
            unsafe { button.performClick(None) };
        }
        item.setMenu(None);
    }

    fn build_menu(&self) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let status = self.engine().status();
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);

        let headline = menu_item(self, &describe(&status), 0);
        headline.setEnabled(false);
        menu.addItem(&headline);
        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let toggle_title = if status.active {
            "Turn Off".to_string()
        } else {
            match Settings::click_minutes() {
                0 => "Turn On".to_string(),
                m => format!("Turn On for {}", preset_label(m)),
            }
        };
        menu.addItem(&menu_item(self, &toggle_title, TAG_TOGGLE));
        menu.addItem(&submenu_item(self, "Keep Awake", TAG_KEEP_FOR, |_| false));
        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let screen = menu_item(self, "Let Screen Turn Off", TAG_SCREEN);
        set_checked(&screen, Settings::let_screen_sleep());
        screen.setToolTip(Some(ns_string!(
            "Keep the Mac awake but let the screen turn off as usual."
        )));
        menu.addItem(&screen);
        let click = Settings::click_minutes();
        menu.addItem(&submenu_item(
            self,
            "Clicking the Icon Turns On",
            TAG_CLICK_FOR,
            |m| m == click,
        ));
        let at_launch = menu_item(self, "Turn On When Marathon Opens", TAG_AT_LAUNCH);
        set_checked(&at_launch, Settings::activate_at_launch());
        menu.addItem(&at_launch);
        let at_login = menu_item(self, "Open at Login", TAG_AT_LOGIN);
        set_checked(&at_login, settings::open_at_login());
        menu.addItem(&at_login);
        menu.addItem(&NSMenuItem::separatorItem(mtm));

        menu.addItem(&menu_item(self, "About Marathon", TAG_ABOUT));
        let quit = menu_item(self, "Quit Marathon", TAG_QUIT);
        quit.setKeyEquivalent(ns_string!("q"));
        menu.addItem(&quit);
        menu
    }
}

fn menu_item(target: &Controller, title: &str, tag: isize) -> Retained<NSMenuItem> {
    let mtm = target.mtm();
    // SAFETY: the action is implemented by `target`, which lives for the
    // whole process.
    let item = unsafe {
        let item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            Some(sel!(menuAction:)),
            ns_string!(""),
        );
        item.setTarget(Some(target));
        item
    };
    item.setTag(tag);
    item
}

/// An item whose submenu lists the duration presets, tagged `base + index`.
fn submenu_item(
    target: &Controller,
    title: &str,
    base: isize,
    checked: impl Fn(u64) -> bool,
) -> Retained<NSMenuItem> {
    let mtm = target.mtm();
    let sub = NSMenu::new(mtm);
    sub.setAutoenablesItems(false);
    for (i, &m) in PRESETS.iter().enumerate() {
        let item = menu_item(target, &preset_label(m), base + i as isize);
        set_checked(&item, checked(m));
        sub.addItem(&item);
    }
    let item = menu_item(target, title, 0);
    // SAFETY: an item with a submenu has no action of its own.
    unsafe { item.setAction(None::<Sel>) };
    item.setSubmenu(Some(&sub));
    item
}

fn set_checked(item: &NSMenuItem, on: bool) {
    item.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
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
fn countdown(secs: u64) -> String {
    let minutes = secs.div_ceil(60);
    if minutes >= 60 {
        format!(" {}:{:02}", minutes / 60, minutes % 60)
    } else {
        format!(" {minutes}m")
    }
}

fn describe(status: &Status) -> String {
    let Some(s) = &status.session else {
        return "Marathon is off: your Mac sleeps normally".into();
    };
    match (status.remaining_secs, s.until) {
        (Some(secs), Some(until)) => format!(
            "{}: {} left, until {}",
            s.mode.describe(),
            format_remaining(Duration::from_secs(secs)),
            format_clock(until, &TimeZone::system())
        ),
        _ => format!("{} until you turn it off", s.mode.describe()),
    }
}

/// Becomes the socket server. If the CLI's background helper is serving,
/// take over its session first (our assertion exists before it lets go),
/// then ask it to stop and wait for its lock.
fn serve(engine: &Engine) -> io::Result<()> {
    match Server::start(engine.clone(), false) {
        Ok(server) => {
            std::mem::forget(server);
            return Ok(());
        }
        Err(e) if e.kind() != io::ErrorKind::WouldBlock => return Err(e),
        Err(_) => {}
    }
    if let Ok(Ok(theirs)) = ipc::request(&Request::Status) {
        if theirs.holder == Some(Holder::App) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Marathon is already running",
            ));
        }
        if let Some(session) = theirs.session {
            engine.start(session)?;
        }
        let _ = ipc::request(&Request::Off);
    }
    let engine = engine.clone();
    std::thread::spawn(move || match Server::start(engine, true) {
        Ok(server) => std::mem::forget(server),
        Err(e) => eprintln!("Marathon: can't take over from the CLI helper: {e}"),
    });
    Ok(())
}

fn main() {
    let mtm = MainThreadMarker::new().expect("runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let engine = Engine::new(Holder::App, Box::new(|_| on_main(|c| c.refresh())));
    if let Err(e) = serve(&engine) {
        if e.kind() == io::ErrorKind::AlreadyExists {
            return;
        }
        eprintln!("Marathon: the CLI won't be able to reach the app: {e}");
    }
    let controller = Controller::new(mtm, engine.clone());
    CONTROLLER.with(|c| {
        let _ = c.set(controller.clone());
    });
    if Settings::activate_at_launch() && !engine.status().active {
        controller.start_for(Settings::click_minutes());
    }
    controller.refresh();
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_rounds_up() {
        assert_eq!(countdown(1), " 1m");
        assert_eq!(countdown(60), " 1m");
        assert_eq!(countdown(61), " 2m");
        assert_eq!(countdown(3599), " 1:00");
        assert_eq!(countdown(3900), " 1:05");
    }
}
