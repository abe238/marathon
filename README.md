# Marathon

**Your Mac wants a nap. Marathon says: not yet.**

A tiny menu bar app and a `marathon` command that keep your Mac awake, for exactly as
long as you asked, and not a second longer. Written in Rust. Free, open source, no account,
no telemetry, no opinions about your sleep schedule.

```
marathon on 2h            # stay up two hours
marathon -- cargo build   # stay up while this runs, then let go
```

## Why another keep-awake app?

Because "keep awake" should mean *keep awake*.

- **It actually holds on.** Marathon takes one macOS power assertion and holds it for the
  whole session. The popular app it was built to replace drops its assertion and grabs a
  fresh 8-second one every 10 seconds, so for roughly 2 seconds out of every 10 it is
  holding nothing at all. Marathon holds the line, the whole line.
- **It does nothing, efficiently.** No polling loop, no timer ticking every few seconds.
  Between "on" and the deadline Marathon wakes up exactly zero times. Measured on an M4 Pro:
  0% CPU, 0 idle wakeups, 2.8 MB for the CLI helper and about 13 MB for the menu bar app.
- **Timers tell real time.** Set it for 2 hours, close the lid for 3, and it ends when you
  open it. It does not quietly add the nap back on.
- **It can't get stuck.** If Marathon crashes, macOS drops its hold automatically. Your Mac
  will never be trapped awake by a dead app.
- **It knows when to start, and when to quit.** Stay awake while certain apps run, while
  plugged in, while an external display is connected, or during set hours. On battery it can
  stand down below a charge you choose, so a forgotten session never drains you to zero.
- **It speaks terminal.** Wrap any command and Marathon keeps the Mac up only while it runs,
  then hands back the exit code like nothing happened. Great for builds, backups, long
  downloads, and AI agents that think for an hour.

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
