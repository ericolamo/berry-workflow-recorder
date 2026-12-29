# Berry Workflow Recorder

A desktop app that records a workday of your screens into one video file. You can drag that file into an AI tool yourself. The app does not review it. Works fully offline. The only internet connection is a check for updates; recordings never leave your computer.

The window opens when the app launches and when you click the Berry icon in the menu bar (Mac) or system tray (Windows). Closing the window leaves the app running and, the first time, explains how to quit from that icon. Opening the app again shows the window that is already running instead of saying it is already open. The tray menu is still there for Start, Pause, Stop, Delete, and Quit. Quit stops the encoder and exits.

![Record tab](docs/screenshots/record.png)

![Settings](docs/screenshots/settings.png)

The screenshots are the bundled window rendered in a browser with sample displays, so the buttons are not wired to a recorder in the picture. Light and dark follow the operating system. Dark looks like this:

![Record tab in dark](docs/screenshots/record-dark.png)

## Install

Download a build from the GitHub Actions artifacts on this repo, or from a GitHub Release a person published by hand from those artifacts. The app does not check for updates. Tell people about a new build in Slack or email, then they download it again.

- **Windows 10 or 11:** run the NSIS installer (current user, no admin prompt). It adds Berry Workflow Recorder to the Start menu. Or unzip the portable zip and run `ai-workflow-recorder.exe`. The portable zip must keep `ffmpeg-x86_64-pc-windows-msvc.exe` in the same folder as the app.
- **macOS 12.3 or later, Apple Silicon and Intel:** open the matching `.dmg` and drag Berry Workflow Recorder to Applications. The app is ad-hoc signed, not signed with an Apple Developer ID. The first open needs a right-click → Open, or System Settings → Privacy & Security → Open Anyway. If macOS says the app is damaged, see `docs/mac-install.md`. Intel Macs use the `x86_64` image. Apple Silicon uses the `aarch64` image. Do not run the app from the disk image or from Downloads.

Windows 10 (recent) and Windows 11 already include the WebView2 runtime the window uses. The installer does not download it. If a machine is missing WebView2, install Microsoft's offline runtime separately. The recording path itself is the capture loop and FFmpeg, not the webview.

There is no account and no email. On a Mac, the only first-run step is the system Screen Recording permission. The app does not use the microphone or the camera. After allowing Screen Recording, quit the app and open it again before pressing Start. Full Mac install steps are in `docs/mac-install.md`.

## Use

The window has two tabs: Record and Settings. The Record tab includes a short privacy note under the buttons. The icon in the menu bar on macOS and the system tray on Windows uses the same colors. A left click opens the window. A right click opens the menu.

| Icon | Meaning |
| --- | --- |
| Neutral | Not recording. Nothing is captured. |
| Red | Recording every selected display. |
| Yellow | Paused. Nothing is captured. |

- **Start** begins a session. Displays are detected at that moment. A later plug or unplug is picked up the next time you press Start.
- **Pause / Resume** keeps the same session. Paused time is left out of the file and out of the elapsed clock. Use pause for banking, passwords, or private messages.
- **Stop** joins the session into one file in the folder from Settings. The window leaves Saving, shows the full path, and offers Open folder and Open file. The default name is `WorkflowRecording-YYYY-MM-DD-HHMM.mp4`. If that name exists, the app adds `-2`, `-3`, and so on.
- **Delete** removes the latest file after a confirmation, unless Settings says to keep recordings.
- **Quit**, from the tray menu, stops a running session, saves the file, then exits.

There are no hotkeys. Recording never starts on its own.

### Settings

Settings are stored in `settings.json` in the app's local data folder. They apply to the next Start. A session already running keeps the folder, name, and picture it began with.

- **Resolution** and **Frames per second** are dropdowns. Resolution is Native, 75%, 50%, 1080p equivalent, or 720p equivalent. Frame rate is 0.5, 1, 2, 5, or 10. The page shows an estimated size for an 8-hour day from the current choice and the detected displays.
- **Low, Standard, and High** are shortcuts that fill those two dropdowns. Standard is the default: 1080p equivalent at 1 fps. Low is 720p at 0.5 fps. High is native resolution at 2 fps. Changing a dropdown yourself clears the shortcut.
- **Save recordings to** is a folder on this computer. The default is the Desktop, including a Desktop that OneDrive has redirected. Choosing a folder writes a tiny file there and deletes it, and warns immediately if that write is refused. On Stop, a recording on the same drive is moved into place. A recording on another drive is copied to a temporary name in the folder and then renamed, with a few retries if the folder is briefly locked. If the chosen folder still refuses the file, the app tries Videos, then Documents. If those refuse too, the file stays in the app data folder. In every case the window shows where the file actually is.
- **File name** is a pattern. The default is `WorkflowRecording-{date}-{time}`. `{date}` is YYYY-MM-DD, `{time}` is HHMM, and `{computer}` is this computer's name. The page previews the file name and rejects characters that cannot be in a file name.
- **Displays to record** lists the detected monitors. Uncheck one to leave it out next time. The diagram on the Record tab shows the same set.
- **Launch at login** is off by default. On Windows it writes a current-user Run key. On macOS it writes a LaunchAgent in your home folder.
- **Thin red border while recording** is off by default. When it is on, each display gets a red frame for as long as the icon is red. Clicks pass through the frame.
- **Old recordings** stay until you delete them. "Ask before deleting" confirms. "Keep them" disables Delete and tells you to remove the file yourself. Nothing expires on its own.

The picture is every display in one frame, arranged the way the OS arranges them, including mixed portrait and landscape. Empty areas are black. There is no audio. The mouse cursor is included when the capture API includes it.

To ask for a review, drag the file into your own AI tool. A prompt that asks for the three buckets is below.

```text
Watch this screen recording of my workday. All of my monitors are in one frame, laid out as they sit on my desk. The video is about 1 frame per second and has no audio. Gaps are where I paused for something private.

Reply in three buckets only:
1. Ways to use AI more effectively.
2. Things I'm not yet using AI for.
3. Things I shouldn't own myself.

Be concrete. Name the task you saw.
```

### Mac screen recording permission

Press Start. If macOS has not granted Screen Recording, the system prompt appears and the app explains the rest:

1. System Settings → Privacy & Security → Screen Recording.
2. Turn on Berry Workflow Recorder. If it is already on, turn it off and on again.
3. Quit the app from its menu and open it again.
4. Press Start. The icon turns red.

Until permission is granted, the icon stays neutral and nothing is recorded.

### If the app quits or crashes

Segments of about 12 minutes are written under the app's local data folder (`~/Library/Application Support/Berry Workflow Recorder/sessions` on macOS, `%LOCALAPPDATA%\Berry Workflow Recorder\sessions` on Windows). A crash loses at most the segment that was still open. The next launch joins the finished segments, copies the video into the folder from Settings, and deletes the segments. A segment that never received its file footer is dropped, because it cannot be played. If a join of otherwise finished segments fails, those files stay and the next launch tries again, once without the last segment.

## Build

Requirements: a current stable Rust, and a C toolchain (Xcode on macOS, MSYS2 UCRT64 on Windows, gcc on Linux for the encoder only). The app target is Windows and macOS. Linux runs the logic tests.

```bash
./scripts/build-bundled-ffmpeg.sh
cargo test -p recorder-core
cd src-tauri && cargo tauri build --bundles nsis   # Windows
cd src-tauri && cargo tauri build --bundles dmg    # macOS
```

`RUST_TARGET` selects the sidecar name when it is not the host triple, for example `RUST_TARGET=x86_64-apple-darwin` on an Apple Silicon Mac. The script pins FFmpeg 7.1 and an x264 commit, builds them with `--disable-network`, and refuses to finish if `http`, `tcp`, or any other network protocol is compiled in.

`FFMPEG_PATH` points a dev build at another local binary. The installed app does not need it.

GitHub Actions (`.github/workflows/ci.yml`) runs the tests and builds:

- a Windows NSIS installer and a portable zip
- a macOS `.dmg` for `aarch64-apple-darwin` and `x86_64-apple-darwin`

There is no in-app installer. On launch, and again every 6 hours, the app requests one JSON manifest. If that file lists a newer version, the window shows an Update available pill. The pill opens a What's new panel in the selected language. Download update opens the Windows or Mac file in the browser. Later closes the panel and leaves the pill in place.

The window, tray tooltip, and About item show the version as major.minor, for example `v0.4`. A nonzero patch is kept, so `0.4.1` still reads `v0.4.1`. The installer version stays the full semver (`0.4.0`). The manifest `version` may be `0.3` or `0.3.0`; a missing part counts as 0, and the comparison is still numeric.

## Why Tauri

Tauri 2, not Electron. The recorder is a Rust process plus a local window. There is no Chromium network stack in the recording path. `cargo deny` still bans general HTTP clients (see `deny.toml` and `VERIFY.md`). The one exception is `ureq` with `rustls`, used only by `src-tauri/src/update.rs` for a single manifest GET. Electron can block requests at runtime, but the binary still contains a full browser network stack, which is harder to audit. FFmpeg is a sidecar built without network protocols, not a download at runtime.

The window is local HTML, CSS, and one script. The script calls Rust through Tauri's in-process channel. It does not use `fetch`. The CSP is `connect-src 'none'`, and there is no remote font or image. On Windows the webview is started with flags that turn off background networking, and the installer is set to `webviewInstallMode: skip` so it does not fetch WebView2.

## Design choices

| Question | v1 choice |
| --- | --- |
| Segment length | 12 minutes. |
| Join fails at Stop | Keep the segments and retry on the next launch. A join that fails once is retried without the last segment, which is the one a crash is most likely to have left unfinished. |
| Codec and size | H.264 (libx264), CRF 30, preset `medium`, tune `stillimage`. H.265 is more fragile in browser-based AI tools. The default picture is the Standard shortcut: 1080p equivalent at 1 fps. Native keeps the detected canvas, then both it and the percentage choices are fit inside 8192×8192 so the file stays within H.264 limits. Nothing is scaled up. The aspect ratio is kept. |
| File size | Planning figure is about 40 KB per frame at 3840×2160, scaled by the chosen resolution and frame rate. The Settings tab shows the 8-hour estimate for the current dropdowns. Scrolling, video playback, or a very large desktop can land higher. There is no cap that stops a recording early. |
| Save folder and name | Desktop by default, or any local folder. The file name pattern defaults to `WorkflowRecording-{date}-{time}`. A name that already exists gets `-2`, `-3`, and so on. |
| Old files | Only the user deletes them. Delete asks first, unless Settings is set to keep recordings. Nothing expires. |
| Thin screen border | Off by default. When enabled, a click-through red frame is drawn on each display while the icon is red. |
| Updates | A manifest check on launch and every 6 hours. `0.4` and `0.4.0` compare equal. A newer version shows a pill, then a What's new list (`features_en` / `features_zh_TW`, or the notes string). The title uses the short version (`v0.4`, or `v0.4.1` when the patch is not zero). Download update opens the browser. Nothing is installed by the app. |
| Join | Segments of different sizes are scaled from a filter file, not a huge command-line argument. Empty, unfinished, or video-less pieces are skipped. The session folder stays until the joined file has a real duration. |
| Download link | GitHub Release assets, uploaded by a person from the CI artifacts. |

Capture uses the OS (xcap: Windows GDI and macOS `CGWindowListCreateImage`) at the frame rate from Settings. The app composites those frames onto one black canvas from the OS arrangement, including negative coordinates and mixed portrait/landscape, then pipes raw frames to FFmpeg. That split is what the tests lock in: the layout, the resolution and file-name rules, and the pixels do not need a multi-monitor machine, and FFmpeg only encodes and concatenates local files.

## File size expectations

At the default 1 frame per second, a 10 hour day is 36,000 frames. x264 at CRF 30 on screen content that barely changes compresses those frames hard. A 1920×1080 picture is the default even when the desk is larger, because Standard fits the canvas inside 1080p. Choose Native when you want the full canvas, or 720p and 0.5 fps when you want a smaller file. A single display that is already 1080p or smaller is not scaled down at the default.

## What is verified here

`cargo test -p recorder-core` covers:

- desk layout, including the two-portrait-plus-one-landscape arrangement, negative origins, gaps, Retina scale, and mixed-DPI edge snapping
- pixel compositing, black gaps, and a capture whose size does not match the slot
- H.264 argument lists with no URL and no audio
- settings persistence, the Low / Standard / High shortcuts, resolution scaling, the 8-hour size estimate, file-name tokens, and the numeric suffix when a file already exists
- segment names, the concat script, crash recovery decisions, and the "moov atom present" check
- a real FFmpeg round trip: two synthetic displays, two segments, one joined file, colors still on the correct side

The bundled FFmpeg build is checked for protocol list and a one-frame encode. CI builds the Windows and macOS installers. See the pull request for what still needs a real multi-monitor Windows and Mac.

## License

MIT for this repository's source. The FFmpeg and x264 binaries inside an installer are GPL-2.0-or-later. See `THIRD_PARTY.md`.
