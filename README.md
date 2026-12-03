# Marathon

**Built for the long run, the long-horizon agent run.**

You kicked off a four-hour agent run and went to get a $9 matcha. Your Mac went to sleep.
Your agent died at 61% context. The demo is at 3.

Marathon fixes that. It keeps your Mac awake while your agents cook and your local models run
hot, then lets it sleep when they're done. Menu bar app plus a command. Free. No waitlist.

```
marathon -- claude "fix the flaky test"   # awake exactly as long as the agent cooks
marathon on 2h                            # or just: stay up for two hours
```

## Why Marathon

**1. It keeps running while your AI does.**
Put `marathon --` in front of anything: Claude Code, Codex, a 70B model download, an eval,
a build. Your Mac stays up until it's done, then goes back to normal.
Coming next: **AI-aware mode**. It notices when Claude Code, Codex, Cursor or opencode are
working, or when ollama, LM Studio, llama.cpp or MLX are pinning the GPU, and stays awake for
exactly that. Zero config, zero prompts.

**2. It's tiny and private.**
0% CPU while it works. Leaner than your burn rate. No account, no telemetry, no "AI insights
dashboard". Nothing leaves your Mac. We are not raising.

**3. It's honest, and it never loses your place.**
Ask for 2 hours, get 2 hours, even if you close the lid halfway. Coming next: if your Mac or
Marathon crashes, it comes right back where it was, same timer, same settings. If Marathon
was the one that crashed, it restarts with your saved settings. Cleaner recovery than your
last pivot.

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

There's no download yet, so you build it. It takes about a minute, which is faster than
`npm install`. You need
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
- Quit Marathon and macOS drops the request right away, so a closed app never holds your Mac
  hostage. Crash recovery (coming next) saves the session so it picks up where it left off.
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

[Apache 2.0](LICENSE). Fork it, ship it, put it in your agent's toolbelt.
