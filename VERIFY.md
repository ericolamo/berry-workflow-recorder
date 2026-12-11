# Verifying what the app connects to

The trust claim is: Berry Workflow Recorder works fully offline. The only internet connection is a check for updates; recordings never leave your computer. A person can check that from the source, from the lockfile, and with a firewall. Build machines do download Rust crates and the FFmpeg source. That download is not in the app.

The update check is one HTTPS GET, with a generic user agent (`BerryWorkflowRecorder`), no cookies, no body, and no machine id. Redirects are not followed. The only allowlisted URL is `https://raw.githubusercontent.com/ericolamo/berry-workflow-recorder-updates/main/latest.json`. It runs once at launch and then every 6 hours. A failure is ignored. Clicking Update available opens a What's new panel in the app. Download update is what asks the operating system to open `windows_url`, `mac_url`, or `mac_intel_url`. Later closes the panel and leaves the pill visible. The manifest may include `features_en` and `features_zh_TW` string arrays. Missing arrays fall back to `notes_en` and `notes_zh_TW`.

## 1. Read the source

Application code is `crates/recorder-core/src`, `src-tauri/src`, and `ui/` (the window HTML, CSS, and `app.js`).

```bash
bash scripts/audit-no-network.sh
```

That fails if those trees contain an HTTP client, a socket type, `fetch(`, or an `http://` / `https://` URL outside `src-tauri/src/update.rs`. Inside that file the only URL must be the manifest above, and the only client must be `ureq`.

What you should find instead:

- `src-tauri/src/engine.rs` starts FFmpeg with argument lists from `crates/recorder-core/src/ffmpeg.rs`. Those lists are `rawvideo` on `pipe:0`, `libx264`, `-an`, and local paths. The unit test `encode_args_are_local_h264_without_audio` rejects `://`.
- `src-tauri/src/lib.rs` takes a file lock (`fs4`) so a second instance exits. That is a local file, not a socket.
- The main window opens on launch and when the tray icon is clicked. `ui/index.html` loads one local script, `ui/app.js`. That file calls `window.__TAURI__.core.invoke`, which posts to the in-process Tauri channel. It does not call `fetch`, `XMLHttpRequest`, or `WebSocket`. The CSP is `connect-src 'none'` both in the HTML and in `src-tauri/tauri.conf.json`.
- Settings live in `settings.json` next to `state.json` under the app data folder. The save folder, resolution, frame rate, and file-name pattern are local values. There is no account and no upload.
- `src-tauri/capabilities/default.json` grants `core:default` and the local recorder commands to the main window and the optional border windows. It does not grant a shell, an HTTP plugin, or an updater.
- `src-tauri/Cargo.toml` does not depend on `tauri-plugin-http`, `tauri-plugin-updater`, `tauri-plugin-shell`, or `reqwest`.

`build.rs` does not download anything. It embeds the frontend and records the target triple.

`scripts/build-bundled-ffmpeg.sh` does download FFmpeg and x264. It is a developer and CI script. It is not compiled into the app. The script then refuses to emit a binary whose `-protocols` list contains `http`, `https`, `rtmp`, `rtp`, `tcp`, `tls`, `udp`, or `ftp`.

## 2. Check the dependency lock

```bash
cargo install cargo-deny --locked
cargo deny check bans sources
cargo tree -p ai-workflow-recorder --target x86_64-pc-windows-msvc -i reqwest
cargo tree -p ai-workflow-recorder --target aarch64-apple-darwin -i reqwest
```

`deny.toml` denies `reqwest`, `hyper`, `curl`, `native-tls`, and WebSocket crates for the Windows and macOS targets this app ships, plus Linux. `ureq` and `rustls` are allowed only for the update manifest GET. Each `cargo tree -i reqwest` line above should print nothing.

`cargo tree --target all` can show `reqwest` because Tauri depends on it for Android and for Apple targets that are not macOS. This app does not build those targets. The deny file lists the targets that are actually shipped, and CI runs `cargo deny check bans sources`.

The `http` or `url` crates may appear as types used by the webview for local pages. They are not a client. The ban list is the client stack.

## 3. Check the FFmpeg sidecar

After `./scripts/build-bundled-ffmpeg.sh`:

```bash
./src-tauri/binaries/ffmpeg-$(rustc -vV | sed -n 's/^host: //p') -hide_banner -protocols
```

On Windows the file name ends in `.exe` and includes `x86_64-pc-windows-msvc`.

Input protocols must be `concat`, `file`, and `pipe` only. There must be no `http` or `tcp` line. `-encoders` must list `libx264`. The script also encodes one 2×2 frame and reads it back.

On macOS, `otool -L` on that binary should show only `/usr/lib` and `/System` libraries. On Windows, `objdump -p` should not list `libx264`, `avcodec`, or `libwinpthread` DLLs. The script fails the build if those show up.

## 4. Locks in the package

`src-tauri/tauri.conf.json`:

- `bundle.createUpdaterArtifacts` is false.
- `bundle.windows.webviewInstallMode.type` is `skip`, so the NSIS installer does not download the WebView2 bootstrapper.
- `app.security.csp` sets `connect-src 'none'` and does not allow a remote font, script, or image host.
- `bundle.macOS.hardenedRuntime` is false because CI builds are unsigned. A signed company build can turn it on. Do not add an outbound network entitlement.

Windows, before any window opens, the process sets `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` to disable background networking, component update, domain reliability, and sync. The main window and the optional recording-border windows pass the same flags into WebView2. macOS WKWebView has no equivalent flag. The page it loads is the bundled HTML file. Recording continues if that window is closed.

There is no auto-update URL, no crash reporter, and no telemetry endpoint in the config.

## 5. What's new panel

The header shows the running version as `v0.4` while the packaged version remains `0.4.0`. The tray tooltip and the About item use that same short form. A later build whose patch is not zero, such as `0.4.1`, shows `v0.4.1`.

Publish a manifest whose `version` is newer than the installed app. `0.3` and `0.3.0` are the same version, so neither shows a pill on a `0.3.0` install. Fill in `features_en` and `features_zh_TW`. Restart the app.

1. The blue Update available pill appears. Nothing downloads on its own. The header still reads `v0.3`.
2. Click the pill. For a manifest version of `0.4` or `0.4.0`, the title is "What's new in v0.4". For `0.3.1` it is "What's new in v0.3.1". The bullets are the English features, as plain text.
3. Switch the header to 中文 while the panel is open. The title becomes "v0.4 新功能" (or "v0.3.1 新功能" when the patch is not zero) and the bullets switch to `features_zh_TW` without closing the panel.
4. Click 稍後 / Later. The panel closes and the pill is still there.
5. Open it again and click 下載更新 / Download update. The browser opens the URL for this operating system. The app does not install the file.
6. Remove the feature arrays from the manifest and leave `notes_en` / `notes_zh_TW`. The panel shows that note as one bullet.

## 6. Watch a live session

Run a session with the main window open, and again after closing it (the app stays in the tray and the recording continues). The first close shows a notice that the Berry icon is still running and that Quit is in its menu. A second close does not show that notice again. The tray icon is the Berry viewfinder, and its tooltip names Berry Workflow Recorder and the recording state. Then watch the process. The open window should add no sockets: its script only posts to Tauri inside the process.

### Windows Resource Monitor or `pktmon`

1. Open Resource Monitor → Network → TCP Connections, or run an elevated `pktmon` filter.
2. Start a recording and let it run for a few minutes, including a pause and a resume.
3. Filter on `ai-workflow-recorder.exe` and `ffmpeg-x86_64-pc-windows-msvc.exe`. The Start menu entry is Berry Workflow Recorder. The process file keeps the shorter name.
4. A pass for `ffmpeg-x86_64-pc-windows-msvc.exe` is zero established connections and zero bytes sent. For `ai-workflow-recorder.exe`, the only allowed connection is a short HTTPS GET of the update manifest. Anything else, including local loopback, is a failure. The app does not listen and does not connect to `127.0.0.1`.

### macOS Little Snitch, `lsof`, or `nettop`

1. Little Snitch: a new rule prompt during a recording is a failure. Deny would also be a failure, because the app should not have asked.
2. While the tooltip says recording. Berry Workflow Recorder is the name in Applications. `lsof -c` matches the process file `ai-workflow-recorder`, and `pgrep -f` matches the application path.

   ```bash
   lsof -nP -iTCP -iUDP -a -c ai-workflow-recorder -c ffmpeg
   nettop -p $(pgrep -f "Berry Workflow Recorder")
   ```

3. A pass is no sockets. `lsof` may show the FFmpeg process with no `TCP` or `UDP` rows.

### What a pass looks like

- Red icon, frames landing in the session folder, and no socket on either OS.
- Stop produces one mp4 in the folder chosen in Settings (the Desktop by default) and deletes the session folder. The window shows that full path.
- The Record and Settings tabs load instantly with no connection. The page has no link to click. The privacy note on the Record tab is local text.

## 7. What this does not prove

- A future dependency bump could add a client. CI runs `cargo deny` on every pull request; re-run it after any `Cargo.lock` change.
- The WebView2 runtime on Windows is a system component. With the lockdown flags set, a recording should still show zero connections whether the main window is open or closed. If Resource Monitor shows `msedgewebview2.exe` opening a remote connection, that is a bug.
- The unsigned macOS build is not notarized. Gatekeeper prompts are local. They are not a network call from the app, though macOS itself may check notarization when you first open an unsigned app. That check is the operating system, and it happens before the process is ours. Little Snitch during the recording, after the app is running, is the test that matters.

## 8. Hot-plug, lock, and sleep

Do this on a machine with more than one monitor. A laptop plus two external panels is the case that failed: three screens, then the laptop alone, then all three again.

1. Start a recording with every display included. The tray tooltip says recording and the preview matches the desk.
2. Unplug the external displays while the recording continues. Within a few seconds the preview and, if enabled, the red border should match the screens that are still attached. The recording does not turn black and stay black.
3. Plug the original displays back in. They appear in the preview again and are recorded. A monitor that was excluded in Settings stays excluded.
4. Stop. The saved file plays. Sections from the smaller desk are padded with black to the largest canvas in the session. They are not stretched to fill it.
5. Start again, lock the session (Windows Win+L, or the macOS lock screen), wait a few seconds, and unlock. Recording continues on the current displays.
6. Start again, put the computer to sleep, wake it, and confirm the picture returns instead of staying black. Close the lid so no display is attached, if the hardware allows it. The session stays open. Open the lid or plug a display back in and confirm frames resume.

## 9. Monitor layout matrix

The automated tests cover each row with synthetic monitor lists, and the mid-session rows with a scripted desk. A person still confirms the picture on hardware. Borders, when enabled, should sit on the real screens. The preview should match the recording arrangement.

1. Single monitor. Laptop screen alone, then an external screen alone with the lid closed. The canvas is that screen. No black bar from a missing panel.
2. Dual monitors. Side by side, stacked, and with the edges offset. A real gap stays a black gap. Edges that the OS reports as touching meet, including a one-pixel rounding gap.
3. Three or more, including two portrait 1440×2560 panels and one landscape 2560×1440. The portrait panels stay tall and the landscape panel stays wide.
4. Mix of portrait and landscape. Rotate one monitor in the OS settings during a recording. That geometry change starts a new segment at the new size.
5. A monitor to the left of the primary, and one above it. Negative coordinates are shifted onto the canvas. Nothing is clipped.
6. Laptop screen on and off while docked: close the lid, open it, and disable the laptop screen in Windows display settings. Each change starts a new segment. The session does not go black and stay black.
7. Mixed scaling: 100%, 125%, 150%, and 200%, and a macOS Retina display beside a non-Retina one. The capture is the physical pixel size. Touching edges meet in the composite with no overlap and no seam.
8. Mirrored or duplicated displays. The picture appears once. A second copy of the same rectangle is not stacked on top.
9. Change the resolution, and change which monitor is primary, during a recording. Each change starts a new segment. The later segment matches the new desk.
10. Exclude one monitor by name, unplug the desk, and plug it back in (the OS may assign new handles). The excluded monitor stays out. The others come back.

A desk wider or taller than 8192 pixels on either edge is scaled down to fit inside 8192×8192. The aspect ratio stays. Dimensions stay even. The preview still shows the arrangement, and the red border still uses the operating system's own coordinates.

The bundled encoder is built with the `scale`, `format`, `pad`, `setsar`, and `concat` filters. CI joins two different frame sizes with that sidecar, including a folder named `王小明 O'Brien`. HDR video, a protected movie, a remote desktop, and a Windows security prompt can stay black or look washed out; that is a limit of the system capture. The recording border's mixed-DPI conversion is not verified on a real mixed-DPI desk. There is no Windows ARM installer in this release: the sidecar is built with the x64 MinGW toolchain this workflow already has.

## 10. A long session with monitor changes

Record long enough to produce many segments, and change the monitors once so the pieces are not all the same size. Stop.

1. The save finishes. The filter graph is not pasted into an error dialog.
2. Put an empty file, a truncated segment, and a file with no video track into a copy of that session folder, then open the app. Those pieces are skipped and the readable ones still join.
3. If the join fails, the session folder is still there and the next launch tries again. The folder is removed only after the saved file has a duration greater than zero.

## 11. One instance

1. Launch the app, close the window, and launch it again. The existing window comes back. There is no dialog that says the app is already running.
2. Quit from the tray menu. The process exits, and no `ffmpeg-` sidecar is left running.
3. Kill the process from Task Manager or Activity Monitor and launch again. It starts normally instead of staying locked out.
