# AGENTS.md

Guidance for AI coding agents working in this repository. This is the
cross-tool convention (Claude Code, and others), so there is deliberately no
separate CLAUDE.md to keep in sync.

## What this is

A Windows app, written in Rust with WinUI 3 through `windows-reactor`, that
sets the CPU and disk priority Windows starts each program at. Windows reads
these from
`HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\<name>.exe\PerfOptions`
(`CpuPriorityClass`, `IoPriority`) when it creates a process; the app only
edits those values.

| File               | What it holds                                                        |
| ------------------ | -------------------------------------------------------------------- |
| `src/main.rs`      | entry point: runs the `Manager` component                            |
| `src/manager.rs`   | the window: state, messages and the Fluent layout                    |
| `src/store.rs`     | reads and writes rules in the registry; its tests use HKCU only      |
| `src/priority.rs`  | the priority enums, their raw registry values, name normalization   |
| `src/processes.rs` | lists running programs, their paths and their CPU use                |
| `src/icons.rs`     | finds each program's exe and turns its shell icon into a PNG         |
| `src/elevation.rs` | is-elevated check and "Restart as administrator"                     |
| `src/exit.rs`      | ends the process when its window closes, before WinUI's teardown     |
| `src/update.rs`    | GitHub release check on open, MSI download and install               |
| `src/http.rs`      | minimal HTTPS GET over WinHTTP                                       |
| `src/package.rs`   | whether this copy runs from the Store's MSIX package; its alias path |
| `installer/`       | the per-machine WiX MSI; `scripts/build-msi.ps1` builds it           |
| `installer/msix/`  | the Store package's manifest and identity; `scripts/build-msix.ps1` builds it |
| `app.manifest`     | embedded by `build.rs`: asInvoker, per-monitor DPI                   |
| `assets/`          | `app.ico` (exe and window) and `app.png` (title bar), drawn by `scripts/make-icon.ps1` |

## Rules

- **`windows-reactor` is a preview.** Its API changes between 0.x releases.
  `windows`, `windows-reactor` and `windows-registry` release together:
  bump them together, by hand (Dependabot ignores their minor versions). The
  library's samples in the windows-rs repo (`crates/samples/reactor`, the
  gallery especially) are the best API reference.
- **The app runs on the Windows App Runtime** (framework-dependent, 2.6.4 or
  later). If it is missing, the app shows Microsoft's download prompt.
- **Follow the Fluent design guidance.** Mica backdrop; the type ramp (Title
  28 semibold, Body Strong 14 semibold, Body 14, Caption 12); cards with
  `CardBackground`/`CardStroke`, 4px corners and 16px padding; spacing on the
  4px grid; sentence case; one accent button per area for the primary
  action. Changes apply immediately, with no Save button, as in Settings.
- **Never touch another tool's settings.** IFEO keys are shared with
  debuggers, mitigation policies and more. The store writes only
  `CpuPriorityClass` and `IoPriority`, and removes a key only once it is
  completely empty. Keep it that way.
- **Tests never write to HKLM.** Store tests use a scratch key under
  `HKCU\Software\process-priority-manager-tests` via `Store::at`.
- **Start unelevated.** The manifest is asInvoker; the app shows the
  settings read-only and offers to restart elevated. Don't switch it to
  requireAdministrator: `cargo run` would stop working from a normal shell.
- **Windows is the only target.** On Linux, check with
  `cargo clippy --target x86_64-pc-windows-msvc`. It never links, so no
  Windows SDK is needed.
- **Never change the MSI's `UpgradeCode`** in
  `installer/ProcessPriorityManager.wxs`. It is how a new version finds and
  replaces the installed one.
- **Releases come from tags.** `scripts/release.ps1 X.Y.Z` bumps
  `Cargo.toml`, tags and pushes; the release workflow refuses a tag that
  doesn't match. The asset must stay named `ProcessPriorityManager.msi`:
  the updater looks for that name, and the latest-download link uses it.
- **One exe, two installs.** The MSI and the Store's MSIX package ship the
  same exe; `package::is_packaged()` tells them apart at run time. Packaged,
  the Store owns updates (no update check, link or card), and "Restart as
  administrator" starts the package's execution alias, whose name must match
  `ALIAS` in `src/package.rs`: starting the exe by path would drop package
  identity. Elevation needs the restricted `allowElevation` capability. Test
  packaged changes with `scripts/build-msix.ps1 -Register` (Developer Mode).
- **Line endings are LF everywhere** except `.bat`/`.cmd`. See
  `.gitattributes`.

## Before finishing a change

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
cargo build
```
