# Decisions

- **Rust with a thin AppKit layer** (objc2), shared core for app and CLI. Plan: see the project plan doc.
- **One assertion, held for the whole session.** A new assertion is created before the old one is
  released when a session changes, so there is never a gap.
- **Wall-clock deadlines.** The deadline thread waits at most 60 s at a time while a timed session runs,
  because thread waits pause during system sleep. The app also rechecks on wake. With no timed session
  the thread sleeps until something changes: zero wakeups when idle.
- **Single server via a lock file.** Whoever holds `marathon.lock` serves the socket. The CLI's
  background holder hands over to the app when the app starts.
- **Default mode is display + system awake**, like Caffeine. `-s` keeps only the system awake.
- **Bare numbers are minutes** (`marathon on 90`).
- **Socket folder is 0700** in `~/Library/Application Support/Marathon`, so only this user can control it.
