# Marathon

**Built for the long run, the long-horizon agent run.**

Marathon keeps your Mac awake while your AI agents and local models work, and lets it sleep
the moment they are done. A tiny, private menu bar app and `marathon` command, written in Rust.
Free, open source, no account, no telemetry.

```
marathon -- claude "fix the flaky test"   # awake exactly as long as the agent runs
marathon on 2h                            # or just: stay up two hours
```

## Why Marathon

1. **It keeps running while your AI does.** Agents think for an hour. Local models pin the
   GPU. Wrap any run with `marathon --` and the Mac stays up exactly that long, then lets go
   and hands back the exit code. Coming next: **AI-aware mode**, which notices agents like
   Claude Code, Codex, Cursor and opencode, and local models in ollama, LM Studio, llama.cpp
   and MLX, and stays awake only while they work.
2. **It's tiny and private.** 0% CPU and zero wakeups while on, 2.8 MB for the CLI helper and
   about 13 MB for the menu bar app (measured on an M4 Pro). No account, no telemetry, no
   network: it talks to macOS and to a socket only you can open.
3. **It's honest, and it can't get stuck.** Timers follow the real clock, so a closed lid
   doesn't stretch them. If Marathon ever crashes, macOS drops its hold, so your Mac is never
   trapped awake.

And it actually holds on. Marathon takes one macOS power assertion and keeps it for the whole
session. The popular app it was built to replace takes a fresh 8-second one every 10 seconds,
so for about 2 seconds out of every 10 it holds nothing at all.

Triggers can start it for you: while certain apps run, while plugged in, while an external
display is connected, or during set hours. On battery it stands down below a charge you
choose, so a forgotten session never drains you to zero.

## The menu bar

Click the icon to turn it on or off. Right-click (or Option/Control-click) for the rest:
timers, triggers, "let the screen sleep", what a click does, start at login.

| Icon | Means |
|---|---|
| Shoe | Off. Your Mac sleeps like normal. |
| Runner | On, no finish line. |
| Stopwatch `1:05` | On with a timer. Time left sits beside it. |

## The command

```
marathon on                    # awake until `marathon off`
marathon on 2h                 # for 2 hours (also 45m, 1h30m, 90 = minutes)
marathon on until 6pm          # until a clock time (also 17:30, 5:30pm)
marathon on 2h -s              # -s / --display-sleep-ok: the screen may turn off,
                               #   only the Mac itself stays up
marathon off                   # done; sleep is allowed again
marathon toggle                # on if off, off if on (one shortcut for both)
marathon status [--json]       # on or off, time left, who holds it
marathon -- ./backup.sh        # awake only while the command runs
marathon help on               # help for one command
```

The command and the app share one session. If the app is running, `marathon` talks to it.
If not, `marathon` starts a tiny helper that leaves on its own when the session ends.
Curious what is holding your Mac awake right now? `pmset -g assertions` tells all.

## Install

There's no download yet, so you build it (about a minute). You need Rust (stable), the Xcode
Command Line Tools, [`just`](https://github.com/casey/just) and `librsvg` for the icon.

```
git clone https://github.com/abe238/marathon
cd marathon
just install   # builds Marathon.app, puts it in ~/Applications,
               # links the CLI to ~/.local/bin/marathon
```

Needs macOS 14 or later on Apple Silicon.

## Under the hood

| Crate | Job |
|---|---|
| `crates/core` | Pure Rust: sessions, deadlines, triggers, duration parsing, the IPC protocol. Tests anywhere. |
| `crates/power` | The IOKit power assertion, wrapped so it is released when dropped. |
| `crates/sensors` | Power source, battery and display state, for triggers. |
| `crates/engine` | The running service: session, assertion, deadline timer, local socket. |
| `crates/cli` | The `marathon` command. |
| `crates/app` | The menu bar app (AppKit through objc2, no web view). |

`unsafe` is allowed only in the three crates that talk to macOS (`power`, `sensors` and
`app`); the rest forbid it. Run `just gate` before sending a change: format, clippy with warnings as errors,
tests, the `unsafe` rule, and `cargo deny`. Design notes live in
[docs/decisions.md](docs/decisions.md).

## License

[Apache 2.0](LICENSE). Run with it.
