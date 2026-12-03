# Decisions

- **Rust with a thin AppKit layer** (objc2), shared core for app and CLI. Plan: see the project plan doc.
- **One assertion, held for the whole session.** A new assertion is created before the old one is
  released when a session changes, so there is never a gap.
- **Wall-clock deadlines on a GCD walltime timer.** Thread waits pause while the Mac sleeps; a
  `dispatch_after` on `DISPATCH_WALLTIME_NOW` does not, so a deadline that passes during sleep fires
  right after wake. No thread, no polling, zero wakeups until the deadline.
- **Single server via a lock file.** Whoever holds `marathon.lock` serves the socket. `marathon on`
  starts a background holder with the first request as an argument; it answers over a pipe and exits
  once no session is left. When the app starts it reads the holder's status, starts the same session
  itself (its assertion first, so there is no gap), then sends `off` and takes the lock.
- **`unsafe` is allowed only in the FFI crates**: `power` (IOKit) and `app` (AppKit through objc2).
  `core`, `engine` and `cli` forbid it.
- **Default mode is display + system awake**, like Caffeine. `-s` keeps only the system awake.
- **Bare numbers are minutes** (`marathon on 90`).
- **Socket folder is 0700** in `~/Library/Application Support/Marathon`, so only this user can control it.
