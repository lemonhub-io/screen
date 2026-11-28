const $ = (id) => document.getElementById(id);

const well = $("well");
const empty = $("empty");
const player = $("player");
const playout = $("playout");
const mask = $("mask");
const dimTop = $("dim-top");
const dimLeft = $("dim-left");
const dimRight = $("dim-right");
const dimBottom = $("dim-bottom");
const handle = $("handle");
const progress = $("progress");
const status = $("status");
const fileInput = $("file");
const pick = $("pick");
const apply = $("apply");
const fullBtn = $("full");
const resetBtn = $("reset");
const save = $("save");

const state = {
  token: 0,
  file: null,
  url: null,
  ready: false,
  exporting: false,
  recorder: null,
  kind: "",
  auto: null,
  guess: null,
  crop: null,
  anchorBottom: 0,
  dragged: false,
};

let wasm;

pick.addEventListener("click", () => fileInput.click());
empty.addEventListener("click", () => fileInput.click());
fileInput.addEventListener("change", () => {
  const file = fileInput.files && fileInput.files[0];
  fileInput.value = "";
  if (file) take(file);
});

document.addEventListener("dragover", (e) => e.preventDefault());
document.addEventListener("drop", (e) => {
  e.preventDefault();
  well.classList.remove("over");
  const file = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
  if (file) take(file);
});
well.addEventListener("dragover", (e) => {
  e.preventDefault();
  well.classList.add("over");
});
well.addEventListener("dragleave", () => well.classList.remove("over"));

apply.addEventListener("click", () => {
  if (!state.guess) return;
  state.crop = { ...state.guess };
  state.anchorBottom = state.crop.y + state.crop.h;
  render();
});
fullBtn.addEventListener("click", () => {
  state.crop = fullCrop();
  state.anchorBottom = player.videoHeight;
  render();
});
resetBtn.addEventListener("click", () => {
  if (!state.auto) return;
  state.crop = { ...state.auto };
  state.anchorBottom = state.crop.y + state.crop.h;
  render();
});
save.addEventListener("click", () => exportVideo());

well.addEventListener("click", (e) => {
  if (!state.ready || state.exporting || state.dragged) return;
  if (e.target.closest("#handle, #empty, button")) return;
  if (player.paused) player.play();
  else player.pause();
});

handle.addEventListener("pointerdown", (e) => {
  if (!state.crop || state.exporting) return;
  handle.setPointerCapture(e.pointerId);
  state.dragged = false;
  moveCut(e.clientY);
});
handle.addEventListener("pointermove", (e) => {
  if (!handle.hasPointerCapture(e.pointerId)) return;
  state.dragged = true;
  moveCut(e.clientY);
});
handle.addEventListener("pointerup", () => {
  setTimeout(() => {
    state.dragged = false;
  }, 0);
});
handle.addEventListener("keydown", (e) => {
  if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
  e.preventDefault();
  const step = e.shiftKey ? 10 : 1;
  setTop(state.crop.y + (e.key === "ArrowDown" ? step : -step));
});

let wasmPromise;

loadWasm().catch(() => {
  status.textContent = "识别失败";
});

function loadWasm() {
  if (!wasmPromise) wasmPromise = fetchWasm();
  return wasmPromise;
}

async function fetchWasm() {
  const res = await fetch("screen_crop.wasm");
  if (!res.ok) throw new Error("wasm");
  const { instance } = await WebAssembly.instantiate(await res.arrayBuffer(), {});
  wasm = instance.exports;
  if (!wasm.analyze || !wasm.memory) throw new Error("exports");
}

async function take(file) {
  const my = ++state.token;
  stopExport();
  try {
    await loadWasm();
  } catch (err) {
    status.textContent = "识别失败";
    return;
  }
  state.file = file;
  if (state.url) URL.revokeObjectURL(state.url);
  state.url = URL.createObjectURL(file);
  state.ready = false;
  state.crop = null;
  state.auto = null;
  state.guess = null;
  well.classList.remove("ready", "exporting");
  status.textContent = "识别中";
  render();
  player.src = state.url;
  player.volume = 1;
  try {
    await loaded(player);
    if (my !== state.token) return;
    if (!player.videoWidth) throw new Error("empty");
    await detect(my);
  } catch (err) {
    if (my !== state.token) return;
    const msg = err && err.message;
    status.textContent = msg === "empty" || msg === "decode" ? "这个文件没有画面" : "识别失败";
    state.ready = false;
    render();
  }
}

async function detect(my) {
  const sw = sampleSize(player.videoWidth, player.videoHeight);
  const canvas = document.createElement("canvas");
  canvas.width = sw.w;
  canvas.height = sw.h;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  const times = sampleTimes(player.duration);
  const frames = [];
  for (const t of times) {
    await seek(player, t);
    if (my !== state.token) return;
    ctx.drawImage(player, 0, 0, sw.w, sw.h);
    frames.push(ctx.getImageData(0, 0, sw.w, sw.h).data);
  }
  const bytes = concat(frames);
  const det = analyze(bytes, sw.w, sw.h, frames.length);
  if (my !== state.token) return;

  const vw = player.videoWidth;
  const vh = player.videoHeight;
  const sx = vw / sw.w;
  const sy = vh / sw.h;
  const content = clampRect(
    {
      x: Math.round(det.content_x * sx),
      y: Math.round(det.content_y * sy),
      w: Math.round(det.content_w * sx),
      h: Math.round(det.content_h * sy),
    },
    vw,
    vh,
  );
  let bar = Math.round(det.bar_px * sy);
  let suggested = Math.round(det.suggested_bar_px * sy);
  const isScreen = det.is_screen === 1;

  const guessY = content.y + (isScreen ? bar : suggested > 0 ? suggested : 0);
  if (guessY > 0) {
    await seek(player, times[Math.floor(times.length / 2)] || 0);
    if (my !== state.token) return;
    const snapped = await refineLine(content.x, content.w, guessY);
    if (isScreen) bar = Math.max(0, snapped - content.y);
    else if (suggested > 0) suggested = Math.max(0, snapped - content.y);
    else {
      const shift = snapped - content.y;
      content.h -= shift;
      content.y = snapped;
    }
  }

  const innerBottom = content.y + content.h;
  const suggestedTop = content.y + (isScreen ? bar : suggested);
  const guess = innerBottom - suggestedTop >= 2
    ? { x: content.x, y: clamp(suggestedTop, 0, innerBottom - 2), w: content.w, h: 0 }
    : null;
  if (guess) guess.h = innerBottom - guess.y;

  const full = fullCrop();
  const hasGuess = guess && !same(guess, full);
  state.kind = isScreen ? "录屏" : hasGuess ? "可能是录屏" : "不像录屏";
  state.auto = isScreen && guess ? { ...guess } : full;
  state.guess = hasGuess ? guess : null;
  state.crop = { ...state.auto };
  state.anchorBottom = state.crop.y + state.crop.h;
  state.ready = true;
  well.classList.add("ready");
  dimTop.classList.add("settle");
  render();
  setTimeout(() => dimTop.classList.remove("settle"), 220);
}

function sampleSize(vw, vh) {
  const maxSide = 360;
  if (vw >= vh) {
    return { w: maxSide, h: Math.max(2, Math.round((vh * maxSide) / vw)) };
  }
  return { w: Math.max(2, Math.round((vw * maxSide) / vh)), h: maxSide };
}

function sampleTimes(duration) {
  if (!Number.isFinite(duration) || duration <= 0.2) return [0];
  const pad = Math.min(0.25, duration * 0.08);
  const start = pad;
  const end = Math.max(start, duration - pad);
  const n = duration < 0.8 ? 1 : 5;
  if (n === 1) return [(start + end) / 2];
  const out = [];
  for (let i = 0; i < n; i++) out.push(start + ((end - start) * (i + 0.5)) / n);
  return out;
}

function analyze(bytes, w, h, count) {
  const ptr = wasm.alloc(bytes.byteLength);
  const out = wasm.alloc(48);
  if (!ptr || !out) throw new Error("alloc");
  new Uint8Array(wasm.memory.buffer, ptr, bytes.byteLength).set(bytes);
  wasm.analyze(ptr, w, h, count, out);
  const raw = new Uint32Array(wasm.memory.buffer, out, 12).slice();
  wasm.dealloc(ptr, bytes.byteLength);
  wasm.dealloc(out, 48);
  return {
    x: raw[0],
    y: raw[1],
    width: raw[2],
    height: raw[3],
    bar_px: raw[4],
    suggested_bar_px: raw[5],
    confidence: raw[6],
    is_screen: raw[7],
    content_x: raw[8],
    content_y: raw[9],
    content_w: raw[10],
    content_h: raw[11],
  };
}

async function refineLine(x, rw, guess) {
  const vw = player.videoWidth;
  const vh = player.videoHeight;
  const long = Math.max(vw, vh);
  const factor = long > 1280 ? 1280 / long : 1;
  const cw = Math.max(2, Math.round(vw * factor));
  const ch = Math.max(2, Math.round(vh * factor));
  const canvas = document.createElement("canvas");
  canvas.width = cw;
  canvas.height = ch;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  ctx.drawImage(player, 0, 0, cw, ch);
  const img = ctx.getImageData(0, 0, cw, ch);
  const gx = Math.round(x * factor);
  const grw = Math.max(1, Math.round(rw * factor));
  const gguess = clamp(Math.round(guess * factor), 1, ch - 1);
  const radius = Math.max(4, Math.round((vw / 360 + 2) * factor));
  const y = callRefine(img.data, cw, ch, gx, grw, gguess, radius);
  return clamp(Math.round(y / factor), 0, vh - 2);
}

function callRefine(bytes, w, h, x, rw, guess, radius) {
  const ptr = wasm.alloc(bytes.byteLength);
  if (!ptr) return guess;
  new Uint8Array(wasm.memory.buffer, ptr, bytes.byteLength).set(bytes);
  const y = wasm.refine_cut(ptr, w, h, x, rw, guess, radius);
  wasm.dealloc(ptr, bytes.byteLength);
  return y;
}

function moveCut(clientY) {
  const rect = well.getBoundingClientRect();
  if (!rect.height || !state.crop) return;
  const y = Math.round(((clientY - rect.top) / rect.height) * player.videoHeight);
  setTop(y);
}

function setTop(y) {
  if (!state.crop) return;
  const bottom = state.anchorBottom || player.videoHeight;
  const top = clamp(y, 0, bottom - 2);
  state.crop.y = top;
  state.crop.h = bottom - top;
  render();
}

function render() {
  const show = state.ready && !state.exporting;
  empty.hidden = state.ready || status.textContent === "识别中";
  mask.hidden = !show;
  well.classList.toggle("exporting", state.exporting);
  playout.hidden = !state.exporting;
  progress.hidden = !state.exporting;
  if (!state.exporting) progress.style.transform = "scaleX(0)";

  if (show && state.crop) {
    const vw = player.videoWidth;
    const vh = player.videoHeight;
    const c = state.crop;
    place(dimTop, 0, 0, 100, (c.y / vh) * 100);
    place(dimLeft, 0, (c.y / vh) * 100, (c.x / vw) * 100, (c.h / vh) * 100);
    place(dimRight, ((c.x + c.w) / vw) * 100, (c.y / vh) * 100, ((vw - c.x - c.w) / vw) * 100, (c.h / vh) * 100);
    place(dimBottom, 0, ((c.y + c.h) / vh) * 100, 100, ((vh - c.y - c.h) / vh) * 100);
    handle.style.top = (c.y / vh) * 100 + "%";
    handle.setAttribute("aria-valuenow", String(c.y));
    handle.setAttribute("aria-valuemax", String(vh));
    if (!state.exporting) status.textContent = state.kind + "  顶栏 " + c.y;
  }

  const full = state.ready ? fullCrop() : null;
  fullBtn.hidden = !show || !state.crop || same(state.crop, full);
  resetBtn.hidden = !show || !state.auto || same(state.crop, state.auto);
  apply.hidden = !show || !state.guess || same(state.crop, state.guess);
  save.hidden = !show || !state.crop || same(state.crop, full);
  save.disabled = state.exporting;
}

function place(el, x, y, w, h) {
  el.style.left = x + "%";
  el.style.top = y + "%";
  el.style.width = Math.max(0, w) + "%";
  el.style.height = Math.max(0, h) + "%";
}

async function exportVideo() {
  if (!state.crop || state.exporting) return;
  if (!window.MediaRecorder) {
    status.textContent = "这个浏览器不能导出";
    return;
  }
  const mime = pickMime();
  if (!mime) {
    status.textContent = "这个浏览器不能导出";
    return;
  }
  const my = state.token;
  const vw = player.videoWidth;
  const vh = player.videoHeight;
  const c = evenCrop(state.crop, vw, vh);
  playout.width = c.w;
  playout.height = c.h;
  const ctx = playout.getContext("2d", { alpha: false });
  state.exporting = true;
  status.textContent = "导出中";
  render();
  const prevVolume = player.volume;
  player.pause();
  try {
    await seek(player, 0);
    ctx.drawImage(player, c.x, c.y, c.w, c.h, 0, 0, c.w, c.h);
    const canvasStream = playout.captureStream(30);
    const source = player.captureStream
      ? player.captureStream()
      : player.mozCaptureStream
        ? player.mozCaptureStream()
        : null;
    if (source) {
      for (const track of source.getAudioTracks()) canvasStream.addTrack(track);
    }
    const chunks = [];
    const rec = new MediaRecorder(canvasStream, {
      mimeType: mime,
      videoBitsPerSecond: 8_000_000,
    });
    state.recorder = rec;
    rec.ondataavailable = (e) => {
      if (e.data && e.data.size) chunks.push(e.data);
    };
    const stopped = new Promise((resolve) => {
      rec.onstop = resolve;
    });
    player.volume = 0;
    rec.start(250);
    await player.play();
    await new Promise((resolve) => {
      const draw = () => {
        if (my !== state.token) {
          resolve();
          return;
        }
        ctx.drawImage(player, c.x, c.y, c.w, c.h, 0, 0, c.w, c.h);
        const dur = player.duration || 0;
        if (dur > 0) progress.style.transform = "scaleX(" + Math.min(1, player.currentTime / dur) + ")";
        if (player.ended || (dur && player.currentTime >= dur - 0.05)) {
          resolve();
          return;
        }
        if (player.requestVideoFrameCallback) player.requestVideoFrameCallback(draw);
        else requestAnimationFrame(draw);
      };
      if (player.requestVideoFrameCallback) player.requestVideoFrameCallback(draw);
      else requestAnimationFrame(draw);
    });
    if (rec.state !== "inactive") rec.stop();
    await stopped;
    if (my !== state.token) return;
    const ext = mime.includes("mp4") ? "mp4" : "webm";
    const blob = new Blob(chunks, { type: mime.split(";")[0] });
    const a = document.createElement("a");
    const base = (state.file && state.file.name ? state.file.name : "screen").replace(/\.[^.]+$/, "");
    a.href = URL.createObjectURL(blob);
    a.download = base + "-crop." + ext;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 5000);
  } catch (err) {
    if (my === state.token) status.textContent = "导出失败";
  } finally {
    player.volume = prevVolume;
    player.pause();
    state.exporting = false;
    if (my === state.token) render();
  }
}

function stopExport() {
  player.pause();
  if (state.recorder && state.recorder.state !== "inactive") state.recorder.stop();
  state.exporting = false;
}

function pickMime() {
  const types = [
    "video/mp4;codecs=avc1.42E01E,mp4a.40.2",
    "video/mp4",
    "video/webm;codecs=vp9,opus",
    "video/webm;codecs=vp8,opus",
    "video/webm",
  ];
  return types.find((t) => MediaRecorder.isTypeSupported(t)) || "";
}

function evenCrop(c, vw, vh) {
  let x = Math.max(0, c.x & ~1);
  let y = Math.max(0, c.y & ~1);
  let w = Math.max(2, c.w & ~1);
  let h = Math.max(2, c.h & ~1);
  if (x + w > vw) w = Math.max(2, (vw - x) & ~1);
  if (y + h > vh) h = Math.max(2, (vh - y) & ~1);
  return { x, y, w, h };
}

function fullCrop() {
  return { x: 0, y: 0, w: player.videoWidth, h: player.videoHeight };
}

function same(a, b) {
  return !!a && !!b && a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;
}

function clampRect(r, vw, vh) {
  const x = clamp(r.x, 0, vw - 2);
  const y = clamp(r.y, 0, vh - 2);
  const w = clamp(r.w, 2, vw - x);
  const h = clamp(r.h, 2, vh - y);
  return { x, y, w, h };
}

function clamp(n, a, b) {
  return Math.max(a, Math.min(b, n));
}

function concat(chunks) {
  const len = chunks.reduce((n, c) => n + c.length, 0);
  const out = new Uint8Array(len);
  let o = 0;
  for (const c of chunks) {
    out.set(c, o);
    o += c.length;
  }
  return out;
}

function seek(video, time) {
  const end = Number.isFinite(video.duration) ? Math.max(0, video.duration - 0.04) : 0;
  const t = Math.min(Math.max(time, 0), end || time);
  if (Math.abs(video.currentTime - t) < 0.001) return Promise.resolve();
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      video.removeEventListener("seeked", onSeeked);
      reject(new Error("seek"));
    }, 8000);
    function onSeeked() {
      clearTimeout(timer);
      video.removeEventListener("seeked", onSeeked);
      resolve();
    }
    video.addEventListener("seeked", onSeeked);
    video.currentTime = t;
  });
}

function loaded(video) {
  if (video.readyState >= 1) return Promise.resolve();
  return new Promise((resolve, reject) => {
    const ok = () => {
      cleanup();
      resolve();
    };
    const bad = () => {
      cleanup();
      reject(new Error("decode"));
    };
    const cleanup = () => {
      video.removeEventListener("loadedmetadata", ok);
      video.removeEventListener("error", bad);
    };
    video.addEventListener("loadedmetadata", ok);
    video.addEventListener("error", bad);
  });
}
