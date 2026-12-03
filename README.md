# Marathon

Keep your Mac awake: a menu bar app and a `marathon` command, written in Rust.

Marathon holds **one long-lived IOKit power assertion** for as long as a
session runs. (Caffeine recreates its assertion every 10 seconds with an
8 second timeout, so it holds nothing for about 2 of every 10 seconds.)
Deadlines are wall-clock times, so a timer that runs out while the Mac
sleeps ends on wake instead of running long. If Marathon crashes, macOS
releases its assertion, so the Mac can never get stuck awake.

## CLI

```
marathon on               # stay awake, no end time
marathon on 2h            # or 45m, 1h30m, 90 (minutes), 17:30, until 5:30pm
marathon on -s 2h         # keep the system awake but let the display sleep
marathon off
marathon toggle
marathon status [--json]
marathon -- cargo build   # stay awake while a command runs; exit code passes through
```

`on`/`off` talk to the menu bar app over a local socket when it is running.
Otherwise `marathon` starts a tiny background holder that exits on its own
when the session ends. Check what is held with `pmset -g assertions`.

## Layout

| Crate | What |
|---|---|
| `crates/core` | Pure Rust: sessions and deadlines, duration parsing, IPC protocol. Tests on any OS. |
| `crates/power` | The IOKit assertion RAII guard. The only crate allowed `unsafe`. |
| `crates/engine` | The running service: session + assertion + deadline thread + socket server. |
| `crates/cli` | The `marathon` command. |

## Building

Needs Rust (stable), the Xcode Command Line Tools and `just`.

```
just gate    # fmt, clippy -D warnings, tests, unsafe/TODO rules, cargo-deny
just build
```

macOS 14 or later, Apple Silicon.
