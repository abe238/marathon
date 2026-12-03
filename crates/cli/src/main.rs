//! `marathon`: keep your Mac awake from the command line.
//!
//! `on` and `off` talk to whoever is serving: the menu bar app if it is
//! running, otherwise a small background holder this command starts and
//! that exits by itself once the session ends.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use marathon_core::protocol::{Holder, Reply, Request, Status, from_line, to_line};
use marathon_core::{Mode, TimeZone, Timestamp, Until};
use marathon_engine::Engine;
use marathon_engine::ipc::{self, Server};
use marathon_power::Assertion;

const HELP: &str = "\
marathon: keep your Mac awake.

COMMANDS
  marathon on [FOR]       Keep the Mac awake. With FOR, it stops by itself after
                          that long or at that time. Without FOR, it stays on
                          until you run `marathon off`.
  marathon off            Stop keeping the Mac awake; it sleeps normally again.
  marathon toggle [FOR]   Flip it: turn on if it is off, off if it is on.
                          Handy for a single keyboard shortcut.
  marathon status         Say whether Marathon is on, how long is left, and
                          what holds it. Add --json for scripts.
  marathon -- COMMAND     Keep the Mac awake only while COMMAND runs.

FOR (how long)
  45m, 2h, 1h30m, 30s, 90       a length of time (a bare number is minutes)
  17:30, 5:30pm, until 6pm      a clock time (tomorrow if already past today)
  forever                       no end time (same as leaving FOR out)

OPTIONS
  -s, --display-sleep-ok   Let the screen turn off as usual and only stop the
                           Mac itself from sleeping. Good for downloads and
                           builds. Without it, the screen stays on too.
      --json               With status: print JSON instead of a sentence.
  -h, --help               Show this help, or `marathon help on` for one command.
  -V, --version            Show the version.

EXAMPLES
  marathon on                    awake until you run `marathon off`
  marathon on 2h                 awake for 2 hours
  marathon on until 6pm          awake until 6 PM
  marathon on 2h -s              2 hours, and the screen may turn off
  marathon -s -- ./backup.sh     awake while the backup runs
  marathon off
";

/// Help for one command, for `marathon help CMD` and `marathon CMD --help`.
fn command_help(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "on" | "start" => {
            "\
marathon on [FOR] [-s]

Keep the Mac awake. Without FOR it stays on until `marathon off`. With FOR it
stops by itself: FOR is a length (45m, 2h, 1h30m, 90 for minutes) or a clock
time (17:30, 5:30pm, until 6pm). Running `on` again replaces the current
session. With -s / --display-sleep-ok the screen may turn off as usual; only
the Mac itself is kept from sleeping.

  marathon on 2h
  marathon on until 6pm -s
"
        }
        "off" | "stop" => {
            "\
marathon off

Stop keeping the Mac awake. It sleeps normally again. Does nothing if
Marathon is already off.
"
        }
        "toggle" => {
            "\
marathon toggle [FOR] [-s]

If Marathon is on, turn it off. If it is off, turn it on (for FOR, if given).
One command for both, so it fits a single keyboard shortcut.
"
        }
        "status" => {
            "\
marathon status [--json]

Say whether Marathon is on, what it keeps awake, how long is left, and which
process holds it (the menu bar app or a background helper). With --json,
print the same as JSON for scripts. Running plain `marathon` does the same.
"
        }
        "--" | "run" => {
            "\
marathon [-s] -- COMMAND [ARGS...]

Keep the Mac awake while COMMAND runs, then stop. Marathon exits with
COMMAND's exit code, and if Marathon is killed the Mac can sleep again.

  marathon -- cargo build
  marathon -s -- rsync -a ~/Photos /Volumes/Backup
"
        }
        _ => return None,
    })
}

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
    let mut help = false;
    let mut words = Vec::new();
    for a in &args {
        match a.as_str() {
            "-s" | "--display-sleep-ok" => mode = Mode::System,
            "--json" => json = true,
            "-h" | "--help" => help = true,
            "-V" | "--version" => {
                println!("marathon {}", env!("CARGO_PKG_VERSION"));
                return Ok(ExitCode::SUCCESS);
            }
            "__serve" => serve(args.get(1).map(String::as_str)),
            s if s.starts_with('-') => return Err(format!("unknown option {s}; see --help")),
            _ => words.push(a.as_str()),
        }
    }
    if help || words.first() == Some(&"help") {
        let topic = match words.as_slice() {
            ["help", cmd, ..] => Some(*cmd),
            [cmd, ..] if *cmd != "help" => Some(*cmd),
            _ if command.is_some() => Some("--"),
            _ => None,
        };
        print!("{}", topic.and_then(command_help).unwrap_or(HELP));
        return Ok(ExitCode::SUCCESS);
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
    let server = match Server::start(engine.clone(), Duration::ZERO) {
        Ok(server) => server,
        // Another process started serving first: pass the request on.
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => reply_and_exit(forward(&req)),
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

/// Sends `req` to the process that won the race to serve, waiting briefly
/// for it to finish binding its socket.
fn forward(req: &Request) -> Reply {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match ipc::request(req) {
            Err(e) if ipc::is_no_server(&e) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(e) => return Err(format!("can't reach the Marathon service: {e}")),
            Ok(reply) => return reply,
        }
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
    if !s.active {
        let mut text = String::from("Off: your Mac sleeps normally.");
        if let Some(p) = &s.paused_trigger {
            text += &format!(" The trigger \"{p}\" is paused until that changes.");
        }
        if let Some(pct) = s.battery_low {
            text += &format!(" Marathon turned off at {pct}% battery to save power.");
        }
        return text;
    }
    let mut what = Vec::new();
    if let (Some(session), Some(when)) = (&s.session, s.time_left(&TimeZone::system())) {
        what.push(format!("{}, {when}", session.mode.describe()));
    }
    if let Some(t) = &s.trigger {
        what.push(format!("a trigger: {t}"));
    }
    if what.is_empty() {
        what.push("details unreadable; is the app a different version?".into());
    }
    let by = match (s.holder, s.pid) {
        (Some(Holder::App), _) => "the Marathon menu bar app".into(),
        (_, Some(pid)) => format!("a background helper (pid {pid})"),
        _ => "an unknown process".into(),
    };
    format!("On ({}). Held by {by}.", what.join("; and "))
}
