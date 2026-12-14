# Security notes

## Posture

AETHER is local-first: no telemetry, no accounts, no network calls in Phase 1.
The index, history and preferences stay in SQLite and TOML under the user's profile.

## Boundaries

- **Process spawning.** The platform layer launches targets with `ShellExecuteW` on
  Windows and `Command::new(...).spawn()` on Unix. Arguments are passed as an
  argument vector; AETHER never builds a shell string from indexed or typed text,
  so quoting cannot be broken by a file name.
- **Installed apps.** Only entries discovered from the Start Menu (`.lnk`, `.exe`)
  or XDG `.desktop` files become app rows. A `.desktop` `Exec` line is parsed, not
  executed through a shell; `NoDisplay` and non-`Application` entries are skipped.
- **Destructive actions.** Shutdown and restart are `destructive()`: `execute`
  refuses them unless the confirmation flag is cleared by the UI after the user
  agrees. The check lives in the launcher, not in the window, so a future surface
  cannot skip it.
- **Deletes.** Permanent delete refuses filesystem roots, empty paths and bare
  `..`/`.`; a cancelled delete stops at a file boundary instead of leaving a
  half-removed tree.
- **Cancellation.** Indexing, copying and deleting poll an explicit cancel token,
  and a cancelled copy removes its partial destination.
- **Screens.** Windows builds apply DWM rounded corners and acrylic as a fallback
  when real capture-based refraction is unavailable, and `WDA_EXCLUDEFROMCAPTURE`
  keeps the surface out of screen recordings. Capture-based refraction itself is
  Phase 2 and must never record without the exclusion flag set.
- **Query input.** No `eval`: arithmetic runs in a hand-written parser with a
  bounded grammar. No expression can reach the file system or the OS.

## Known gaps before public release

- Binaries are unsigned (Phase 5: Authenticode via an HSM-backed certificate).
- No auto-update yet; update verification will require signed manifests, not a
  plain HTTPS download.
- The extension host in `aether-ext` runs plugins out of process with a timeout,
  an output cap and a `run_commands` capability gate. `aether-shell` does not
  depend on that crate, so the running app does not load extensions yet. The
  reference plugin is `extensions/sample-ping`.
- The SQLite file is not encrypted at rest. If that is required, use BitLocker or
  ship SQLCipher before claiming it.

## Reporting

Do not open a public issue for a privilege-escalation or capture-leak problem.
Report it through GitHub private vulnerability reporting, as described in
[SECURITY.md](../SECURITY.md).
