# Process Priority Manager

A small Windows app for choosing the CPU and disk priority Windows starts each program at. Set `cargo.exe` to below normal and a big build stops making the rest of the PC sluggish.

![Process Priority Manager listing cargo.exe and rustc.exe at below normal and SnippingTool.exe at high CPU priority](docs/screenshot.png)

- **Add a program** by name (`cargo`, `cargo.exe`, or a full path) with a CPU priority (Low, Below normal, Normal, Above normal, High) and a disk priority (Very low, Low, Normal). Either can be left at **Windows default**.
- **Choose a running program** fills in the name from a list of what's running now, the most CPU intensive first.
- **Change** a program's priorities from its row; changes are saved as soon as you pick them.
- **Remove** a program to let Windows choose again.
- **Quick start** adds the Rust toolchain (`cargo.exe`, `rustc.exe`) at below normal CPU and low disk priority.

Priorities apply the next time a program starts, to every program with that file name wherever it lives. Programs a below-normal program starts inherit its priority, so `cargo.exe` alone also slows the `rustc`, linker and build-script processes it runs. Programs that are already running keep their current priority.

## How it works

Windows reads launch priorities from the registry when it creates a process:

```
HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\<name>.exe\PerfOptions
  CpuPriorityClass  REG_DWORD   1 Low (idle)  5 Below normal  2 Normal  6 Above normal  3 High
  IoPriority        REG_DWORD   0 Very low    1 Low           2 Normal
```

The app edits only those two values. The same keys hold other tools' settings (debuggers, exploit mitigations), which it leaves alone, and it removes a key only once nothing else is in it. Realtime CPU and high disk priority aren't offered because Windows ignores them here.

Because the key is machine-wide, **changing it needs administrator rights**. The app opens without a UAC prompt and shows the current settings; **Restart as administrator** reopens it able to make changes.

## Installing

Download **[ProcessPriorityManager.msi](https://github.com/TylerDM/process-priority-manager/releases/latest/download/ProcessPriorityManager.msi)** from the latest release and run it. It installs for all users into `Program Files\ProcessPriorityManager`, adds a Start Menu shortcut, and launches the app.

<img src="docs/taskbar.png" alt="The app's icon, three white bars on a blue tile, in the taskbar with its window preview" width="240">

It needs the [Windows App Runtime](https://learn.microsoft.com/windows/apps/windows-app-sdk/downloads) 2.6.4 or later (x64). Most Windows 11 PCs already have it; if yours doesn't, the app offers the download when it starts.

The MSI isn't code-signed, so the first time, SmartScreen may say "Windows protected your PC": choose **More info**, then **Run anyway**.

**Updates:** the app checks GitHub for a newer release each time it opens. When there is one, a card at the top offers it; **Install update** downloads the MSI, installs it (Windows asks for admin rights) and reopens the app. **Check for updates** at the bottom of the page checks right away. Installing a newer MSI by hand works too.

**Uninstalling** (Settings → Apps → Installed apps → Process Priority Manager → Uninstall) keeps the priorities you set. Remove them in the app first if you want them gone.

## Building

You need Rust (MSVC toolchain), the Visual Studio Build Tools with the C++ workload, and the Windows App Runtime to run it.

```bash
cargo build --release
```

The binary ends up at `target\release\process-priority-manager.exe`. The UI is WinUI 3 through [windows-reactor](https://crates.io/crates/windows-reactor), Microsoft's Rust UI library for WinUI (a preview). The app icon (`assets\app.ico`, plus `assets\app.png` for the title bar) is drawn by `scripts/make-icon.ps1`; edit the script and rerun it to change the icon. Release builds have no console window; debug builds keep one for logging.

`cargo test` runs the registry tests against a scratch key under `HKCU\Software\process-priority-manager-tests`, so they need no admin rights and never touch real settings.

The installer is built with [WiX](https://wixtoolset.org/), pinned as a repo-local dotnet tool in `dotnet-tools.json` (it needs the .NET SDK). `scripts/build-msi.ps1` builds `target\wix\ProcessPriorityManager.msi`, versioned from `Cargo.toml`.

To build and install your working copy the same way a release installs, replacing whatever version is installed:

```bash
pwsh -File install.ps1
```

`install.ps1 -Uninstall` removes it.

### Microsoft Store package

`scripts/build-msix.ps1` builds `target\msix\ProcessPriorityManager.msix`, the package for the Microsoft Store, from the same exe. The manifest is `installer\msix\AppxManifest.xml`; the package identity Partner Center assigns goes in `installer\msix\store.json`. The Store copy is called **Launch Priority Manager**, because "Process Priority Manager" was taken there. The package is unsigned, because the Store signs it.

The exe notices when it runs from a package and behaves as a Store app should:

- the Store installs the Windows App Runtime and updates, so there's no update check, no **Check for updates** and no update card;
- **Restart as administrator** starts the package's execution alias elevated, so the elevated copy is still the Store app. The manifest declares the restricted `allowElevation` capability for that, which Partner Center asks you to justify when you submit: the app edits machine-wide settings under HKLM, which only an administrator can change.

The priorities themselves live in the real HKLM in both installs, so the MSI and Store versions see the same settings, and uninstalling either keeps them.

To try the packaged app, turn on Developer Mode (Settings → System → For developers), quit any other running copy, and run `scripts/build-msix.ps1 -Register`. `Get-AppxPackage *LaunchPriorityManager* | Remove-AppxPackage` removes it.

## Releasing

```bash
pwsh -File scripts/release.ps1 1.0.0
```

That bumps the version in `Cargo.toml`, commits, tags `v1.0.0` and pushes. The tag starts `.github/workflows/release.yml`, which builds the MSI and publishes the GitHub release; installed copies offer the update the next time they open. Versions must go up: the updater only offers a release newer than what's running, and the MSI refuses to downgrade. Releasing the version `Cargo.toml` already has (as for the first release) just tags the current commit.

## Cross-platform development

The app only runs on Windows, but the repository works the same from Linux. The goal: a file has the same bytes on Windows and Linux, and nobody ever sees a diff that is purely line endings.

**`.gitattributes`** is committed, so it applies to every clone. It sets `* text=auto eol=lf`, which **overrides** `core.autocrlf`, so it works no matter how a given machine is configured. The exceptions are `.bat` and `.cmd`, which keep CRLF because the Windows batch interpreter requires it.

**`scripts/setup-git.ts`** applies what `.gitattributes` cannot, because those settings live in `.git/config` and are not cloned. Run it once after cloning:

```bash
node scripts/setup-git.ts
```

| Setting                              | Why                                                   |
| ------------------------------------ | ----------------------------------------------------- |
| `core.autocrlf=false`, `core.eol=lf` | Let `.gitattributes` be the only authority            |
| `core.ignorecase=false`              | `Foo.rs` and `foo.rs` are different files             |
| `core.longpaths=true`                | `target/` paths can exceed the 260-char Windows limit |
| `merge.conflictstyle=zdiff3`         | Conflict markers include the common ancestor          |

`.editorconfig` covers the other half: what your editor writes. Both agree on LF, UTF-8, and a final newline.

**`rust-toolchain.toml`** pins the compiler and adds the `x86_64-pc-windows-msvc` target everywhere. On Linux you can't link the app, but you can check and lint it as Windows code:

```bash
cargo clippy --target x86_64-pc-windows-msvc
```

The VS Code settings point rust-analyzer at that target too, so it resolves the Windows imports.

> **Case sensitivity.** `core.ignorecase=false` assumes the source directory is case-sensitive. On Windows that is a per-directory flag. Check and enable it:
>
> ```bash
> fsutil.exe file queryCaseSensitiveInfo X:\source
> ```
>
> If the directory is _not_ case-sensitive, drop `core.ignorecase` from `scripts/setup-git.ts`; otherwise git reports phantom renames.

If the whole repo ever shows as modified, it is a normalization mismatch:

```bash
git add --renormalize .
```
