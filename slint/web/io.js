// What the browser can do for the app: see src/web/io.rs.

const BLOCKS = "application/x-squiggle";
const wait = (ms) => new Promise((go) => setTimeout(go, ms));
const TYPES = {
  pdf: "application/pdf", png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp",
  bmp: "image/bmp", txt: "text/plain;charset=utf-8", md: "text/plain;charset=utf-8", csv: "text/plain;charset=utf-8",
  mp3: "audio/mpeg", wav: "audio/wav", flac: "audio/flac", ogg: "audio/ogg", m4a: "audio/mp4", mp4: "video/mp4",
  mov: "video/quicktime", webm: "video/webm",
};
const blob = (name, bytes) => new Blob([bytes], { type: TYPES[name.split(".").pop().toLowerCase()] ?? "application/octet-stream" });
const read = async (files, path = (file) => file.name) =>
  Promise.all([...files].map(async (file) => [path(file), new Uint8Array(await file.arrayBuffer())]));

/** A while later nobody needs the address any more. */
function address(what, then) {
  const url = URL.createObjectURL(what);
  setTimeout(() => URL.revokeObjectURL(url), 10 * 60 * 1000);
  return then(url);
}

function download(name, bytes) {
  address(blob(name, bytes), (url) => {
    const link = document.createElement("a");
    link.href = url;
    link.download = name;
    link.click();
  });
}

// ---- the clipboard ----
// A page may only look at it while the user pastes, so the key that pastes waits for that.

let clip = null; // { blocks, html, text, files: [[name, bytes]] }
let replaying = false, taken = false, wrote = 0;

function replay(event) {
  const at = document.activeElement ?? document.body;
  const { key, code, ctrlKey, metaKey, shiftKey } = event;
  taken = false;
  replaying = true;
  try {
    at.dispatchEvent(new KeyboardEvent("keydown", { key, code, ctrlKey, metaKey, shiftKey, bubbles: true, cancelable: true }));
  } finally {
    replaying = false;
  }
  return taken;
}

let pressed = null;
addEventListener("keydown", (event) => {
  const paste = (event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === "v";
  if (!paste || replaying) return;
  event.stopImmediatePropagation();
  pressed = event;
}, true);

addEventListener("paste", (event) => {
  const data = event.clipboardData, key = pressed;
  pressed = null;
  if (!data) return;
  const text = data.getData("text/plain"), html = data.getData("text/html"), blocks = data.getData(BLOCKS);
  const files = [...data.files];
  if (files.length && !text && !blocks) {
    event.preventDefault();
    event.stopImmediatePropagation();
    read(files).then((files) => {
      clip = { files };
      if (key) replay(key);
    });
    return;
  }
  clip = { text, html, blocks, files: [] };
  // The page reads it itself. Plain text fields take the event.
  if (key && replay(key)) {
    event.preventDefault();
    event.stopImmediatePropagation();
  }
}, true);

function give(event) {
  if (Date.now() - wrote > 500 || !clip) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  event.clipboardData.setData("text/plain", clip.text);
  if (clip.html) event.clipboardData.setData("text/html", clip.html);
  if (clip.blocks) event.clipboardData.setData(BLOCKS, clip.blocks);
}
addEventListener("copy", give, true);
addEventListener("cut", give, true);

// ---- files that are let go over the page ----

let dropped = null;
addEventListener("dragover", (event) => event.preventDefault());
addEventListener("drop", (event) => {
  event.preventDefault();
  const files = event.dataTransfer?.files;
  if (files?.length) read(files).then((files) => dropped?.(files));
});

// ---- sound ----

let sound = null;

globalThis.squiggleIo = {
  /** `folder`: everything in one. Nothing happens if nothing is chosen. */
  choose(accept, folder, tell) {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = accept;
    input.webkitdirectory = folder;
    input.onchange = () => {
      if (input.files.length) read(input.files, (file) => (folder && file.webkitRelativePath) || file.name).then(tell);
    };
    input.click();
  },
  on_drop: (tell) => { dropped = tell; },
  download,
  show(name, bytes) {
    const what = blob(name, bytes);
    if (what.type === "application/octet-stream") return download(name, bytes);
    address(what, (url) => { if (!open(url, "_blank")) download(name, bytes); });
  },
  print(bytes) {
    document.getElementById("sheets")?.remove();
    const frame = document.createElement("iframe");
    frame.id = "sheets";
    frame.style.cssText = "position:fixed;width:0;height:0;border:0;visibility:hidden";
    address(blob("a.pdf", bytes), (url) => { frame.src = url; });
    frame.onload = async () => {
      await wait(300); // Until the sheets are drawn.
      try {
        frame.contentWindow.focus();
        frame.contentWindow.print();
      } catch {
        open(frame.src, "_blank");
      }
    };
    document.body.append(frame);
  },
  /** [blocks, html, text, files] or nothing. */
  paste() {
    taken = true;
    return clip ? [clip.blocks || undefined, clip.html || undefined, clip.text || undefined, clip.files ?? []] : undefined;
  },
  copy(text, html, blocks) {
    clip = { text, html, blocks, files: [] };
    wrote = Date.now();
    return document.execCommand("copy");
  },
  sound_open(name, bytes) {
    sound?.pause();
    sound = address(blob(name, bytes), (url) => new Audio(url));
    return sound.play().then(() => undefined, () => "no");
  },
  sound_stop() {
    sound?.pause();
    sound = null;
  },
  sound_press() {
    if (sound?.paused) sound.play().catch(() => {});
    else sound?.pause();
  },
  sound_seek: (part) => { if (sound?.duration) sound.currentTime = sound.duration * part; },
  /** Where it is, how long it is, and whether it plays. In milliseconds. */
  sound_now: () => [(sound?.currentTime ?? 0) * 1000, (sound?.duration || 0) * 1000, sound && !sound.paused && !sound.ended ? 1 : 0],
  async get(url, names, values) {
    const headers = Object.fromEntries(names.map((name, i) => [name, values[i]]));
    const answer = await fetch(url, { headers, credentials: "omit", referrerPolicy: "no-referrer", signal: AbortSignal.timeout(40000) });
    return [answer.status, new Uint8Array(await answer.arrayBuffer())];
  },
};
