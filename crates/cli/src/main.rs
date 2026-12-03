//! `marathon`: keep your Mac awake from the command line.
//!
//! `on` and `off` talk to whoever is serving: the menu bar app if it is
//! running, otherwise a small background holder this command starts and
//! that exits by itself once the session ends.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use marathon_core::protocol::{Holder, Reply, Request, Status, from_line, to_line};
use marathon_core::{Mode, TimeZone, Timestamp, Until, format_clock, format_remaining};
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
            "__serve" => serve(args.get(1).map(String::as_str)),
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
        "toggle" => match ask(&Request::Status)? {
            Some(s) if s.active => turn_off()?,
            _ => turn_on(mode, rest)?,
        },
        "status" => no_extra(rest)
            .and_then(|()| ask(&Request::Status))?
            .unwrap_or_else(Status::idle),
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
    match ask(&req)? {
        Some(status) => Ok(status),
        None => start_holder(&req),
    }
}

fn turn_off() -> Result<Status, String> {
    Ok(ask(&Request::Off)?.unwrap_or_else(Status::idle))
}

/// Sends `req` to the running server; `None` when nothing is serving.
fn ask(req: &Request) -> Result<Option<Status>, String> {
    match ipc::request(req) {
        Err(e) if ipc::is_no_server(&e) => Ok(None),
        Err(e) => Err(format!("can't reach the Marathon service: {e}")),
        Ok(reply) => reply.map(Some),
    }
}

/// Starts the background holder with `req` as its first request and
/// returns its reply, which it writes to the pipe once it is serving.
fn start_holder(req: &Request) -> Result<Status, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe)
        .arg("__serve")
        .arg(to_line(req).trim_end())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("can't start the background holder: {e}"))?;
    let mut line = String::new();
    let out = child
        .stdout
        .take()
        .ok_or("no pipe to the background holder")?;
    BufReader::new(out)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.is_empty() {
        return Err("the background holder exited without answering".into());
    }
    from_line::<Reply>(&line)?
}

/// The hidden `__serve REQUEST` mode: answer `REQUEST`, then keep serving
/// until no session is left.
fn serve(first: Option<&str>) -> ! {
    let reply_and_exit = |reply: Reply| -> ! {
        print!("{}", to_line(&reply));
        let _ = std::io::stdout().flush();
        std::process::exit(0)
    };
    let req = match first.map(from_line::<Request>) {
        Some(Ok(req)) => req,
        Some(Err(e)) => reply_and_exit(Err(e)),
        None => reply_and_exit(Err("__serve needs a request".into())),
    };
    let (tx, rx) = mpsc::channel::<()>();
    let engine = Engine::new(
        Holder::Cli,
        Box::new(move |_| {
            let _ = tx.send(());
        }),
    );
    let server = match Server::start(engine.clone(), false) {
        Ok(server) => server,
        // Another process started serving first: pass the request on.
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
            reply_and_exit(ipc::request(&req).unwrap_or_else(|e| Err(e.to_string())))
        }
        Err(e) => reply_and_exit(Err(format!("can't serve: {e}"))),
    };
    print!("{}", to_line(&engine.handle(req)));
    let _ = std::io::stdout().flush();
    loop {
        server.quiesce(|| {
            if !engine.status().active {
                std::process::exit(0)
            }
        });
        let _ = rx.recv();
    }
}

fn run_command(mode: Mode, argv: &[String]) -> Result<ExitCode, String> {
    let (program, args) = argv.split_first().ok_or("give a command after `--`")?;
    let name = format!(
        "Marathon (command): {} while `{}` runs",
        mode.describe(),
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
    let Some(session) = &s.session else {
        return "Off: your Mac sleeps normally.".into();
    };
    let when = match (s.remaining_secs, session.until) {
        (Some(secs), Some(until)) => format!(
            "{} left, until {}",
            format_remaining(Duration::from_secs(secs)),
            format_clock(until, &TimeZone::system())
        ),
        _ => "no end time".into(),
    };
    let by = match (s.holder, s.pid) {
        (Some(Holder::App), _) => "the Marathon app".into(),
        (_, Some(pid)) => format!("background holder, pid {pid}"),
        _ => "an unknown process".into(),
    };
    format!("On ({}): {when}. Held by {by}.", session.mode.describe())
}
