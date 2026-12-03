# Marathon

**Built for the long run, the long-horizon agent run.**

Your AI agent is an hour into a big job. Your Mac decides it's nap time. The job dies.

Marathon stops that. It keeps your Mac awake while your agents and local models work, then
lets it sleep the second they're done. It lives in your menu bar, it works from the terminal,
and it's free.

```
marathon -- claude "fix the flaky test"   # awake for exactly as long as the agent works
marathon on 2h                            # or just: stay awake for two hours
```

## Why Marathon

**1. It keeps running while your AI does.**
Put `marathon --` in front of anything: an agent, a model download, a build, a backup.
Your Mac stays awake until it finishes, then goes back to normal on its own.
Coming next: **AI-aware mode**. Marathon will notice when Claude Code, Codex, Cursor, opencode
and friends are working, or when ollama, LM Studio, llama.cpp or MLX are busy, and stay
awake just for that. No setup.

**2. It's tiny and private.**
While it keeps your Mac awake, it uses 0% CPU and a sliver of memory. No account, no
tracking, and nothing ever leaves your Mac.

**3. It's honest, and it never gets stuck.**
Ask for two hours and you get two hours, even if you close the lid halfway through. And if
Marathon ever crashes, your Mac simply goes back to sleeping normally. It can't get trapped
awake.

## The menu bar

Click the icon to turn it on or off. Right-click for the rest: timers, "let the screen
sleep", start at login, and triggers.

| Icon | Means |
|---|---|
| Shoe | Off. Your Mac sleeps like normal. |
| Runner | On. No finish line. |
| Stopwatch `1:05` | On with a timer. Time left sits beside it. |

**Triggers** turn Marathon on for you: while certain apps are open, while you're plugged in,
while an external display is connected, or during hours you pick. On battery, it can bow out
below a charge you choose, so a forgotten session never runs you down to zero.

## The command

```
marathon on                    # stay awake until you say stop
marathon on 2h                 # for 2 hours (also 45m, 1h30m, or 90 for minutes)
marathon on until 6pm          # until a time (also 17:30, 5:30pm)
marathon on 2h -s              # let the screen turn off, keep the Mac running
marathon off                   # done, sleep like normal
marathon toggle                # flip it (handy for one keyboard shortcut)
marathon status                # is it on, and for how long
marathon -- ./backup.sh        # stay awake while this runs
marathon help                  # everything, in plain words
```

The app and the command are the same switch. Turn it on in one, turn it off in the other.

## Install

There's no download yet, so you build it. It takes about a minute. You need
[Rust](https://rustup.rs), Apple's Command Line Tools (`xcode-select --install`), and two
small tools from Homebrew:

```
brew install just librsvg
git clone https://github.com/abe238/marathon
cd marathon
just install
```

That puts Marathon in your Applications folder and the `marathon` command in
`~/.local/bin`. Needs macOS 14 or later on an Apple Silicon Mac.

## How it works (for the curious)

- Marathon asks macOS to stay awake once, and keeps that request open for the whole session.
  It doesn't re-ask every few seconds, so it never has a gap and never wakes up to check in.
  You can see it with `pmset -g assertions`.
- Timers are set to a real clock time, so time spent asleep with the lid closed still counts.
- macOS cancels the request automatically if Marathon quits or crashes. That's why it can't
  get stuck.
- The menu bar app and the command talk over a private local connection only your user
  account can open. With no app running, the command starts a tiny helper that leaves on its
  own when you're done.

| Folder | What's inside |
|---|---|
| `crates/core` | The rules: sessions, timers, triggers, parsing "2h" and "6pm". Plain Rust, tested anywhere. |
| `crates/power` | The one place that asks macOS to stay awake. |
| `crates/sensors` | Reads battery, charger and display state for triggers. |
| `crates/engine` | The part that runs: holds the request, keeps time, answers the command. |
| `crates/cli` | The `marathon` command. |
| `crates/app` | The menu bar app. Native AppKit, no web view. |

Only the three folders that talk to macOS (`power`, `sensors`, `app`) may use `unsafe` Rust.
Before sending a change, run `just gate`: formatting, lints, tests and dependency checks.
Design notes are in [docs/decisions.md](docs/decisions.md).

## License

[Apache 2.0](LICENSE). Run with it.
