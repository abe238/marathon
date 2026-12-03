//! `marathon`: keep your Mac awake from the command line.
//!
//! `on` and `off` talk to whoever is serving: the menu bar app if it is
//! running, otherwise a small background holder this command starts and
//! that exits by itself once the session ends.

use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use marathon_core::protocol::{Holder, Request, Status};
use marathon_core::{Mode, TimeZone, Timestamp, Until, format_remaining};
use marathon_engine::Engine;
use marathon_engine::ipc::{self, Server};
use marathon_power::Assertion;

const HELP: &str = "\
marathon: keep your Mac awake

USAGE:
  marathon on [DURATION] [-s]   Stay awake, for DURATION if given
  marathon off                  Let the Mac sleep normally again
  marathon toggle [DURATION]    On if off, off if on
  marathon status [--json]      Show what is keeping the Mac awake
  marathon [-s] -- COMMAND...   Stay awake while COMMAND runs

DURATION:
  2h, 45m, 1h30m, 90 (minutes), 30s, 17:30, until 5:30pm, forever

OPTIONS:
  -s, --system    Keep only the system awake; the display may sleep
  -d, --display   Keep the display on too (the default)
  -h, --help      Show this help
  -V, --version   Show the version
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(args) {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("marathon: {msg}");
            ExitCode::from(2)
        }
    }
}

fn run(args: Vec<String>) -> Result<ExitCode, String> {
    let (args, command) = match args.iter().position(|a| a == "--") {
        Some(i) => (args[..i].to_vec(), Some(args[i + 1..].to_vec())),
        None => (args, None),
    };
    let mut mode = Mode::Display;
    let mut json = false;
    let mut words = Vec::new();
    for a in &args {
        match a.as_str() {
            "-s" | "--system" => mode = Mode::System,
            "-d" | "--display" => mode = Mode::Display,
            "--json" => json = true,
            "-h" | "--help" | "help" => {
                print!("{HELP}");
                return Ok(ExitCode::SUCCESS);
            }
            "-V" | "--version" => {
                println!("marathon {}", env!("CARGO_PKG_VERSION"));
                return Ok(ExitCode::SUCCESS);
            }
            "__serve" => serve(),
            s if s.starts_with('-') => return Err(format!("unknown option {s}; see --help")),
            _ => words.push(a.as_str()),
        }
    }
    if let Some(command) = command {
        if !words.is_empty() {
            return Err("put options before `--` and the command after it".into());
        }
        return run_command(mode, &command);
    }
    let (verb, rest) = words
        .split_first()
        .map_or(("status", &[][..]), |(v, r)| (*v, r));
    let status = match verb {
        "on" | "start" => turn_on(mode, rest)?,
        "off" | "stop" => no_extra(rest).and_then(|()| turn_off())?,
        "toggle" => match current()? {
            Some(s) if s.active => turn_off()?,
            _ => turn_on(mode, rest)?,
        },
        "status" => no_extra(rest)
            .and_then(|()| current())?
            .unwrap_or_else(idle),
        other => return Err(format!("unknown command {other:?}; see --help")),
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&status).map_err(|e| e.to_string())?
        );
    } else {
        println!("{}", describe(&status));
    }
    Ok(ExitCode::SUCCESS)
}

fn no_extra(rest: &[&str]) -> Result<(), String> {
    match rest.first() {
        None => Ok(()),
        Some(w) => Err(format!("unexpected {w:?}")),
    }
}

fn turn_on(mode: Mode, rest: &[&str]) -> Result<Status, String> {
    let until = if rest.is_empty() {
        None
    } else {
        Until::parse(&rest.join(" "))
            .map_err(|e| e.to_string())?
            .resolve(Timestamp::now(), &TimeZone::system())
    };
    let req = Request::On {
        mode,
        until,
        source: "cli".into(),
    };
    match ipc::request(&req) {
        Err(e) if ipc::is_no_server(&e) => {
            start_holder()?;
            send(&req)
        }
        other => other.map_err(io_err)?,
    }
}

fn turn_off() -> Result<Status, String> {
    Ok(match ipc::request(&Request::Off) {
        Err(e) if ipc::is_no_server(&e) => idle(),
        other => other.map_err(io_err)??,
    })
}

/// The server's status, or `None` when nothing is serving.
fn current() -> Result<Option<Status>, String> {
    match ipc::request(&Request::Status) {
        Err(e) if ipc::is_no_server(&e) => Ok(None),
        other => other.map_err(io_err)?.map(Some),
    }
}

fn send(req: &Request) -> Result<Status, String> {
    ipc::request(req).map_err(io_err)?
}

fn io_err(e: std::io::Error) -> String {
    format!("can't reach the Marathon service: {e}")
}

fn idle() -> Status {
    Status {
        active: false,
        mode: None,
        started: None,
        until: None,
        remaining_secs: None,
        source: None,
        holder: Holder::Cli,
        pid: 0,
    }
}

/// Starts the background holder and waits until it answers.
fn start_holder() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Command::new(exe)
        .arg("__serve")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("can't start the background holder: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match ipc::request(&Request::Status) {
            Ok(_) => return Ok(()),
            Err(e) if ipc::is_no_server(&e) => thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(io_err(e)),
        }
    }
    Err("the background holder did not start".into())
}

/// The hidden `__serve` mode: hold sessions for the CLI until idle.
fn serve() -> ! {
    let (tx, rx) = mpsc::channel::<bool>();
    let tx = Mutex::new(tx);
    let engine = Engine::new(
        Holder::Cli,
        Box::new(move |s| {
            let _ = tx.lock().map(|tx| tx.send(s.active));
        }),
    );
    // If another process already serves, the client will reach that one.
    let Ok(server) = Server::start(engine.clone(), false) else {
        std::process::exit(0)
    };
    // Give the client that started us time to send its first request.
    let mut wait = Some(Duration::from_secs(5));
    loop {
        let active = match wait.take() {
            Some(t) => rx.recv_timeout(t).ok(),
            None => rx.recv().ok(),
        };
        if active != Some(true) {
            server.quiesce(|| {
                if !engine.status().active {
                    std::process::exit(0)
                }
            });
        }
    }
}

fn run_command(mode: Mode, argv: &[String]) -> Result<ExitCode, String> {
    let (program, args) = argv.split_first().ok_or("give a command after `--`")?;
    let name = format!(
        "Marathon (command): {} while `{}` runs",
        match mode {
            Mode::Display => "display and system awake",
            Mode::System => "system awake",
        },
        argv.join(" ")
    );
    // Held until this process exits, however it exits.
    let _held = Assertion::new(mode.assertion_type(), &name).map_err(|e| e.to_string())?;
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("can't run {program}: {e}"))?;
    Ok(ExitCode::from(exit_code(status)))
}

fn exit_code(status: std::process::ExitStatus) -> u8 {
    use std::os::unix::process::ExitStatusExt;
    match (status.code(), status.signal()) {
        (Some(c), _) => c as u8,
        (None, Some(sig)) => 128u8.saturating_add(sig as u8),
        _ => 1,
    }
}

fn describe(s: &Status) -> String {
    if !s.active {
        return "Off: your Mac sleeps normally.".into();
    }
    let what = match s.mode {
        Some(Mode::System) => "system awake, display may sleep",
        _ => "display and system awake",
    };
    let when = match (s.remaining_secs, s.until) {
        (Some(secs), Some(until)) => format!(
            "{} left, until {}",
            format_remaining(Duration::from_secs(secs)),
            TimeZone::system().to_datetime(until).strftime("%H:%M")
        ),
        _ => "no end time".into(),
    };
    let by = match s.holder {
        Holder::App => "the Marathon app".into(),
        Holder::Cli => format!("background holder, pid {}", s.pid),
    };
    format!("On ({what}): {when}. Held by {by}.")
}
