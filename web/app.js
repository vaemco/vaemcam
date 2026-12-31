(() => {
  "use strict";
  const $ = (id) => document.getElementById(id);
  const video = $("preview");
  const state = {
    stream: null,
    track: null,
    wakeLock: null,
    devices: [],
    fpsTimer: 0,
    requestId: 0,
  };
  const controlNames = {
    zoom: "Zoom",
    torch: "Torch",
    focusMode: "Focus mode",
    focusDistance: "Focus distance",
    exposureMode: "Exposure mode",
    exposureCompensation: "Exposure compensation",
    exposureTime: "Exposure time",
    whiteBalanceMode: "White balance",
    colorTemperature: "Color temperature",
    iso: "ISO",
    brightness: "Brightness",
    contrast: "Contrast",
    saturation: "Saturation",
    sharpness: "Sharpness",
    pan: "Pan",
    tilt: "Tilt",
  };
  const announce = (message, kind = "") => {
    $("notice").textContent = message;
    $("notice").dataset.kind = kind;
  };
  const pretty = (value) =>
    JSON.stringify(
      value,
      (key, item) => (item === undefined ? undefined : item),
      2,
    );

  function populateDevices(devices) {
    const select = $("camera-select"),
      selected = select.value;
    select.replaceChildren(new Option("Default camera", ""));
    devices
      .filter((device) => device.kind === "videoinput")
      .forEach((device, index) =>
        select.add(
          new Option(device.label || `Camera ${index + 1}`, device.deviceId),
        ),
      );
    if ([...select.options].some((option) => option.value === selected))
      select.value = selected;
    state.devices = devices;
  }
  async function refreshDevices() {
    if (!navigator.mediaDevices?.enumerateDevices) return;
    try {
      populateDevices(await navigator.mediaDevices.enumerateDevices());
    } catch (error) {
      announce(`Could not enumerate cameras: ${error.message}`, "error");
    }
  }
  function formatTrack() {
    if (!state.track) return;
    const settings = state.track.getSettings?.() || {};
    const width = settings.width ?? "--",
      height = settings.height ?? "--",
      fps = settings.frameRate;
    $("metric-size").textContent = `${width} × ${height}`;
    $("metric-fps").textContent =
      fps == null ? "Not reported" : `${Number(fps).toFixed(1)} fps`;
    $("metric-facing").textContent = settings.facingMode || "Not reported";
    $("metric-orientation").textContent =
      `${screen.orientation?.type || (matchMedia("(orientation: portrait)").matches ? "portrait" : "landscape")} · display`;
    $("actual-format").textContent =
      `${width} × ${height} · ${fps == null ? "--" : `${Number(fps).toFixed(0)} fps`}`;
    const device = state.devices.find(
      (item) => item.deviceId === settings.deviceId,
    );
    $("active-camera").textContent =
      device?.label ||
      (settings.facingMode ? `${settings.facingMode} camera` : "Active camera");
    $("settings-json").textContent = pretty(settings);
    $("camera-status").textContent =
      state.track.readyState === "live" ? "CAMERA LIVE" : "TRACK ENDED";
    $("track-state").textContent = state.track.readyState.toUpperCase();
  }
  async function applyControl(advanced, output) {
    if (!state.track || state.track.readyState !== "live") return;
    const track = state.track;
    try {
      await track.applyConstraints({
        ...track.getConstraints(),
        advanced: [advanced],
      });
      if (state.track !== track) return;
      const actual = track.getSettings?.() || {};
      const [name, requested] = Object.entries(advanced)[0] || [];
      const observed = actual[name];
      const matches = Array.isArray(observed)
        ? observed.includes(requested)
        : observed === requested;
      formatTrack();
      $("control-result").textContent = matches
        ? `Applied ${name}. The active track reports ${displaySetting(observed)}.`
        : `The request for ${name} resolved, but the active track does not report the requested value. The camera may have ignored it.`;
      if (output) output.textContent = matches ? "Applied" : "Not confirmed";
      renderControls();
    } catch (error) {
      $("control-result").textContent = `${error.name}: ${error.message}`;
      if (output) output.textContent = "Rejected";
    }
  }
  function displaySetting(value) {
    return value === undefined ? "no value" : String(value);
  }
  function rangeInput(name, cap, current) {
    const label = document.createElement("label");
    label.className = "control-item";
    const head = document.createElement("span");
    head.className = "control-label";
    const title = document.createElement("span");
    title.textContent = controlNames[name] || name;
    const output = document.createElement("output"),
      min = Number(cap.min),
      max = Number(cap.max);
    const step = Number(cap.step || (max - min) / 100 || 0.01),
      value = Number(current ?? min);
    output.textContent = String(value);
    head.append(title, output);
    const input = document.createElement("input");
    input.type = "range";
    input.min = String(min);
    input.max = String(max);
    input.step = String(step);
    input.value = String(Math.min(max, Math.max(min, value)));
    input.addEventListener("input", () => {
      output.textContent = input.value;
    });
    input.addEventListener("change", () =>
      applyControl({ [name]: Number(input.value) }, output),
    );
    const bounds = document.createElement("small");
    bounds.textContent = `${min} to ${max}${cap.step ? ` · step ${cap.step}` : ""}`;
    label.append(head, input, bounds);
    return label;
  }
  function choiceInput(name, values, current) {
    const label = document.createElement("label");
    label.className = "control-item";
    const caption = document.createElement("span");
    caption.className = "control-label";
    caption.textContent = controlNames[name] || name;
    const select = document.createElement("select");
    values.forEach((value, index) => {
      const option = new Option(String(value), String(index));
      if (value === current) option.selected = true;
      select.add(option);
    });
    select.addEventListener("change", () =>
      applyControl({ [name]: values[Number(select.value)] }),
    );
    label.append(caption, select);
    return label;
  }
  function renderControls() {
    const container = $("controls-list");
    container.replaceChildren();
    if (!state.track) {
      const empty = document.createElement("p");
      empty.className = "empty-state";
      empty.textContent = "Start the camera to inspect available controls.";
      container.append(empty);
      return;
    }
    let caps = {};
    try {
      caps = state.track.getCapabilities?.() || {};
    } catch (_) {
      caps = {};
    }
    const settings = state.track.getSettings?.() || {},
      items = [];
    Object.entries(caps).forEach(([name, value]) => {
      if (
        [
          "width",
          "height",
          "frameRate",
          "aspectRatio",
          "facingMode",
          "deviceId",
          "groupId",
        ].includes(name)
      )
        return;
      if (
        value &&
        typeof value === "object" &&
        "min" in value &&
        "max" in value
      )
        items.push(rangeInput(name, value, settings[name]));
      else if (Array.isArray(value) && value.length)
        items.push(choiceInput(name, value, settings[name]));
    });
    if (
      caps.torch === true &&
      !items.some((item) => item.textContent.includes("Torch"))
    ) {
      const row = document.createElement("label");
      row.className = "control-item";
      const caption = document.createElement("span");
      caption.className = "control-label";
      caption.textContent = "Torch";
      const button = document.createElement("button");
      button.type = "button";
      button.className = "button secondary compact";
      button.textContent = settings.torch ? "Turn off" : "Turn on";
      button.addEventListener("click", () =>
        applyControl({ torch: !state.track.getSettings().torch }),
      );
      row.append(caption, button);
      items.push(row);
    }
    if (!items.length) {
      const empty = document.createElement("p");
      empty.className = "empty-state";
      empty.textContent =
        "Safari did not expose adjustable controls for this track. Reported capabilities are listed below.";
      container.append(empty);
    } else items.forEach((item) => container.append(item));
    const raw = document.createElement("details");
    raw.className = "raw-details";
    const summary = document.createElement("summary");
    summary.textContent = "Reported track capabilities";
    const pre = document.createElement("pre");
    pre.textContent = pretty(caps);
    raw.append(summary, pre);
    container.append(raw);
  }
  let previewCallback;
  function measurePreview() {
    const report = $("preview-rate");
    if (!video.requestVideoFrameCallback) {
      report.textContent = "Preview timing is unavailable in this browser.";
      return;
    }
    let first;
    report.textContent = "Measuring preview FPS over three seconds...";
    function sample(_, frame) {
      if (document.hidden) first = undefined;
      first ??= frame;
      const elapsed = frame.presentationTime - first.presentationTime;
      if (elapsed >= 3000) {
        const fps =
          (1000 * (frame.presentedFrames - first.presentedFrames)) / elapsed;
        report.textContent = `Preview measured ${fps.toFixed(1)} fps over ${(elapsed / 1000).toFixed(1)} s. Display refresh can limit this rate.`;
        return;
      }
      previewCallback = video.requestVideoFrameCallback(sample);
    }
    previewCallback = video.requestVideoFrameCallback(sample);
  }
  function stopCamera(showMessage = true) {
    if (previewCallback !== undefined)
      video.cancelVideoFrameCallback(previewCallback);
    previewCallback = undefined;
    $("preview-rate").textContent = "Start the camera to measure preview FPS.";
    state.requestId += 1;
    if (state.fpsTimer) clearInterval(state.fpsTimer);
    state.fpsTimer = 0;
    state.stream?.getTracks().forEach((track) => track.stop());
    state.stream = null;
    state.track = null;
    video.srcObject = null;
    $("preview-empty").hidden = false;
    $("live-pill").classList.remove("is-live");
    $("camera-status").textContent = "CAMERA OFF";
    $("track-state").textContent = "INACTIVE";
    $("metric-size").textContent = "--";
    $("metric-fps").textContent = "--";
    $("metric-facing").textContent = "--";
    $("metric-orientation").textContent = "--";
    $("actual-format").textContent = "-- × -- · -- fps";
    $("active-camera").textContent = "No camera selected";
    $("settings-json").textContent =
      "Start the camera to read negotiated settings.";
    $("start-button").disabled = false;
    $("stop-button").disabled = true;
    $("switch-button").disabled = true;
    renderControls();
    releaseWakeLock();
    if (showMessage) refreshApiChecks();
    if (showMessage)
      announce("Camera stopped. No frames are retained by this page.");
  }
  async function startCamera(deviceId) {
    if (!navigator.mediaDevices?.getUserMedia) {
      announce(
        "Camera capture is unavailable. Open this page in Safari over HTTPS or localhost.",
        "error",
      );
      return;
    }
    stopCamera(false);
    const requestId = state.requestId;
    const [width, height] = $("resolution-select").value.split("x").map(Number),
      fps = Number($("fps-select").value);
    const videoConstraint = {
      width: { ideal: width },
      height: { ideal: height },
      frameRate: { ideal: fps },
    };
    if (deviceId) videoConstraint.deviceId = { exact: deviceId };
    else videoConstraint.facingMode = { ideal: "environment" };
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: false,
        video: videoConstraint,
      });
      if (requestId !== state.requestId) {
        stream.getTracks().forEach((track) => track.stop());
        return;
      }
      state.stream = stream;
      state.track = stream.getVideoTracks()[0];
      video.srcObject = state.stream;
      await video.play();
      if (requestId !== state.requestId) return;
      $("preview-empty").hidden = true;
      $("live-pill").classList.add("is-live");
      $("start-button").disabled = true;
      $("stop-button").disabled = false;
      $("switch-button").disabled = false;
      await refreshDevices();
      if (requestId !== state.requestId) return;
      $("camera-select").value =
        state.track.getSettings().deviceId || deviceId || "";
      state.track.addEventListener(
        "ended",
        () => {
          if (requestId === state.requestId) stopCamera(true);
        },
        { once: true },
      );
      formatTrack();
      renderControls();
      measurePreview();
      refreshApiChecks();
      announce(
        "Camera is active. Values shown as actual come from the live track.",
        "success",
      );
      state.fpsTimer = setInterval(formatTrack, 2000);
    } catch (error) {
      if (requestId !== state.requestId) return;
      stopCamera(false);
      const messages = {
        NotAllowedError:
          "Camera permission was denied. Allow camera access for this site in Safari settings, then try again.",
        NotFoundError: "No camera was found on this device.",
        NotReadableError:
          "The camera is busy or unavailable. Close other camera sessions and retry.",
        OverconstrainedError: `The camera rejected a requested constraint (${error.constraint || "unknown"}). Try a lower resolution or frame rate.`,
      };
      announce(
        messages[error.name] || `${error.name}: ${error.message}`,
        "error",
      );
    }
  }
  async function refreshApiChecks() {
    const list = $("api-checks");
    list.replaceChildren();
    const add = (title, status, detail) => {
      const row = document.createElement("div");
      row.className = "api-row";
      const text = document.createElement("div");
      text.className = "api-text";
      const strong = document.createElement("strong");
      strong.textContent = title;
      const small = document.createElement("small");
      small.textContent = detail;
      const badge = document.createElement("span");
      badge.className = `api-badge ${status}`;
      badge.textContent =
        status === "yes"
          ? "AVAILABLE"
          : status === "no"
            ? "UNAVAILABLE"
            : "UNKNOWN";
      text.append(strong, small);
      row.append(text, badge);
      list.append(row);
    };
    add(
      "getUserMedia",
      navigator.mediaDevices?.getUserMedia ? "yes" : "no",
      "Camera capture API requires a secure context and user permission.",
    );
    add(
      "enumerateDevices",
      navigator.mediaDevices?.enumerateDevices ? "yes" : "no",
      state.devices.length
        ? `${state.devices.filter((d) => d.kind === "videoinput").length} camera device(s) listed. Labels may require permission.`
        : "Device list not yet read or unavailable.",
    );
    add(
      "Track capabilities",
      state.track?.getCapabilities ? "yes" : "unknown",
      state.track
        ? "Live track capability query is available."
        : "Start camera to inspect this device's track.",
    );
    add(
      "Track constraints",
      state.track?.applyConstraints ? "yes" : "unknown",
      "Reported adjustable controls appear above only while a track is active.",
    );
    const rtcCaps = window.RTCRtpSender?.getCapabilities?.("video"),
      h264 =
        rtcCaps?.codecs?.filter((codec) =>
          /H264/i.test(codec.mimeType || ""),
        ) || [];
    add(
      "WebRTC H.264",
      rtcCaps ? (h264.length ? "yes" : "no") : "unknown",
      rtcCaps
        ? h264.length
          ? `${h264.length} H.264 codec profile(s) advertised by RTCRtpSender.`
          : "No H.264 codec advertised by RTCRtpSender."
        : "RTCRtpSender codec capability API unavailable.",
    );
    add(
      "WebCodecs VideoEncoder",
      typeof window.VideoEncoder === "function" ? "yes" : "no",
      "API presence only. Support and implementation vary by OS/browser version.",
    );
    if (
      typeof window.VideoEncoder === "function" &&
      window.VideoEncoder.isConfigSupported
    ) {
      try {
        const result = await VideoEncoder.isConfigSupported({
          codec: "avc1.42001E",
          width: 1280,
          height: 720,
          framerate: 30,
          bitrate: 2000000,
          hardwareAcceleration: "prefer-hardware",
        });
        add(
          "WebCodecs AVC configuration",
          result.supported ? "yes" : "no",
          result.supported
            ? "720p30 AVC config accepted with prefer-hardware hint. This does not confirm hardware use."
            : "The tested 720p30 AVC configuration was not accepted.",
        );
      } catch (error) {
        add(
          "WebCodecs AVC configuration",
          "unknown",
          `${error.name}: ${error.message}`,
        );
      }
    } else
      add(
        "WebCodecs AVC configuration",
        "unknown",
        "VideoEncoder.isConfigSupported is unavailable.",
      );
    add(
      "Screen Wake Lock",
      navigator.wakeLock?.request ? "yes" : "no",
      "May be unavailable or released when the document is not visible.",
    );
    add(
      "Secure context",
      isSecureContext ? "yes" : "no",
      isSecureContext
        ? location.protocol === "https:"
          ? "HTTPS origin."
          : "Secure local context. Remote iPhones require HTTPS."
        : "Camera access requires HTTPS or a secure localhost context.",
    );
    add(
      "Standalone display",
      matchMedia("(display-mode: standalone)").matches || navigator.standalone
        ? "yes"
        : "unknown",
      "Indicates Home Screen standalone mode when exposed; does not change background camera restrictions.",
    );
  }
  async function releaseWakeLock() {
    if (state.wakeLock) {
      await state.wakeLock.release().catch(() => {});
      state.wakeLock = null;
    }
    $("wake-lock-toggle").checked = false;
  }
  async function requestWakeLock(shouldHold) {
    if (!shouldHold) {
      await releaseWakeLock();
      return;
    }
    if (!navigator.wakeLock?.request) {
      $("wake-lock-toggle").checked = false;
      announce(
        "Screen Wake Lock is not available in this browser context.",
        "warning",
      );
      return;
    }
    try {
      state.wakeLock = await navigator.wakeLock.request("screen");
      state.wakeLock.addEventListener("release", () => {
        state.wakeLock = null;
        $("wake-lock-toggle").checked = false;
      });
      announce(
        "Screen wake lock requested. Safari may release it when the page is hidden.",
        "success",
      );
    } catch (error) {
      $("wake-lock-toggle").checked = false;
      announce(`Wake lock unavailable: ${error.message}`, "warning");
    }
  }

  $("start-button").addEventListener("click", () =>
    startCamera($("camera-select").value),
  );
  $("stop-button").addEventListener("click", () => stopCamera());
  $("switch-button").addEventListener("click", async () => {
    const options = [...$("camera-select").options].slice(1);
    if (options.length < 2) {
      announce(
        "Safari has not exposed another camera to switch to.",
        "warning",
      );
      return;
    }
    const index = options.findIndex(
        (option) => option.value === $("camera-select").value,
      ),
      next = options[(index + 1) % options.length];
    $("camera-select").value = next.value;
    await startCamera(next.value);
  });
  $("camera-select").addEventListener("change", () => {
    if (state.track) startCamera($("camera-select").value);
  });
  $("refresh-button").addEventListener("click", async () => {
    await refreshDevices();
    await refreshApiChecks();
  });
  $("wake-lock-toggle").addEventListener("change", (event) =>
    requestWakeLock(event.target.checked),
  );
  document.addEventListener("visibilitychange", async () => {
    if (
      document.visibilityState === "visible" &&
      $("wake-lock-toggle").checked &&
      !state.wakeLock
    )
      await requestWakeLock(true);
    if (document.visibilityState !== "visible" && state.track)
      announce(
        "Safari may pause camera work in the background. Return to this page to confirm the track is still live.",
        "warning",
      );
  });
  window.addEventListener("orientationchange", formatTrack);
  window.addEventListener("pagehide", () => stopCamera(false));
  $("wake-lock-toggle").disabled = !navigator.wakeLock?.request;
  refreshDevices().then(refreshApiChecks);
})();
