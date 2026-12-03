# Marathon

Keep your Mac awake: a menu bar app and a `marathon` command, written in Rust.

Marathon holds **one long-lived IOKit power assertion** for as long as a
session runs. (Caffeine recreates its assertion every 10 seconds with an
8 second timeout, so it holds nothing for about 2 of every 10 seconds.)
Deadlines are wall-clock times, so a timer that runs out while the Mac
sleeps ends on wake instead of running long. If Marathon crashes, macOS
releases its assertion, so the Mac can never get stuck awake.

## Menu bar app

Click the icon to turn Marathon on or off. Right-click (or Option/Control-click)
for the menu: keep awake for a preset time, let the screen turn off, choose what
a click does, turn on when Marathon opens, open at login.

| Icon | Meaning |
|---|---|
| Shoe | Off: the Mac sleeps normally |
| Runner | On, no end time |
| Stopwatch + `1:05` / `45m` | On with a timer; minutes left beside the icon |

Install for yourself with `just install`: it builds `Marathon.app`, ad-hoc signs it,
copies it to `~/Applications`, links the CLI to `~/.local/bin/marathon`, and keeps
any running session across the reinstall.

## CLI

```
marathon on                    # keep the Mac awake until `marathon off`
marathon on 2h                 # ...for 2 hours (also 45m, 1h30m, 90 = minutes)
marathon on until 6pm          # ...until a clock time (also 17:30, 5:30pm)
marathon on 2h -s              # -s / --display-sleep-ok: the screen may turn off,
                               #   only the Mac itself is kept from sleeping
marathon off                   # stop; the Mac sleeps normally again
marathon toggle                # on if off, off if on (one shortcut for both)
marathon status [--json]       # is it on, how long is left, what holds it
marathon -- cargo build        # awake only while a command runs; keeps its exit code
marathon help on               # help for one command
```

`on` and `off` talk to the menu bar app over a local socket when it is running.
Otherwise `marathon` starts a tiny background helper that exits on its own
when the session ends. Check what is held with `pmset -g assertions`.

## Layout

| Crate | What |
|---|---|
| `crates/core` | Pure Rust: sessions and deadlines, duration parsing, IPC protocol. Tests on any OS. |
| `crates/power` | The IOKit assertion RAII guard. The only crate allowed `unsafe`. |
| `crates/engine` | The running service: session + assertion + deadline thread + socket server. |
| `crates/cli` | The `marathon` command. |
| `crates/app` | The menu bar app (AppKit through objc2). |

## Building

Needs Rust (stable), the Xcode Command Line Tools and `just`.

```
just gate    # fmt, clippy -D warnings, tests, unsafe/TODO rules, cargo-deny
just build
```

macOS 14 or later, Apple Silicon.
