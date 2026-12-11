(function () {
  const $ = (id) => document.getElementById(id);
  let state = null;
  let patternTimer = 0;

  const preview = new URLSearchParams(location.search);
  if (preview.get("theme") === "dark") {
    document.documentElement.dataset.theme = "dark";
  }
  const previewTab = preview.get("preview");
  let copy = null;
  let copyLang = "";
  let whatsNewOpen = preview.get("panel") === "1";

  function tauri() {
    return window.__TAURI__ && window.__TAURI__.core;
  }

  function call(name, args) {
    if (!tauri()) return Promise.resolve(null);
    return window.__TAURI__.core.invoke(name, args || {});
  }

  function showTab(name) {
    if (name !== "settings") name = "record";
    document.querySelectorAll(".tab").forEach((button) => {
      button.classList.toggle("active", button.dataset.tab === name);
    });
    ["record", "settings"].forEach((id) => {
      $(id).hidden = id !== name;
    });
  }

  document.querySelectorAll(".tab").forEach((button) => {
    button.addEventListener("click", () => showTab(button.dataset.tab));
  });

  function formatBytes(bytes) {
    const text = (key, fallback) => (copy && copy[key]) || fallback;
    if (!bytes) return text("size.zero", "0 MB");
    const gb = bytes / (1024 * 1024 * 1024);
    if (gb >= 1) return gb.toFixed(2) + " " + text("size.gb", "GB");
    return Math.max(1, Math.round(bytes / (1024 * 1024))) + " " + text("size.mb", "MB");
  }

  function formatClock(ms) {
    const total = Math.floor(ms / 1000);
    const h = String(Math.floor(total / 3600)).padStart(2, "0");
    const m = String(Math.floor((total % 3600) / 60)).padStart(2, "0");
    const s = String(total % 60).padStart(2, "0");
    return h + ":" + m + ":" + s;
  }

  function text(key) {
    return copy && copy[key] ? copy[key] : "";
  }

  function applyStatic() {
    document.querySelectorAll("[data-i18n]").forEach((el) => {
      const value = text(el.dataset.i18n);
      if (value) el.textContent = value;
    });
  }

  function rememberCopy(language, strings) {
    copy = strings || null;
    copyLang = language || "";
    document.documentElement.lang = language === "zh-TW" ? "zh-Hant" : "en";
    $("lang-en").classList.toggle("active", language !== "zh-TW");
    $("lang-zh").classList.toggle("active", language === "zh-TW");
    applyStatic();
  }

  function ensureCopy(language) {
    if (copy && copyLang === language) return Promise.resolve();
    if (tauri()) {
      return call("interface_copy").then((bundle) => {
        if (bundle) rememberCopy(bundle.language, bundle.strings);
      });
    }
    const catalog = window.BERRY_CATALOG || {};
    const strings = catalog[language] || catalog.en;
    if (strings) rememberCopy(language, strings);
    return Promise.resolve();
  }

  function statusCopy(phase) {
    if (phase === "recording") return [text("status.recording") || "Recording", text("status.recording.detail") || "Capturing the selected displays."];
    if (phase === "paused") return [text("status.paused") || "Paused", text("status.paused.detail") || "Nothing is being captured."];
    if (phase === "saving") return [text("status.saving") || "Saving", text("status.saving.detail") || "Joining the session into one file."];
    return [text("status.idle") || "Idle", text("status.idle.detail") || "Not recording. Nothing is captured."];
  }

  function render(next) {
    state = next;
    const phase = next.phase || "idle";
    const copy = next.lockHold
      ? [text("status.locked") || "Paused", text("status.locked.detail") || "Paused because the screen is locked."]
      : statusCopy(phase);
    $("status-label").textContent = copy[0];
    $("status-detail").textContent = copy[1];
    const pace = $("pace-warning");
    if (pace) {
      pace.hidden = !next.paceWarning;
      pace.textContent = text("pace.warning") || "Frames are falling behind. The file may be shorter than the time on screen.";
    }
    $("status-dot").className = "status-dot " + phase;
    $("elapsed").textContent = formatClock(next.elapsedMs || 0);
    $("estimated").textContent = formatBytes(next.estimatedBytes || 0);
    const busy = phase === "saving";
    $("start").disabled = phase !== "idle" || busy;
    $("pause").disabled = phase !== "recording" && phase !== "paused";
    $("pause").textContent = phase === "paused" ? (text("btn.resume") || "Resume") : (text("btn.pause") || "Pause");
    $("version").textContent = next.version ? "v" + displayVersion(next.version) : "";
    $("update-pill").hidden = !next.updateAvailable;
    drawWhatsNew(next);
    $("stop").disabled = phase !== "recording" && phase !== "paused";
    const pictureLive = $("picture-live");
    if (pictureLive) pictureLive.hidden = phase !== "recording" && phase !== "paused";

    drawDesk(next);
    drawLast(next);
    drawSettings(next);
    drawNotice(next);
  }

  function displayVersion(raw) {
    const text = String(raw || "").trim().replace(/^[vV]/, "");
    const parts = text.split(".");
    if (!parts.length || !/^\d+$/.test(parts[0])) return text;
    const major = parts[0];
    const minorPart = parts.length > 1 ? parts[1].split(/[-+]/)[0] : "0";
    const patchPart = parts.length > 2 ? parts[2].split(/[-+]/)[0] : "0";
    if (!/^\d+$/.test(minorPart) || !/^\d+$/.test(patchPart)) return text;
    if (Number(patchPart) === 0) return major + "." + String(Number(minorPart));
    return major + "." + String(Number(minorPart)) + "." + String(Number(patchPart));
  }

  function featureLines(next) {
    if (next.language === "zh-TW") return next.updateFeaturesZhTw || [];
    return next.updateFeaturesEn || [];
  }

  function drawWhatsNew(next) {
    const panel = $("whats-new");
    if (!whatsNewOpen || !next.updateAvailable) {
      panel.hidden = true;
      return;
    }
    const version = displayVersion(next.updateVersion || "");
    const title = (text("update.title") || "What's new in v{version}").replace("{version}", version);
    $("whats-new-title").textContent = title;
    const list = $("whats-new-list");
    list.replaceChildren();
    featureLines(next).forEach((item) => {
      const line = document.createElement("li");
      line.textContent = String(item);
      list.appendChild(line);
    });
    $("whats-new-download").textContent = text("update.download") || "Download update";
    $("whats-new-later").textContent = text("update.later") || "Later";
    panel.hidden = false;
  }

  function drawNotice(next) {
    const notice = next.notice;
    $("notice").hidden = !notice;
    if (!notice) return;
    $("notice-title").textContent = notice.title || "";
    $("notice-body").textContent = notice.body || "";
    const hasFile = !!notice.path;
    $("notice-open").hidden = !hasFile;
    $("notice-file").hidden = !hasFile;
    $("notice-retry").hidden = !notice.canRetry;
  }

  function drawDesk(next) {
    const desk = $("desk");
    desk.replaceChildren();
    const monitors = next.monitors || [];
    $("desk-empty").hidden = monitors.length > 0;
    if (!monitors.length || !next.canvasWidth) return;
    const pad = 12;
    const bounds = desk.getBoundingClientRect();
    const width = Math.max(bounds.width, 280) - pad * 2;
    const height = 220 - pad * 2;
    const scale = Math.min(width / next.canvasWidth, height / next.canvasHeight);
    monitors.forEach((monitor) => {
      const tile = document.createElement("div");
      tile.className = "screen" + (monitor.included ? "" : " excluded");
      tile.style.left = pad + monitor.x * scale + "px";
      tile.style.top = pad + monitor.y * scale + "px";
      tile.style.width = Math.max(monitor.width * scale, 8) + "px";
      tile.style.height = Math.max(monitor.height * scale, 8) + "px";
      tile.textContent = monitor.included ? (text("desk.included") || "Included") : (text("desk.excluded") || "Excluded");
      desk.appendChild(tile);
    });
  }

  function drawLast(next) {
    const last = next.lastRecording;
    $("last-empty").hidden = !!last;
    $("last").hidden = !last;
    if (!last) return;
    $("last-name").textContent = last.name;
    $("last-path").textContent = last.path;
    $("last-size").textContent = formatBytes(last.bytes);
    $("delete-last").disabled = !next.deleteEnabled;
  }

  function drawSettings(next) {
    const settings = next.settings || {};
    setIdle("resolution", settings.resolution || "1080p");
    setIdle("fps", settings.fps || "1");
    setIdle("pattern", settings.filenamePattern || "WorkflowRecording-{date}-{time}");
    $("save-path").textContent = next.saveFolderDisplay || "";
    const cloud = $("cloud-hint");
    if (cloud) {
      cloud.hidden = !next.cloudHint;
      cloud.textContent = next.cloudHint
        ? (text("cloud.warn") || "This folder is synced. Recordings can upload.").replace("{name}", next.cloudHint)
        : "";
    }
    const sessions = $("sessions-path");
    if (sessions) sessions.textContent = next.sessionsFolder || "";
    if (document.activeElement !== $("login")) $("login").checked = !!settings.launchAtLogin;
    if (document.activeElement !== $("border")) $("border").checked = !!settings.recordingBorder;
    setIdle("delete-policy", settings.deletePolicy || "ask");
    const estimate = text("estimate") || "About {size} per 8-hour day.";
    $("estimate").textContent = estimate.replace("{size}", formatBytes(next.estimate8hBytes || 0));
    document.querySelectorAll(".chip").forEach((chip) => {
      chip.classList.toggle("active", chip.dataset.preset === next.preset);
    });
    const list = $("monitor-list");
    const key = (next.monitors || [])
      .map((monitor) => monitor.id + (monitor.included ? ":1" : ":0"))
      .join("|");
    if (key !== list.dataset.key) {
      list.dataset.key = key;
      fillMonitors(list, next.monitors || []);
    }
    if (document.activeElement !== $("pattern")) drawName(next);
  }

  function setIdle(id, value) {
    const field = $(id);
    if (document.activeElement !== field) field.value = value;
  }

  function fillMonitors(list, monitors) {
    list.replaceChildren();
    monitors.forEach((monitor) => {
      const item = document.createElement("li");
      const label = document.createElement("label");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = monitor.included;
      box.addEventListener("change", () => {
        call("set_monitor_included", { id: monitor.id, included: box.checked }).then(refresh);
      });
      const labelText = (text("monitor.label") || "Display {name}").replace("{name}", monitor.id);
      label.append(box, document.createTextNode(" " + labelText));
      item.appendChild(label);
      list.appendChild(item);
    });
  }

  function drawName(next) {
    if (next.filenameError) {
      $("name-error").hidden = false;
      $("name-error").textContent = next.filenameError;
      $("name-preview").textContent = "";
    } else {
      $("name-error").hidden = true;
      $("name-preview").textContent = next.filenamePreview || "";
    }
  }

  function refresh() {
    return call("snapshot").then((next) => {
      if (!next) return null;
      return ensureCopy(next.language).then(() => render(next));
    });
  }

  function persist(patch) {
    return call("save_settings", { patch }).then((settings) => {
      if (state && settings) state.settings = settings;
      return refresh();
    });
  }

  $("start").addEventListener("click", () => {
    call("start_recording").then(refresh).catch((error) => {
      $("status-detail").textContent = String(error);
    });
  });
  $("pause").addEventListener("click", () => call("pause_or_resume").then(refresh));
  $("stop").addEventListener("click", () => call("stop_recording").then(refresh));
  $("refresh").addEventListener("click", () => call("refresh_monitors").then(refresh));
  $("open-folder").addEventListener("click", () => call("open_recording_folder"));
  $("open-file").addEventListener("click", () => call("open_saved_file"));
  $("notice-open").addEventListener("click", () => call("open_recording_folder"));
  $("notice-file").addEventListener("click", () => call("open_saved_file"));
  $("notice-dismiss").addEventListener("click", () => call("dismiss_notice").then(refresh));
  $("notice-retry").addEventListener("click", () => call("retry_pending_save").then(refresh));
  $("delete-last").addEventListener("click", () => call("delete_latest_recording").then(() => setTimeout(refresh, 400)));
  $("pick-folder").addEventListener("click", () => call("pick_save_folder").then(refresh));
  $("use-desktop").addEventListener("click", () => call("use_desktop_folder").then(refresh));
  const useLocal = $("use-local");
  if (useLocal) useLocal.addEventListener("click", () => call("use_local_recordings").then(refresh));
  const openSessions = $("open-sessions");
  if (openSessions) openSessions.addEventListener("click", () => call("open_sessions_folder"));
  $("resolution").addEventListener("change", () => persist({ resolution: $("resolution").value }));
  $("fps").addEventListener("change", () => persist({ fps: $("fps").value }));
  $("login").addEventListener("change", () => persist({ launchAtLogin: $("login").checked }));
  $("border").addEventListener("change", () => persist({ recordingBorder: $("border").checked }));
  $("delete-policy").addEventListener("change", () => persist({ deletePolicy: $("delete-policy").value }));
  document.querySelectorAll(".chip").forEach((chip) => {
    chip.addEventListener("click", () => call("apply_preset", { name: chip.dataset.preset }).then(refresh));
  });
  function chooseLanguage(language) {
    if (!tauri()) {
      if (!state) return;
      state.language = language;
      ensureCopy(language).then(() => render(state));
      return;
    }
    call("set_language", { language: language }).then(() => refresh());
  }
  $("lang-en").addEventListener("click", () => chooseLanguage("en"));
  $("lang-zh").addEventListener("click", () => chooseLanguage("zh-TW"));
  $("update-pill").addEventListener("click", () => {
    whatsNewOpen = true;
    if (state) drawWhatsNew(state);
  });
  $("whats-new-later").addEventListener("click", () => {
    whatsNewOpen = false;
    $("whats-new").hidden = true;
  });
  $("whats-new-download").addEventListener("click", () => call("open_update"));
  $("pattern").addEventListener("input", () => {
    window.clearTimeout(patternTimer);
    patternTimer = window.setTimeout(() => {
      call("preview_filename", { pattern: $("pattern").value }).then((check) => {
        if (!check) return;
        $("name-error").hidden = check.ok;
        $("name-error").textContent = check.error || "";
        $("name-preview").textContent = check.preview || "";
        if (check.ok) persist({ filenamePattern: $("pattern").value });
      });
    }, 250);
  });

  if (previewTab) {
    showTab(previewTab === "1" ? "record" : previewTab);
    const demo = sample();
    ensureCopy(demo.language).then(() => {
      render(demo);
      window.requestAnimationFrame(() => render(demo));
    });
    return;
  }

  refresh();
  window.setInterval(refresh, 1000);
  call("ack_first_run");

  function sample() {
    return {
      phase: previewTab === "recording" ? "recording" : "idle",
      elapsedMs: previewTab === "recording" ? 2 * 3600 * 1000 + 14 * 60 * 1000 + 8000 : 0,
      estimatedBytes: previewTab === "recording" ? 280 * 1024 * 1024 : 0,
      estimate8hBytes: 1100 * 1024 * 1024,
      canvasWidth: 3360,
      canvasHeight: 1440,
      monitors: [
        { id: "1", x: 0, y: 180, width: 1440, height: 900, included: true },
        { id: "2", x: 1440, y: 0, width: 1920, height: 1080, included: true },
      ],
      lastRecording: {
        name: "WorkflowRecording-2026-12-03-1430.mp4",
        path: "/Users/ada/Desktop/WorkflowRecording-2026-12-03-1430.mp4",
        bytes: 640 * 1024 * 1024,
      },
      settings: {
        resolution: "1080p",
        fps: "1",
        filenamePattern: "WorkflowRecording-{date}-{time}",
        launchAtLogin: false,
        recordingBorder: false,
        deletePolicy: "ask",
      },
      filenamePreview: "WorkflowRecording-2026-12-03-1430.mp4",
      preset: "standard",
      saveFolderDisplay: "/Users/ada/Desktop",
      sessionsFolder: "/Users/ada/Library/Application Support/Berry Workflow Recorder/sessions",
      localRecordings: "/Users/ada/Library/Application Support/Berry Workflow Recorder/Recordings",
      cloudHint: "",
      paceWarning: false,
      lockHold: false,
      deleteEnabled: true,
      version: "0.3.0",
      language: preview.get("lang") === "zh-TW" ? "zh-TW" : "en",
      updateAvailable: preview.get("update") === "1",
      updateVersion: "0.3.1",
      updateFeaturesEn: [
        "See what changed before you download.",
        "The list follows the EN / 中文 toggle.",
        "Recordings still stay on this computer.",
      ],
      updateFeaturesZhTw: [
        "下載前先看這版改了什麼。",
        "清單會跟著 EN / 中文 切換。",
        "錄製內容仍只留在這台電腦。",
      ],
    };
  }
})();
