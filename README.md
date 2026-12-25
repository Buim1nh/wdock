# wdock

**English** · [Tiếng Việt](README.vi.md)

wdock is a macOS-style top bar, dock and Dynamic Island for Windows 11, written in Rust.

- Resource targets: under 25 MB of RAM, close to 0% CPU when idle, and 0% while a game is running.
- It injects no code into other processes, uses no keyboard hooks and makes no network calls (the optional lyrics bridge only listens on `127.0.0.1`), so it is safe next to anti-cheat software.
- It runs on top of explorer instead of replacing it, so Windows features keep working and quitting wdock brings the normal taskbar back.

[![wdock demo](docs/media/demo.gif)](docs/media/demo.mp4)

*The demo shows the dock's magnification, the launcher, the tray icons, the calendar and quick settings. Click it for the 1080p MP4.*

[![Bookmarks and clipboard text tour](docs/media/bookmarks-clipboard.gif)](docs/media/bookmarks-clipboard.mp4)

*Bookmarks, file groups, search and memory-only clipboard text in wdock 0.6.0. Recorded from the running app with sample data; click for the 1080p video.*

## Contents

- [Screenshots](#screenshots)
- [Features](#features)
- [How it works](#how-it-works)
- [Installation](#installation)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [Configuration](#configuration)
- [Troubleshooting](#troubleshooting)
- [Uninstalling](#uninstalling)
- [Development](#development)
- [Measurements](#measurements)

## Screenshots

All screenshots are 1920×1080.

| | |
|---|---|
| ![Desktop with the top bar and dock](docs/media/desktop.png) | ![Dock magnification](docs/media/dock.png) |
| Top bar and dock | Dock magnification and labels |
| ![Launcher](docs/media/launcher.png) | |
| Launcher (Win+Alt+Space) | |
| ![Calendar](docs/media/calendar.png) | ![Quick settings](docs/media/quick-settings.png) |
| Calendar | Quick settings with the Wi-Fi and sound-output lists open |
| ![Dynamic Island, expanded Files tab](docs/media/island.png) | |
| Dynamic Island, expanded Files tab | |
| ![Bookmarks with pinned files and groups](docs/media/bookmarks.png) | ![Clipboard text history with a pinned entry](docs/media/clipboard.png) |
| Bookmarks: references, groups, search and pinning | Clipboard text: copy, pin, pause and clear |

## Features

### Top bar

- Launcher button and overview button.
- Windows virtual desktop buttons, synchronized across monitors (Windows 11 24H2 build 26100.2605 or later 26100 builds, or 25H2 build 26200). On other builds the buttons are hidden because the shell interface is undocumented.
- Title of the active window.
- System tray, hosted by wdock itself: tray icons, balloons and overflow work as in the taskbar.
- Volume, network and battery indicators that open quick settings.
- A clock that opens a calendar.

### Quick settings

- **Network:** the connection row expands into the visible Wi-Fi networks.
  - Each network shows its name, signal bars, a lock if it is secured, and "Connected" for the current one, sorted by signal. A button rescans.
  - Clicking a network that has a saved profile connects to it. For a new network wdock never asks for a password itself; it opens Windows' own Wi-Fi flyout, where you pick the network and type the password.
  - When Windows reports a captive portal (a network that needs web sign-in), wdock opens the sign-in page in your default browser, once per connection and never over a full-screen app. An **Open sign-in page** button in the list covers portals Windows only reports as local access.
  - A Wi-Fi on/off switch and a Disconnect action. Machines without Wi-Fi show the list as unavailable.
  - Networks are scanned only while the list is open.
- **Bluetooth:** a row below Network expands into paired devices, with connected devices first and battery percentage when Windows exposes it. The row is hidden without a Bluetooth radio.
  - Turn the radio on/off and connect or disconnect paired audio devices. Unsupported devices, denied access and driver failures open Windows Bluetooth settings. Pairing stays in Windows Settings; wdock never asks for a PIN.
  - Wi-Fi and Bluetooth form an accordion. Bluetooth discovery and event subscriptions exist only while its panel is open; opening Quick settings also performs a single background read for the row. Nothing polls.
- **Sound:** a volume slider, plus a list of the active outputs (speakers, headphones, HDMI, Bluetooth).
  - Clicking an output makes it the default for every role, and the slider follows it.
  - This uses the undocumented `IPolicyConfig` interface, as other output switchers do. If Windows refuses, the Sound settings page opens instead.
  - **App volume** expands into the apps that have sound open on the default output, plus System sounds, each with a volume slider and a mute button. An app's sessions are merged into one row, and more than five rows scroll.
  - The list follows apps that start or stop, changes made elsewhere (the Windows volume mixer, the app itself) and a new default output. wdock listens to these events only while the list is open; nothing polls.
- **Microphone and camera:** adjust input level, mute/unmute and select the default microphone in Quick Settings. Camera preview uses wdock's theme, font and rounded controls, with keyboard navigation, an inline error state, a next-camera button and Windows camera settings. Closing the preview releases the camera; no capture runs in the background.
- **Quick toggles:** Project (PC screen only, duplicate, extend, second screen only), Night light, Energy saver and Airplane mode. Each change runs on a worker and reports back; nothing polls while the panel is open.
- **Display:** one brightness slider per screen that can be controlled, named after the monitor: the laptop panel through WMI, external monitors through DDC/CI. Monitors without DDC/CI show nothing. Screens are detected at start, on display changes and after resume (never polled), on a worker thread; dragging sends at most one write per 100 ms plus the final value.
- **Battery** state, and buttons to lock, sleep, sign out, restart, shut down and open Settings. Power actions ask for confirmation.

### Dock

- Pinned and running apps, with a dot under running ones.
- macOS-style magnification and name labels.
- Live window previews on hover.
- Drag to reorder or pin, and a right-click menu. **Force quit** ends the app and every process it started, for apps that keep running in the tray after their window closes.
- Middle-click an icon for a new window; scroll over an icon to step through that app's windows.
- **Unread badges:** a red count on the icon when an app puts one at the start of its window title, as browsers, mail and chat apps do ("(3) Inbox"). Windows offers no way to read the taskbar's own badges.
- An app launched from the dock bounces until its window appears.
- **One dock per monitor:** by default every monitor has a dock with the pinned apps and only the windows on that monitor. Move a window to another screen and its icon moves to that screen's dock. An app opened from a dock opens on that dock's monitor (elevated apps stay where Windows puts them).
- Smart auto-hide: the dock slides away while a window overlaps it and comes back at the bottom edge.

### Dynamic Island

A pill at the top centre of each monitor that expands on hover.

The expanded Island has Media and Files tabs. In wdock settings, enable or disable **Island file shelf** and use **Order (M/F)** to change their order. Media includes the Pomodoro controls.

- **Lyrics:** synced lyrics for Spotify, shown in the expanded Island. This needs the Spicetify companion and an active Spicy Lyrics or Lyrics Plus view; the bridge sends the displayed lyrics to wdock over loopback (`127.0.0.1:43179`, accepted only from the Spotify client). Install it with:

  ```bash
  powershell -ExecutionPolicy Bypass -File extensions\spicetify\install.ps1
  ```

  The script needs Spicetify in `%LOCALAPPDATA%\spicetify` and refuses to overwrite an unrecognized file. **Lyrics background motion** in wdock settings turns the animated background off.

Choose **Island style** in wdock settings for a floating Island or a top-edge Notch; **Notch width** adjusts its compact width. Scroll horizontally over the expanded panel to switch tabs. Scroll up over the tab row to collapse it, then scroll down over the compact shape to reopen it. Vertical scrolling over Files still scrolls the file list.

- **Files:** drag files or folders from Explorer onto the Island, then drag an entry out to a compatible app, click it to open, or use × to remove its reference. Scroll the list if needed. The shelf stores up to 32 paths, not file contents; moving or deleting the original can make a reference unavailable.

- **Bookmarks:** choose **Manage bookmarks** in Files, or search for **Bookmarks** in the launcher (Win+Alt+Space). Add file or folder paths, search, pin, organize into groups, open their location in Explorer or copy their path. Removing a bookmark only removes the reference; deleting a group keeps its items ungrouped. Existing file-shelf entries are imported automatically.

- **Clipboard text:** turn on **Clipboard history (RAM)** in wdock settings, then open **Clipboard** from Files or search for **Clipboard history** in the launcher. Search, copy, pin, remove, pause/resume capture and clear unpinned items. History is off by default and stays in memory, including pinned items: quitting wdock or disabling history clears it. Limits are 100 entries, 32 KiB of UTF-8 text per entry and 1 MiB total. No images, files or automatic pasting are captured. Capture stops while a full-screen app is in front; changes during that time are skipped. Clipboard formats that request exclusion from history are respected when supplied by the source app; this does not detect every secret.

- **Now playing**, for any app that shows Windows' media controls (Spotify, browsers, media players):
  - Title, artist, play/pause, previous/next and a seekable progress bar.
  - The cover art when the app provides one. Many web pages provide none (a browser only passes on what the page declares), so the island then shows the playing app's icon, and while expanded a live view of the playing window.
  - A moving equalizer while something plays. Windows' compositor (DWM) plays this animation, so wdock does no work per frame.
- **Pomodoro:** start, pause and reset from the expanded island. While idle, click the Focus / Break label to choose which length to edit, then use − / + (Focus 5-90 min in steps of 5, Break 1-30 min in steps of 1). The choice is remembered in `%LOCALAPPDATA%\wdock\pomodoro.txt`; `pomodoro_work` / `pomodoro_break` stay the defaults. The compact pill shows the minutes left, and a chime plus a notice mark the end of each focus or break.
- **Privacy dots:** an orange dot while an app is using the microphone and a green one for the camera, with a short notice when one starts. wdock watches Windows' capability consent store with registry change notifications, so it never polls.
- **Notices:** the island briefly expands when brightness, charging, battery, network or the audio device change. Changes made with wdock's own sliders do not expand it. Windows' own pop-ups are left alone, including its volume indicator.

### Launcher and windows

- **Launcher:** fuzzy search over installed apps (Win32 and Store) and Settings pages. It also:
  - **Calculates:** `2^10`, `sqrt(2)*3`, `15% of 80`, `120 + 10%`, `5!`, `0xff`. Enter copies the result.
  - **Converts units and bases:** `5 km to mi`, `72 f in c`, `1.5 gb to mb`, `100 km/h to mph`, `255 to hex`. Length, mass, time, data, volume, speed, area and temperature.
  - **Sets timers:** `timer 10m`, `timer 1h30`, `timer 90s`, `timer 25m tea` or `timer 15:30` (tomorrow if that time has passed), up to 7 days. The first result says how long and when it rings; Enter starts it. `timer` alone lists the running ones, soonest first; Enter on one cancels it. When a timer ends, Windows' notification sound plays and the Dynamic Island shows it with its label; with the island or its notices off, or the island open under the pointer, a card appears under the top bar instead. A timer that ends while the PC sleeps rings as soon as it wakes; one that ends behind a full-screen app waits until you leave it; one that ends on the lock screen sounds at once and shows again after you unlock. Timers are kept in `%LOCALAPPDATA%\wdock\timers.txt`: wdock must be running to ring, and one that ended while it was closed rings at the next start.
  - **Switches to open windows** whose title or app name matches.
  - **Finds files and folders** by name in recent items and your Desktop, Downloads, Documents, Pictures, Videos and Music (three folder levels deep). The list is made when the launcher opens and freed when it closes; nothing indexes in the background.
  - **Opens what you type:** a URL (`github.com`, `localhost:3000`) or a path (`C:\Windows`, `~/Downloads`, `%APPDATA%`).
  - **Runs commands** like Win+R: `> ping 1.1.1.1 -t`.
  - Offers a **web search** for anything typed, as the last result. Only your browser goes online; wdock itself makes no network calls.
  - Ctrl+A selects what you typed, Ctrl+C copies it, Ctrl+V pastes. About 80 Settings pages are searchable by name (Volume mixer, Startup apps, HDR, Printers, Proxy and more).
- **Overview** of the current Windows desktop's windows. Click a desktop number to switch; drag an overview window to a desktop to move it.

### Tray icons

- Drag an icon onto the chevron to hide it, or drag one from the popup onto the top bar to show it. The right-click menu also offers **Hide from top bar** and **Show on top bar**.
- wdock reads Windows' notification-area preferences when it can identify an icon; changes in Windows are followed unless an explicit wdock choice overrides them.
- The choice is saved per app in `%LOCALAPPDATA%\wdock	ray-hidden.txt`, matched by the executable's name (and by the icon's GUID when the app gives one).
- The same menu has **Open the app's menu**, which passes the click on to the app.

### Game mode

While a full-screen app (a game, a full-screen video, F11 in a browser) is in front, the bars and the island on that monitor are hidden and stop drawing and running timers. wdock also stops following window movement inside the game, so it uses 0% CPU.

Games that run exclusive full screen at another resolution (for example CS2/CS:GO stretched to 4:3 at 1440×960) change the display mode as they start. wdock also recognises them by Windows' Direct3D full-screen state, and holds the bar rebuild that a display change normally triggers until the game leaves, so no window appears over the game and knocks it back to the desktop.

To override the detection for one app, list its executable in `config.toml`:

```toml
[game_mode]
always = ["cs2.exe"]   # hide the bars while it is in front, even windowed or borderless
never = ["vlc.exe"]    # keep the bars, even full screen
```

## How it works

Explorer stays the Windows shell ("hybrid mode"), and wdock runs alongside it:

- **Explorer's taskbar** is hidden with auto-hide plus SW_HIDE. Its original state is saved to `%LOCALAPPDATA%\wdock\taskbar.txt` and restored when wdock exits, crashes for good, or the session ends.
- **The top bar** is registered as an AppBar, so explorer keeps maximized windows below it.
  - wdock checks that the strip is really reserved after building the bars and after a full-screen app closes.
  - If explorer stops honouring it, wdock registers again, and as a last resort sets the monitor's work area itself (restored on exit).
- **The dock** reserves no space in smart mode. With `auto_hide = "off"` it registers a bottom AppBar too.
- **The tray**: wdock owns the window that apps send tray icons to, and forwards the messages it does not handle to explorer's taskbar.
- **Shortcuts**: wdock registers its shortcuts with `RegisterHotKey` (no keyboard hook), only on combinations Windows does not use, so Windows' own shortcuts (Alt+Tab, Win+Tab, Win+Shift+S, ...) keep working.
- **Rendering**: Direct2D on the CPU (WARP) by default, composed with DirectComposition and DWM acrylic. Everything is event-driven; no timer runs while nothing changes.

## Installation

### From a release (recommended)

1. Download `wdock-setup-<version>.exe` from the [latest release](https://github.com/Buim1nh/wdock/releases/latest).
2. Run it and pick your options, then **Install**. It installs for your account (no admin), starts wdock and lists it in **Settings > Apps**.
3. Windows SmartScreen may warn because the file is not code-signed: choose **More info > Run anyway**.

![The setup window](docs/media/setup.png)

The setup window offers:

| Option | Default |
|---|---|
| Start wdock when I sign in | on |
| Start wdock when setup finishes | on |
| Add to the Start menu | on |
| Also install agent-usage-bar (AI agent usage in the tray) | off (on when it is already installed) |
| Theme: follow Windows, dark, light | follow Windows |
| Background: translucent (acrylic) or solid | translucent |
| Top bar: on every monitor or the main one only | every monitor |
| Dock: on every monitor with its own windows, on the main monitor only, or one dock that follows the pointer | every monitor |
| Dock hiding: when a window covers it, always auto-hide, always visible | hide when covered |
| Dynamic Island, and its animated equalizer | on, on |

Running the setup again updates wdock and shows your current settings, so you can also use it to change them. Only the options you change are written to `config.toml`.

To remove wdock, use **Settings > Apps > wdock > Uninstall**, or run `%LOCALAPPDATA%\Programs\wdock\uninstall.exe --uninstall`. agent-usage-bar has its own entry in Settings > Apps.

**Updates:** when the setup window opens it asks GitHub for the latest release. If that is newer than the version inside the setup, a **Get wdock x.y.z (newer)** button downloads the newer setup, checks it against the release's `SHA256SUMS.txt` and runs it. Offline, nothing is shown. This is the setup's only network call; wdock itself still makes none, and a silent `/S` run does not check.

For a silent install, run `wdock-setup-<version>.exe /S`, optionally with `/WithUsage /NoSignIn /NoStart /NoShortcut /NoIsland /NoEqualizer /Theme=auto|dark|light /Backdrop=acrylic|solid /TopBar=all|primary /Dock=all|primary|follow /AutoHide=smart|on|off`. A silent run that fails writes the reason to `%TEMP%\wdock-setup.log`. The uninstallers take `/S` too.

The release also has a portable zip with `wdock.exe` and the install scripts.

### From source

Building needs the [Rust toolchain](https://rustup.rs) (stable, edition 2024) with the MSVC target, the rustup default on Windows. With the GNU toolchain the setup builds without its themed controls. Installing does not need admin rights.

```bash
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

The script:

1. Builds the release binary.
2. Copies it to `%LOCALAPPDATA%\Programs\wdock\wdock.exe`.
3. Registers a per-user scheduled task named `wdock` that runs `"<exe>" --guard` at every sign-in.
4. Starts wdock immediately.

A scheduled task is used rather than the `Run` registry key: when the script runs from a terminal inside a packaged (MSIX) app, Windows redirects its `HKCU` writes into that package, and explorer would never see a `Run` entry.

Options:

| Option | Effect |
|---|---|
| `-NoBuild` | use the existing `target\release` build |
| `-NoStart` | install without starting wdock |
| `-WithUsage` | also install [agent-usage-bar](https://github.com/Buim1nh/agent-usage-bar) (see below) |
| `-UsageRepo <path>` | where agent-usage-bar's source is (default: a sibling `agent-usage-bar` folder, cloned there if missing) |

Quit wdock before installing over a running copy.

**agent-usage-bar** is an optional, separate tray app that shows Claude, Codex and Antigravity usage limits (and a GitHub contribution graph) on wdock's top bar. It is kept out of wdock so that wdock itself still holds no credentials and makes no network calls. It starts at sign-in from its own scheduled task. It is off by default.

**The guard**: the `--guard` process started at sign-in runs the shell as a `--shell` child.

- If the shell crashes, the guard restarts it after about 1 second.
- After 3 crashes within 60 seconds, it gives up and brings explorer's taskbar back.
- Only one guard runs per session.

## Keyboard shortcuts

| Keys | Action |
|---|---|
| Win+Alt+Space | Launcher |
| Win+Alt+O | Overview of the current desktop's windows |
| Win+Alt+V | Clipboard text history |
| Win+Alt+J | Bookmarks and file groups |
| Win+Ctrl+Left / Right | Previous / next virtual desktop (Windows' own shortcut) |
| Ctrl+Alt+Shift+Q | Quit wdock and bring explorer's taskbar back |

Change or turn off the first four in the `[shortcuts]` section of `config.toml` (for example `overview = "Ctrl+Alt+Tab"`, or `""` to turn it off); the change applies when the file is saved. If another app already owns a shortcut, wdock logs it and skips it; everything stays reachable from the top bar and the launcher. Overview does not open while a full-screen app is in front; the launcher, clipboard and bookmarks do not open while a game holds exclusive full screen (opening one would minimize it).

## Settings

Changing options does not need the setup again. Click the status icons in the top bar, then **wdock settings**. The panel is grouped like `config.toml` and changes:

- **Appearance:** theme, accent colour (System, Blue or a preset; a `#RRGGBB` value from the file shows as Custom), backdrop and its opacity, font (and **Use font in Windows** / **Windows default font**), renderer (software or GPU)
- **Top bar:** which monitors (all, primary, the others, or one by number on a multi-monitor PC), height, 24- or 12-hour clock, date style, tray icons shown before the overflow chevron
- **Dock:** which monitors (the same choices, plus one dock that follows the pointer), which windows (all or this monitor; a dock on every monitor shows its own by default), auto-hide, hover effect (magnify or glass), icon size and hover size
- **Dynamic Island:** on/off, which monitors (like the top bar by default), style (Island or Notch) and notch width, status notices, animated equalizer, lyrics background motion, file shelf and tab order, opt-in text clipboard history in RAM, Pomodoro focus and break length
- **Shortcuts:** click a row, then press the new combination (it needs Win, Ctrl or Alt). **Esc** cancels and **Del** turns the shortcut off. A combination already used by another wdock shortcut is refused. Only keys sent to the open panel are read; there is still no keyboard hook.
- start at sign-in (a per-user scheduled task named `wdock`, the same one the setup creates)

Each change is saved to `config.toml` (comments and other keys are kept) and applies at once. **Open config file**, or the **Game mode apps** row, opens the file in your default editor for the rest: lists such as `[game_mode]`, `[tray] overflow` and `[dock] pinned`, and custom date, time or accent values.

## Configuration

The configuration file is `%APPDATA%\wdock\config.toml`. wdock creates it from a commented template on first run.

- Save it as UTF-8 without a BOM.
- Edits apply as soon as the file is saved; wdock watches the folder with a change notification, so nothing polls. A file that does not parse is ignored (the reason goes to `wdock.log`) and the running settings stay. While a full-screen app is in front, the change waits until it leaves.

| Section | Main settings |
|---|---|
| `[appearance]` | `theme` = `"auto"`, `"dark"` or `"light"`; `backdrop` = `"acrylic"` or `"solid"`; `font` = `"auto"` (SF Pro when installed, else Segoe UI Variable) or any installed family; `accent` = `"system"` (Windows accent colour), `"blue"` or `"#RRGGBB"`; optional `opacity` (20–100) for how much the backdrop covers what is behind |
| `[performance]` | `renderer` = `"software"` (WARP, about 10 MB, never wakes a discrete GPU) or `"gpu"` |
| `[topbar]` | `height` (30), `monitors` (`"all"`, `"primary"`, `"secondary"` for every other monitor, or a number such as `"2"`, counted left to right), `date_format`, `time_format` |
| `[tray]` | `max_visible` icons before the overflow chevron (12), `overflow` executable fragments always hidden |
| `[dock]` | `icon_size` (32), `hover_effect` (`"magnify"` or `"glass"`), optional `hover_size`, legacy `magnification` (2.0), `monitors` (`"all"` by default; like the top bar's, or `"follow"`: one dock that moves to the monitor where the pointer reaches the bottom edge), `windows` (`"all"` or `"this-monitor"`; left out, `"this-monitor"` when there is a dock on every monitor, otherwise `"all"`), `auto_hide`, `pinned` |
| `[island]` | `enabled` (true), `style` (`"island"` or `"notch"`), `notch_width` (200), `file_shelf` (true), `clipboard_history` (false, memory-only text), `widget_order` (`["media", "files"]`), `lyrics_background_motion` (true), `pomodoro_work` (25), `pomodoro_break` (5), `notices` (true), `animate_equalizer` (true), optional `monitors` (like the top bar's; left out, it follows the top bar) |
| `[game_mode]` | `always`, `never`: executable names (`"cs2.exe"`) that always or never use game mode |
| `[shortcuts]` | `launcher` (`"Win+Alt+Space"`), `overview` (`"Win+Alt+O"`), `clipboard` (`"Win+Alt+V"`), `bookmarks` (`"Win+Alt+J"`); `""` turns one off |

To use the font in Windows itself, open wdock settings and click **Use font in Windows** (asks for administrator rights; sign out and back in to apply). It substitutes the Segoe UI families and installs missing `.ttf`/`.otf` files from `%LOCALAPPDATA%\wdock\fonts` first. **Windows default font** undoes it. SF Pro is not bundled because Apple does not allow redistribution; see `fonts\README.md`.

When no wdock pin list exists, wdock imports Windows taskbar pins in order and copies their shortcuts to its own data directory. Subsequent changes are saved only to `%LOCALAPPDATA%\wdock\pinned.txt`; they do not change Windows taskbar pins. If import fails, the configuration list is used temporarily and import is retried at the next start. The Windows interface used for the import is undocumented.

Discord, Slack, GitHub Desktop and other apps that update into a new version folder keep their place in the dock. wdock pins them by their Start menu ID when they have one; a pin whose folder is gone moves to that ID, or to the newest folder of the same name. If the result is not clear, the pin is hidden for that run, stays in `pinned.txt` and the reason is logged.

State and logs live in `%LOCALAPPDATA%\wdock\`:

| File | Contents |
|---|---|
| `logs\wdock.log`, `logs\wdock-guard.log` | logs (rotated at 2 MB) |
| `pinned.txt` | pinned apps, in dock order |
| `tray-hidden.txt`, `tray-shown.txt` | explicit tray icon placement choices |
| `bookmarks.toml` | file/folder references, pins and groups; the old `island-files.txt` is kept as a migration backup |
| `taskbar.txt` | explorer's original auto-hide state |
| `running` | exists while wdock runs; if it is still there at the next start, `wdock.log` says the last run was killed or crashed |

## Troubleshooting

| Problem | What to do |
|---|---|
| The top bar covers maximized windows | wdock repairs this itself within a few seconds (see [How it works](#how-it-works)). It happens when explorer's AppBar manager gets stuck, for example after wdock was restarted many times in a row. If it persists, restart explorer from Task Manager. |
| Explorer's taskbar did not come back after wdock was killed | Run `"%LOCALAPPDATA%\Programs\wdock\wdock.exe" --restore-taskbar`. |
| wdock lags, or the dock stops appearing | Type `reload` in the launcher (Win+Alt+Space) or click it at the end of wdock's settings. If the UI does not respond, run `"%LOCALAPPDATA%\Programs\wdock\wdock.exe" --reload`. The state at that moment goes to `wdock.log`. |
| A tray icon is missing | Restart the app that owns it. wdock asks apps to re-add their icons at start and again after 5 seconds. |
| The island shows no cover for a video | The page declares no artwork. The island shows the app's icon instead, and a live view of the window when expanded. |
| wdock does not start at sign-in | Check that the `wdock` task exists in Task Scheduler, or run `scripts\install.ps1 -NoBuild` again. |

## Uninstalling

```bash
powershell -ExecutionPolicy Bypass -File scripts\uninstall.ps1
```

The script:

1. Removes the sign-in task (and the `Run` key entry left by older installs).
2. Stops the guard, then the shell.
3. Restores explorer's taskbar (and any windows an older version left hidden).

`-RemoveFiles` also deletes the installed binary, and `-RemoveData` also deletes logs, caches and state. Your configuration is kept either way.

## Development

| Command | Purpose |
|---|---|
| `cargo run --release -- --dev` | run under a development supervisor that restarts on crashes and logs to `wdock-dev.log` |
| `cargo test --release` | unit tests |
| `cargo clippy --release --workspace` | lints (currently no warnings) |
| `cargo build --release -p wdock && cargo build --release -p wdock-setup` | the installer, with `wdock.exe` embedded (`crates/wdock-setup`) |

Command-line modes:

| Argument | Mode |
|---|---|
| none or `--shell` | the shell |
| `--guard` | the sign-in supervisor |
| `--dev` | the development supervisor |
| `--reload` | rebuild the running shell, or restart it if it is hung, then exit |
| `--restore-taskbar` | restore explorer's taskbar and hidden windows, then exit |

The source is in `crates/wdock/src`:

| Path | Contents |
|---|---|
| `app.rs` | message loop, shortcuts, game mode, AppBar checks |
| `ui/` | Direct2D bars, the dock, the island, popups, composition layers |
| `platform/` | Win32 wrappers, the tray host, AppBars, window events |
| `services/` | audio, network and Wi-Fi, power, brightness, media session, lyrics bridge, app index, icons |
| `model/` | configuration, windows, tray, pins, search, Pomodoro, timers, island file shelf |

Outside the crate: `crates/wdock-setup` (installer), `extensions/` (Spicetify lyrics bridge and the WDock Lyrics browser extension), `scripts/` (install, uninstall, Windows font). Coding agents should read [AGENTS.md](AGENTS.md) first.

GitHub Actions runs Clippy (warnings fail the build), the tests and the Spicetify bridge tests on Windows for every pull request and push to `main`.

To release: merge the `Release x.y.z` commit, then push the tag `vx.y.z`. The release workflow checks that the tag matches the version in `Cargo.toml`, runs the tests, builds `wdock-setup-x.y.z.exe`, `wdock-x.y.z-x64.zip` and `SHA256SUMS.txt`, and opens a draft release with them. Its notes come from `docs/release-notes/vx.y.z.md` when that file exists, otherwise from GitHub's generated notes. Publish the draft from the Releases page.

## Measurements

Release build on Windows 11, two 1080p monitors.

| Item | Result |
|---|---|
| Private memory (shell / guard) | ~17 MB after start, ~18–20 MB after using the launcher, quick settings and settings / ~1.7 MB |
| CPU when idle | 15–110 ms per 60 s (under 0.2%) |
| CPU while media plays (animated equalizer) | ~16 ms per 60 s; DWM's own load unchanged |
| CPU with a full-screen app in front | 0 ms over 20 s; a 20-minute TFT match: no CPU, memory flat |
| Full-screen (F11) detection | ~15 ms |
| Leaks (200 overview toggles + 20 launcher cycles; 30 launcher opens) | handles stable, GDI 40–43, memory plateaus at ~19.5 MB |
| Shell crash | the guard restarts it in ~1 s; tray icons return and the taskbar stays hidden |

## License

MIT
