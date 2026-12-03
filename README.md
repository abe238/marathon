# Marathon

Keep your Mac awake: a menu bar app and a `marathon` command, written in Rust.

Marathon holds **one long-lived IOKit power assertion** for as long as a
session runs. (Caffeine recreates its assertion every 10 seconds with an
8 second timeout, so it holds nothing for about 2 of every 10 seconds.)
Deadlines are wall-clock times, so a timer that runs out while the Mac
sleeps ends on wake instead of running long. If Marathon crashes, macOS
releases its assertion, so the Mac can never get stuck awake.

## AI-aware mode

Stay awake while AI works, then sleep. Marathon watches coding agents (Claude
Code, Codex, Cursor, Gemini CLI, Grok, opencode, pi, Aider, …) and local model
runners (Ollama, llama.cpp, MLX, LM Studio, oMLX, vLLM, …). It looks at what
they *do*, not just whether they are open: an agent counts while it, or
anything it started, uses the CPU; a model runner while it computes or the GPU
is busy. Five minutes after the last sign of work, the Mac may sleep again.

Turn it on with **AI-Aware Mode** in the menu, or run `marathon ai` in a
terminal. `marathon ai check` shows what it sees right now. It looks every 15
seconds and only while the mode is on; each look costs well under a
millisecond. To add a tool, add a line to `TOOLS` in `crates/core/src/ai.rs`.

For a single run, `marathon -- claude` keeps the Mac awake exactly as long as
the command runs.

## Menu bar app

Click the icon to turn Marathon on or off. Right-click (or Option/Control-click)
for the menu: keep awake for a preset time, AI-aware mode, let the screen turn
off, choose what a click does, turn on when Marathon opens, triggers, open at
login.

**Triggers…** keeps the Mac awake by itself while chosen apps run, on the power
adapter, with an external display, on a schedule, or while AI works, and can
turn everything off when the battery runs low. Turning Marathon off pauses the
triggers that applied until each stops applying.

| Icon | Meaning |
|---|---|
| Shoe | Off: the Mac sleeps normally |
| Runner | On, no end time |
| Stopwatch + `1:05` / `45m` | On with a timer; minutes left beside the icon |
| Checkered flag | On because of a trigger |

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
marathon ai                    # awake while AI agents or local models work
marathon ai check              # what AI-aware mode sees right now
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
