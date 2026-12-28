# ferreupd — a Rust port of WuMgr

[Español](README.md) · **English**

Rust port of [WuMgr](https://github.com/DavidXanatos/wumgr) (GPL-3.0, DavidXanatos), the Windows Update
manager based on the Windows Update Agent COM API (`WUApiLib`).

The interface is available in Spanish and English (*Options → Idioma / Language*; *Opciones* if it starts in
Spanish). This page uses the names shown in the English interface.

> [!WARNING]
> ferreupd changes this computer's Windows Update configuration: registry policies, the
> `wuauserv` service, the permissions of the `UsoSvc` and `WaaSMedicSvc` services, a scheduled task, and the
> installation or removal of updates. Use it knowing what each option does (in
> *Options* each one has its explanation) and, preferably, with a recent restore point. It is
> distributed **without any warranty** (see [LICENSE](LICENSE)).

## Screenshots

| Light theme | Dark theme |
|---|---|
| ![Installed updates, light theme](docs/screenshots/instaladas-claro.png) | ![Installed updates, dark theme](docs/screenshots/instaladas-oscuro.png) |
| ![Options with an explanation of each one, light theme](docs/screenshots/opciones-claro.png) | ![Options, dark theme](docs/screenshots/opciones-oscuro.png) |

| History | CBS.log diagnosis | In English |
|---|---|---|
| ![Windows Update history](docs/screenshots/historial.png) | ![CBS.log diagnosis](docs/screenshots/diagnostico-cbs.png) | ![Installed updates, English interface](docs/screenshots/installed-english.png) |

Status: **v0.5.0 — all the capabilities of the original in a single exe** (built and tested on
Windows 11 26H2, build 26300.10253). The version is shown in the window title, in the header, in
`About`, in the tray, in `ferreupd --version` and in the exe's properties; it comes solely from
`Cargo.toml` (`build.rs` puts it in the VERSIONINFO and the manifest).

Up to 0.4.0 it was called **wumgr-rs**. On first start, ferreupd moves
`%APPDATA%\wumgr-rs` and `%LOCALAPPDATA%\wumgr-rs` to `...\ferreupd` (settings, blacklist,
downloads) and switches the start-with-Windows entry to the new name and exe. The `Always run as
administrator` task from the previous version no longer counts as active (it points to the old exe and is not used): turn
the option on again to create the new one; turning it on or off deletes the old one.

## Usage

### Graphical interface

Double-click `ferreupd.exe` (no arguments). Native window with:

- **Sidebar**: `Pending`, `Installed`, `Hidden` (with a count), `History`,
  `CBS diagnosis`, `Blacklist`, `Options` and `Tools`. At the bottom, a card with the permission
  mode (administrator or standard).
- **Header**: ferreupd logo, Windows version/edition/build and a *restart pending* notice
  if there is one, on a band with the two blues of the logo.
- **Updates**: `Check now` (F5), `Download`, `Install`, `Uninstall`, `Hide`/`Unhide`,
  `Links` (copies title, KB and download URLs to the clipboard), `Select all`, filter by
  title/KB/category (Ctrl+F), filter by type (Security and critical, Drivers, .NET Framework,
  Defender and definitions; based on the WUA classification, regardless of language) and a table with checkboxes:
  Update · Category · KB · Date · Max. size · Status (Pending / Beta / Downloaded /
  Installed / Hidden / Blacklisted). Sorting by any column (with an arrow in the header),
  optional grouping by category and a `Cancel` button for searches and downloads in progress.
  Column widths are remembered between sessions (`ColsUpdates`/`ColsHistory` in `config.ini`).
  If the Windows Update service is disabled, checking asks before enabling it (manual
  startup); automatic checks leave it alone and try again an hour later.
  Actions apply to the checked boxes (or to the highlighted rows if none is checked).
  If a download, installation or removal fails (or ends "with errors"), the report opens in a
  window with collapsible technical details (system, mode, result and explanation of each code,
  end of the activity log), `Copy diagnostics` (does not close the window) and a retry button, which
  repeats only the updates that failed, in the same mode (WUA or manual).
  If Windows Update stops responding in the middle of a search or operation (also when hiding or unhiding;
  RPC errors, service stopped or crashed), `wuauserv` is restarted (only with administrator rights; if
  there are active dependent services it is not forced; it waits for a pending start or stop to finish, 30 s
  per step; if `Cancel` was pressed, nothing is restarted),
  the COM session is created again and the operation is repeated once: a search, directly; after a download,
  installation or removal, the search is repeated so that retrying works. Without administrator
  rights it only reconnects. Each step is recorded in the activity log. A search that
  ends "with errors" (some source failed) shows the list and notes it in the log; if a failed
  search leaves ferreupd without the previous list (for example, when changing the offline catalog), the list is
  emptied instead of offering updates that can no longer be used.
- **History**: last 500 Windows Update operations (result in green/red, with HRESULT),
  sortable by column, F5 to reload.
- **CBS diagnosis**: `Analyze CBS.log` (last 16 MB by default; `Full log` reads it all)
  and shows components not found, corrupt manifests, a verdict and hints.
- **Blacklist**: add/remove KBs in `%APPDATA%\ferreupd\config.ini`; those KBs are flagged as
  *Blacklisted* and skipped when downloading/installing.
- **Options** (equivalent to WuMgr's Options + Auto Update tabs). When you hover over
  any option, the *What does this option do?* box explains it in simple words, meant for
  people who are not familiar with Windows Update.
  - *Idioma / Language*: `Automatic` (that of Windows; English if there is no translation into that language) or one
    of the available languages (currently `Español` and `English`). It is saved in `config.ini` (`Language`) and
    ferreupd restarts to apply it. `-lang <code>` forces it for that run only, without changing
    the saved preference (also on the command line: `ferreupd -lang en info`). Each language is a
    `lang/<code>.po` file embedded at build time: to add one, see
    [`lang/README.en.md`](lang/README.en.md).
  - *Theme*: `Automatic (same as Windows)` (follows Windows' light or dark mode, even if it changes
    while ferreupd is open), `Light` or `Dark`. It is applied immediately and saved in `config.ini`
    (`Theme` = `auto`, `light` or `dark`). In dark mode the title bar, the
    lists and the drop-downs are dark too; Windows message boxes (`MessageBox`), the error window and the progress
    bar remain light.
  - *Offline mode* with `wsusscn2.cab` (downloaded from Microsoft with a progress bar and cancellation,
    resumable: if the network drops it retries from where it was (up to three times in a row without
    progress and 20 in total; a partial file is only reused if the server gives the same ETag or date), and if you cancel
    or close the program, the next download continues from the `.part` with `Range`/`If-Range`;
    the offline search uses `AddScanPackageService`), `Include superseded updates`,
    `Manual download/install (without WUA)` (manual mode: download/install with `wusa`/`msiexec`/DISM, without WUA; when not elevated it downloads to
    `%LOCALAPPDATA%\ferreupd\Updates`, and to install, the elevated instance downloads again to
    `%ProgramData%\ferreupd\Updates`, which only SYSTEM and Administrators can change; only
    files from that update's URLs are installed, with the SHA-1 in their name checked on download and on
    install, and with a Microsoft Authenticode signature verified on the file, which stays locked until the
    installer finishes; `.zip` files are extracted with the `tar.exe` of Windows 10 1803 or later: a zip carries no
    signature, so its contents are accepted based on the hash in its name, which comes from Windows Update or from the WSUS
    configured by the administrator),
    `Include drivers in Windows Update`, Microsoft Update updates (real registration of the service),
    Store updates, `Hide the Windows Update page in Settings`,
    `Run in the background (start with Windows)` (HKCU\Run `ferreupd -tray`), `Always run as administrator (no UAC prompt)`
    (scheduled task with highest privileges to skip UAC; for security it can only be turned on with the exe
    in Program Files (or inside Windows), in a folder that only administrators can change and
    without going through links or junctions; the task stores the exe's real path and receives the startup options
    as `-NoUAC $(Arg0)`), `Group updates by category`.
  - *Automatic updates*: `Automatic (default)`, `Disable automatic updates`, `Notify only`, `Download only`,
    `Scheduled install` (day and time) and `Turn off update facilitators (UsoSvc/WaaSMedicSvc)`
    (startup disabled + an ACE denying access to SYSTEM, the first in the DACL of their service keys);
    `Block access to Windows Update servers` (policies `DoNotConnectToWindowsUpdateInternetLocations`,
    `WUServer` and `UseWUServer`; if a WSUS server is already configured, it does not block, so as not to lose it).
  - If the Options do not fit in the window (small screens or high scaling), they scroll with the mouse
    wheel (also over a closed drop-down, without changing its value) and with Tab, which brings the
    next control into view.
  - `Online source`: any of the services registered in WUA (Windows Update, Microsoft Update, Store...).
    The search uses `ServerSelection = ssOthers` + the `ServiceID` of the chosen service (`ssManagedServer` if it is WSUS).
    A saved source that is no longer registered is still shown (and the search says it does not exist).
- **Tools**: start/stop the `wuauserv` service (with status and permissions), tools from the
  `Tools\` folder next to the exe (`Tools\<folder>\<folder>.ini`, WuMgr's `.ini` format: `[Root]` with
  `Name`/`Exec`/`Silent` or `Entries=N` + `[EntryN]`; as administrator they only run if their folder can
  only be changed by administrators), activity log and "About" dialog.
- **Tray**: icon with a menu (Show, Check now, Exit); closing with the X hides to the tray if
  autostart or `-tray` is active (the icon comes back if Explorer restarts). `Exit` does not cut off
  an operation in progress. If an automatic check fails it opens no windows: it tries again an hour later.
  Single instance (a second start brings the window to the front).

Actions that modify the system need administrator rights: if the window is not elevated, it asks for
confirmation and **relaunches the process with UAC** (`--elevated <action> <KB...>`), running the command
automatically in the elevated instance.

### WuMgr-compatible arguments

```text
-tray                 Starts minimized to the tray
-update               Checks for updates on startup (an initial check is always made)
-offline [download|no_download]   Turns on offline mode; with a value, also sets "Download wsusscn2.cab"
-online <service>     Uses the given service as the source (Windows Update, Microsoft Update, ...)
-manual               Turns on manual mode
-provisioned          Provisioning mode: the Options are disabled and no setting is applied
                      (like WuMgr, which disables its option tabs); navigation stays active
-onclose <cmd>        Runs <cmd> on closing (ignored with -NoUAC)
-NoUAC                Does not relaunch with UAC or run -onclose
-silent               Same as -tray (does not exist in WuMgr; kept for compatibility)
```

### CLI

With arguments, the same exe works as a CLI (it attaches to the console or inherits the redirection):

```text
ferreupd search [--installed] [--offline] [--filter TEXT]    lists updates (IsInstalled=0/1)
ferreupd history [-c N]                                      history (local date, operation, result, hr)
ferreupd errors 0x800f081f                                   explains a code (379 WU_E_* codes + CBS hints)
ferreupd info                                                version/edition/pending restart

ferreupd download --kb KB | --all [--force]                  downloads without installing (admin)
ferreupd install  --kb KB | --all [--force] --yes            downloads (if needed) and installs (admin)
ferreupd uninstall --kb KB --yes                             uninstalls an installed one  (admin)
ferreupd hide   --kb KB   |   ferreupd unhide --kb KB        hides / shows again          (admin)

ferreupd blacklist list | add KB | remove KB                 blacklist in %APPDATA%\ferreupd\config.ini
ferreupd diag [--log PATH] [--tail-mb N]                     analyzes CBS.log and explains the failure
```

Usage notes:

- Downloading, installing, uninstalling and hiding need an **elevated** console; without admin rights WUA answers
  `0x80240044` and the program explains it with its hint.
- `install` without `--yes` only shows the plan (touches nothing); `uninstall` without `--yes` does nothing.
- `uninstall` of a KB that is not installed ends with code 1.
- The exe uses the graphical subsystem: in an interactive console (cmd, PowerShell) the prompt comes back before
  the command finishes and the output appears afterwards. To wait for it to end and get its exit code:
  `start /wait ferreupd search` in cmd, or `ferreupd search | Out-String` in PowerShell.
- `-lang es|en|auto` (or `-lang=en`, `/lang en`) chooses the language for that run only (`auto`: that of
  Windows); a language that does not exist is reported (in the console or, in the window, in the activity log)
  and the usual one is used.
- The help (`--help`, `help <command>`) is shown in the chosen language; `clap`'s error messages and the
  value names (`<COMMAND>`, `[OPTIONS]`) are always in English.
- Blacklisted KBs are skipped in `download`/`install` (unless `--force` is given) and are flagged
  `| BLACKLISTED` in `search`.
- `diag` reads the whole log by default (`--tail-mb 0`); with `--tail-mb 8`, only the tail (also
  if the file is in UTF-16). It counts
  components not found, `CorruptManifest` marks, resolution failures, `ERROR_SXS_ASSEMBLY_NOT_FOUND`,
  automatic repair and packages marked for removal, and ends with a verdict + steps.

## Building

Requires Rust (`stable`) and, with the `x86_64-pc-windows-gnu` target, a MinGW that provides `dlltool.exe`,
`windres.exe` and `gcc` (needed by the `windows` crate and the resources). `build.rs` looks for `windres`
in `WINDRES`, the PATH or the WinLibs WinGet package; if it is not found or fails, the build stops
(with `FERREUPD_SIN_RECURSOS=1` it builds without icon or manifest, for testing only):

```powershell
winget install --id BrechtSanders.WinLibs.POSIX.UCRT --exact
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup override set stable-x86_64-pc-windows-gnu   # only in this folder
.\build.ps1                 # adds cargo + MinGW to the PATH and runs `cargo build --release --locked`
```

The exe ends up in `target\release\ferreupd.exe`. `build.ps1` replaces the paths of your computer that the compiler
stores in the exe (`C:\Users\<name>\...`) with neutral names (added to any `RUSTFLAGS` you already
have), and the release profile in `Cargo.toml` strips the symbols (`strip = true`), where the import libs
generated by `dlltool` leave that path: use `.\build.ps1` for the exe you are going to publish. The GNU target is required: with the MSVC one (which rustup installs by default on Windows) the
manifest cannot be embedded, and `build.rs` stops the build with an explanation.

Quality: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` (with the lints in
`[workspace.lints]` in `Cargo.toml`: `clippy::pedantic` and some from `nursery`, each exception with its reason) and
`cargo test --workspace` (102 tests: 99 for the program and 3 for the macros; 4 more ignored, see below) all pass. One of the 99 creates and deletes a temporary key in
`HKCU\Software` to check that the DACL of the facilitators is left as it was.
`python tools/i18n.py check` checks that the translations are complete (including the command-line
help). `cargo test -- --ignored` also runs 4 tests that touch the real system:
`busqueda_real_por_origen` (a real search for each registered source, read-only, takes ~1 min),
`installer_busy_responde` (asks the real Windows Update whether it is installing), `ventana_de_error_interactiva`
(opens the test error window and waits for the retry button to be pressed) and `reanuda_descarga_real` (downloads
a small file, cuts it off halfway and checks that it continues from there).

## Structure

| File | What it does |
|---|---|
| `src/wu.rs` | COM: session -> searcher (search/history), downloader, installer (install/uninstall), `#[implement]` callbacks for search/download/installation, `SetIsHidden`; `UpdateKey` to work by KB/title without keeping COM; online/offline modes |
| `src/agent.rs` | Persistent COM thread with the WUA session and the `IUpdate` objects of the last search; receives commands through a channel, sends progress/results to the GUI with `PostMessageW` (download, install, uninstall, hide, manual mode, `wsusscn2.cab` download) |
| `src/manual.rs` | Manual mode: HTTP download of each update and installation/removal with `wusa`, `msiexec` or `DISM` (includes special arguments for .NET/Office) |
| `src/net.rs` | HTTP/HTTPS download with WinHTTP (redirects without downgrading from https to http, progress, cancellation; writes to `.part` and only renames if it arrives complete; retries and resumes with `Range`/`If-Range` and `.part.meta`) and safe folder names |
| `src/trust.rs` | Absolute paths of System32 tools and Authenticode verification (Microsoft root) on a handle that locks the file while it is installed |
| `src/tweaks.rs` | Windows Update policies (Auto Update, drivers, Store, Settings page, server blocking), facilitators (DACL of the service keys), autostart (HKCU\Run), SkipUAC scheduled task (created with `schtasks.exe` from an XML in the protected folder and launched with the Task Scheduler COM API), control of the `wuauserv` service (SCM) |
| `src/errors.rs` + `src/errors_table.rs` | 379 `WU_E_*` codes generated from `wumgr/UpdateErrors.cs` with `tools/gen_errors.py` + actionable hints (CBS, permissions, HTTP) |
| `src/info.rs` | Registry: `ProductName`, `DisplayVersion`, `CurrentBuild.UBR`, `EditionID`, pending restart keys |
| `src/config.rs` | `config.ini` (normalized `[blacklist]` and `[options]` with WuMgr's preferences) |
| `src/diag.rs` | Streaming read of `CBS.log`, extraction of symptoms and verdict |
| `src/gui/mod.rs` | Win32 graphical interface: window state (`App`), controls, drawing utilities and error window |
| `src/gui/window.rs` | GUI startup (single instance, UAC elevation), message loop and window procedure |
| `src/gui/{lists,paint,events,nav,results,options,tray,actions}.rs` | `App` methods by area: lists (ListView with sorting and grouping), layout and painting (custom draw), events, navigation, agent results, options, tray and actions |
| `src/main.rs` | Startup (GUI without arguments or with WuMgr-style flags, `--elevated`, CLI with arguments) |
| `src/theme.rs` | Light/dark theme: palettes (blues from the logo), Windows controls in dark mode and hand-painted checkboxes |
| `src/i18n.rs` | Active language, available languages (`lang/*.po`), automatic mode based on the Windows language and translation of clap's help |
| `i18n-macros/` | `t!`/`tf!` macros: they read `lang/*.po` at build time and leave one literal per language (with `tf!`, a translation with malformed braces or with `{...}` placeholders different from the original does not compile, and the error says which `.po`) |
| `lang/*.po`, `tools/i18n.py` | Translations and the tool to check them, update them or start a new language (see [`lang/README.en.md`](lang/README.en.md)) |
| `assets/ferreupd.manifest` | Manifest: Common Controls 6, PerMonitorV2, asInvoker |
| `assets/ferreupd.rc`, `assets/ferreupd.ico` | Icon (logo, from 16 to 256 px) + VERSIONINFO (compiled with `windres`); `assets/logo.png` is the logo at 256 px |
| `build.rs` | Resources: compiles `ferreupd-res.o` and its own `default-manifest.o` in `OUT_DIR` (+ `-B`) |

## Technical notes

- The `windows` crate 0.101 provides `Win32::System::UpdateAgent` (WUA interfaces + `WU_E_*` constants),
  with `windows-core 0.101` for the COM callbacks (`#[implement]` + `IUnknownImpl`).
- The CLSIDs are exported as constants (`UpdateSession`, `UpdateCollection`, `UpdateDownloader`,
  `UpdateInstaller`): there is no need to declare them by hand.
- Operations identify themselves with `SetClientApplicationID("ferreupd")`: they will appear in the history
  under that name, different from `MoUpdateOrchestrator` (Windows Update) or `Update Manager for Windows` (original WuMgr).
- The GUI uses only native Win32 (common controls v6, ListView, GDI) with no extra dependencies, with its own
  colors (light or dark theme, `src/theme.rs`), and respects per-monitor scaling (PerMonitorV2 + `WM_DPICHANGED`).
- The GUI does not keep COM objects: it talks to the `agent` thread, which holds the WUA session and the `IUpdate`
  objects of the last search (avoids searching again for every operation).
- The release exe uses the GUI subsystem (`#![windows_subsystem = "windows"]`): double click = window,
  no console. With arguments it attaches to/inherits the parent's console for the CLI.
- MinGW-W64 autolinks `default-manifest.o` through its gcc spec; `build.rs` compiles its own in
  `OUT_DIR` and passes `-B<OUT_DIR>` so that its own manifest (CC6 + PerMonitorV2) prevails.
- `MaxDownloadSize` of an LCU reports tens of GB (e.g. 92,832 MB for KB5143579): that is what
  WUA returns on this machine, not a bug in the port (which is why the column is called "Max. size").
- `config.ini` and working data: `%APPDATA%\ferreupd\config.ini` and `%LOCALAPPDATA%\ferreupd`
  (`Updates`, `wsusscn2.cab`, `panic.log` if the interface closes because of an internal error). What manual
  mode installs is downloaded to `%ProgramData%\ferreupd\Updates` (it can be deleted as administrator).
- Known limitation: if a standard user elevates with the credentials of *another* administrator account,
  the elevated instance uses that account's profile (its `config.ini` and its blacklist; manual mode
  downloads go to `%ProgramData%\ferreupd\Updates`, shared by all accounts).
- Updates are identified by `UpdateID` (two drivers with the same title, or two packages with the same
  KB, are different updates); the elevated instance receives `id=<UpdateID>`.

## Error code table

`src/errors_table.rs` is not edited by hand: it is generated from `wumgr/UpdateErrors.cs` in the WuMgr repository.

```powershell
git clone https://github.com/DavidXanatos/wumgr ..\wumgr
python tools/gen_errors.py ..\wumgr\wumgr\UpdateErrors.cs
```

The script keeps the original order and formats the result with `rustfmt`.

## Credits and license

- [WuMgr](https://github.com/DavidXanatos/wumgr), by DavidXanatos: the original program this is a
  port of. Its features, its options, its arguments and the error code table come from it.
- [WinSlim Update](https://github.com/Christianlg97/WinSlim-Update), another WuMgr derivative: it inspired several
  0.5.0 features, such as the filter by type or the error window with `Copy diagnostics` and retry
  (written from scratch here, without copying its code).

ferreupd is distributed under the GNU General Public License v3.0, like WuMgr: see [LICENSE](LICENSE).
