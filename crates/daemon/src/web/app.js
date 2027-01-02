"use strict";

const $ = (id) => document.getElementById(id);
const MB = 1 << 20;
const ICONS = {
  pause: "M9 5v14M15 5v14",
  play: "M7 4.5v15l12-7.5z",
  save: "M12 4v11m-5-5 5 5 5-5M5 20h14",
  more: "M12 5h.01M12 12h.01M12 19h.01",
  down: "M7 10l5 5 5-5",
  up: "M7 14l5-5 5 5",
};

let words = {};
const t = (text, values = {}) => {
  let next = 0;
  return (words[text] ?? text.split("|")[0]).replace(/\{(\w*)\}/g, (_, name) => values[name || next++] ?? "");
};

/** The file with the texts for a language of the browser, such as "zh-TW" */
function file(tag) {
  const [base, ...rest] = tag.split("-");
  if (base === "zh") return /hant|tw|hk|mo/i.test(rest) && !/hans/i.test(rest) ? "zh-Hant" : "zh-Hans";
  if (base === "pt") return /pt/i.test(rest) ? "pt-PT" : "pt-BR";
  if (base === "es") return rest.length && !/es/i.test(rest) ? "es-419" : "es";
  if (base === "sr") return /latn/i.test(rest) ? "sr-Latn" : "sr";
  return { no: "nb", tl: "fil", iw: "he", in: "id" }[base] ?? base;
}

async function loadTexts() {
  for (const tag of navigator.languages) {
    const code = file(tag);
    if (code === "en") return;
    const texts = await fetch(`/texts/${code}.json`).catch(() => null);
    if (!texts?.ok) continue;
    words = await texts.json();
    document.documentElement.lang = code;
    document.documentElement.dir = ["ar", "ckb", "fa", "he", "ps", "sd", "ug", "ur"].includes(code) ? "rtl" : "ltr";
    return;
  }
}

async function ask(what, order) {
  const headers = { authorization: `Bearer ${localStorage.getItem("key") ?? ""}` };
  const answer = await fetch(`/api/${what}`, order ? { method: "POST", headers, body: JSON.stringify(order) } : { headers });
  const value = await answer.json();
  if (!answer.ok) throw Object.assign(new Error(value.error), { status: answer.status });
  return value;
}

function size(bytes) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (bytes >= 1024 && i < 4) (bytes /= 1024), i++;
  return `\u2066${i > 1 && bytes < 100 ? bytes.toFixed(1) : Math.round(bytes)} ${units[i]}\u2069`;
}
const speed = (bytes) => size(bytes).replace("\u2069", "/s\u2069");

function left(seconds) {
  const two = (n) => String(Math.floor(n)).padStart(2, "0");
  const h = seconds / 3600;
  return h >= 100 ? "" : h >= 1 ? `${Math.floor(h)}:${two((seconds / 60) % 60)}:${two(seconds % 60)}` : `${Math.floor(seconds / 60)}:${two(seconds % 60)}`;
}

let quiet;
function say(text) {
  $("note").textContent = text;
  $("note").hidden = false;
  clearTimeout(quiet);
  quiet = setTimeout(() => ($("note").hidden = true), 5000);
}

const make = (tag, more = {}, ...inside) => {
  const node = Object.assign(document.createElement(tag), more);
  node.append(...inside);
  return node;
};
function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  svg.setAttribute("viewBox", "0 0 24 24");
  path.setAttribute("d", ICONS[name]);
  svg.append(path);
  return svg;
}
const button = (name, words, does) => {
  const node = make("button", { type: "button", title: words, onclick: does }, icon(name));
  node.setAttribute("aria-label", words);
  return node;
};

function about(d) {
  if (d.state === "failed" || (d.state === "queued" && d.error)) return d.error ?? t("Failed");
  const of = d.total ? (d.state === "done" ? size(d.total) : `\u2066${size(d.done)} / ${size(d.total)}\u2069`) : d.done ? size(d.done) : "";
  const parts = { queued: [t("Queued")], paused: [t("Paused"), of], done: [of, d.host], running: [of, d.speed ? speed(d.speed) : t("Connecting…")] }[d.state];
  if (d.step === "joining") parts.splice(1, 1, t("Merging video and audio…"));
  if (d.state === "running" && d.speed && d.total) parts.push(left((d.total - d.done) / d.speed));
  return parts.filter(Boolean).join(" · ");
}

let shown = { items: [] };
let onlyDone = false;
/** Addresses of the playlists whose downloads are shown */
const opened = new Set();

const send = (what, order) => ask(what, order).then(refresh, (e) => say(e.message));

function draw() {
  const items = shown.items.filter((d) => (d.state === "done") === onlyDone);
  const has = new Map([...$("list").children].map((li) => [li.dataset.is, li]));
  const all = together(items).map((d) => {
    const is = d.inside ? `${d.list.url} ${opened.has(d.list.url)} ${isActive(d.inside)}` : `${d.id} ${d.state} ${d.name} ${d.play} ${d.get}`;
    const li = has.get(is) ?? (d.inside ? playlist(d, is) : item(d, is));
    li.now = d;
    li.classList.toggle("member", Boolean(d.list && !d.inside));
    if (d.inside) {
      li.querySelector(".about").textContent = [t("{} of {} completed", [d.list.completed, d.list.count]), d.speed ? speed(d.speed) : ""].filter(Boolean).join(" · ");
      const bar = li.querySelector("progress");
      if (bar) (bar.max = d.list.count), (bar.value = d.list.completed + d.part);
      return li;
    }
    const line = li.querySelector(".about");
    line.textContent = about(d);
    line.classList.toggle("bad", Boolean(d.error) && d.state !== "running");
    const bar = li.querySelector("progress");
    if (bar && d.total) (bar.max = d.total), (bar.value = d.done);
    return li;
  });
  if (all.length !== $("list").children.length || all.some((li, i) => li !== $("list").children[i])) $("list").replaceChildren(...all);
  $("empty").hidden = all.length > 0;
  $("empty").textContent = onlyDone ? t("No completed downloads") : t("No active downloads");
  $("open").setAttribute("aria-pressed", !onlyDone);
  $("done").setAttribute("aria-pressed", onlyDone);
  const running = isActive(items);
  $("all").hidden = onlyDone || !items.length;
  $("all").textContent = running ? t("Pause all") : t("Resume all");
  $("all").onclick = () => send(running ? "pause" : "resume", { all: true });
  $("speed").textContent = shown.speed ? speed(shown.speed) : "";
  document.title = shown.speed ? `${speed(shown.speed)} · QLDM` : "QLDM";
  limits(shown.limit);
}

const isActive = (items) => items.some((d) => d.state === "running" || d.state === "queued");

/** Puts a row for each playlist at the place of its first download. Its downloads follow if it is open. */
function together(items) {
  const lists = new Map();
  for (const d of items) if (d.list) lists.set(d.list.url, [...(lists.get(d.list.url) ?? []), d]);
  return items.flatMap((d) => {
    if (!d.list) return d;
    const inside = lists.get(d.list.url);
    if (!inside) return [];
    lists.delete(d.list.url);
    const part = inside.reduce((sum, one) => sum + (one.state !== "done" && one.total ? one.done / one.total : 0), 0);
    const row = { list: d.list, inside, part, speed: inside.reduce((sum, one) => sum + one.speed, 0) };
    if (!opened.has(d.list.url)) return row;
    return [row, ...inside.sort((a, b) => (a.list.season ?? 0) - (b.list.season ?? 0) || a.list.number - b.list.number)];
  });
}

/** The row of a playlist */
function playlist(d, is) {
  const { url, title } = d.list;
  const isOpen = opened.has(url);
  const li = make("li", { className: "playlist" }, make("div", { className: "name", textContent: title, dir: "auto" }));
  li.dataset.is = is;
  const tools = make("div", { className: "tools" });
  const ids = () => li.now.inside.filter((one) => one.state !== "done").map((one) => one.id);
  if (isActive(d.inside)) tools.append(button("pause", t("Pause"), () => send("pause", { ids: ids() })));
  else if (!onlyDone) tools.append(button("play", t("Resume"), () => send("resume", { ids: ids() })));
  const unfold = button(isOpen ? "up" : "down", isOpen ? t("Hide videos") : t("Show videos"), () => {
    if (!opened.delete(url)) opened.add(url);
    draw();
  });
  unfold.setAttribute("aria-expanded", isOpen);
  tools.append(unfold);
  li.append(tools, make("div", { className: "about" }));
  if (!onlyDone) li.append(make("progress"));
  return li;
}

function item(d, is) {
  const active = d.state === "running" || d.state === "queued";
  const li = make("li", {}, make("div", { className: "name", textContent: d.name, dir: "auto" }));
  li.dataset.is = is;
  const tools = make("div", { className: "tools" });
  if (d.state === "done") {
    if (d.play) tools.append(button("play", t("Play"), () => play(li.now)));
    if (d.get) tools.append(save(d, icon("save")));
  } else if (active) tools.append(button("pause", t("Pause"), () => send("pause", { ids: [d.id] })));
  else tools.append(button("play", t("Resume"), () => send("resume", { ids: [d.id] })));
  tools.append(button("more", t("More"), () => choices(li.now)));
  li.append(tools, make("div", { className: "about" }));
  if (d.state !== "done") li.append(make("progress"));
  return li;
}

/** A link that saves the file on this device */
function save(d, inside, more = {}) {
  const link = make("a", { href: d.get, download: d.name, title: t("Save to this device"), ...more }, inside);
  link.setAttribute("aria-label", link.title);
  return link;
}

function limits(now) {
  const all = [0, 0.5, 1, 2, 5, 10, 25].map((n) => n * MB);
  if (!all.includes(now)) all.push(now);
  if ($("limit").children.length !== all.length)
    $("limit").replaceChildren(...all.map((n) => make("option", { value: n, textContent: n ? speed(n) : t("No limit") })));
  if (document.activeElement !== $("limit")) $("limit").value = now;
}

function sheet(title, ...inside) {
  const dialog = $("sheet");
  dialog.querySelector("h2").textContent = title;
  dialog.querySelector("div").replaceChildren(...inside);
  if (!dialog.open) dialog.showModal();
}
const close = () => $("sheet").close();
const choice = (words, does, more = {}) => make("button", { type: "button", textContent: words, onclick: () => (close(), does()), ...more });

function choices(d) {
  const all = [];
  if (d.play) all.push(choice(t("Play"), () => play(d)));
  if (d.get) all.push(save(d, t("Save to this device"), { onclick: close }));
  all.push(choice(t("Remove from list"), () => remove(d, false)));
  if (d.state === "done") all.push(choice(t("Delete file"), () => remove(d, true), { className: "bad" }));
  sheet(d.name, ...all);
}

function remove(d, file) {
  const words = file ? t("Delete file") : t("Remove from list");
  const box = make("input", { type: "checkbox", checked: file });
  const more = make("label", { className: "tick" });
  more.append(box, t("Also delete from the disk"));
  const asks = d.state === "done" && !file ? [more] : [];
  setTimeout(() => sheet(words, make("p", { textContent: d.name }), ...asks, choice(words, () => send("remove", { ids: [d.id], file: box.checked }), { className: "bad" }), choice(t("Cancel"), () => {})));
}

function play(d) {
  const kind = /\.(mp3|m4a|aac|ogg|oga|opus|flac|wav|wma)$/i.test(d.name) ? "audio" : "video";
  const media = make(kind, { src: d.play, controls: true, autoplay: true, playsInline: true });
  const link = make("a", { href: `${location.origin}${d.play}`, target: "_blank", textContent: t("Open in another app") });
  media.onerror = () => say(t("This browser cannot play the file."));
  const keep = d.get ? [save(d, t("Save to this device"), { className: "key" })] : [];
  sheet(d.name, media, ...keep, link, choice(t("Close"), () => {}));
}

$("sheet").addEventListener("close", () => $("sheet").querySelector("div").replaceChildren());
$("sheet").addEventListener("click", (e) => e.target === $("sheet") && close());

async function add(url) {
  const { video } = await ask("is-video", { url });
  if (!video) return void (await start({ url }));
  sheet(t("Looking for videos…"), make("progress"), choice(t("Cancel"), () => {}));
  const found = await ask("look", { url });
  if (!$("sheet").open) return;
  if (!found.choices.length) {
    close();
    return void (await start({ url }));
  }
  const words = (c) => (c.kind === "audio" ? t("Audio") : `${c.height ?? ""}p`) + (c.fps > 30 ? ` ${c.fps}` : "") + (c.hdr ? " HDR" : "");
  const wish = (c) => ({ kind: c.kind, title: found.title, height: c.height, ext: c.ext, formats: c.formats });
  const offered = found.choices.filter((c) => !c.more).map((c) => {
    const node = choice("", () => start({ url: found.url, video: wish(c) }).catch((e) => say(e.message)));
    node.append(make("span", { textContent: words(c) }), make("small", { textContent: [c.ext.toUpperCase(), c.bytes && size(c.bytes + (c.sound ?? 0))].filter(Boolean).join(" · ") }));
    return node;
  });
  sheet(found.title, ...offered, choice(t("Cancel"), () => {}));
}

async function start(order) {
  await ask("add", order);
  $("link").value = "";
  onlyDone = false;
  say(t("Download added."));
  await refresh();
}

$("add").onsubmit = async (e) => {
  e.preventDefault();
  const links = $("link").value.split(/\s+/).filter(Boolean);
  const go = $("add").querySelector("button");
  go.disabled = true;
  try {
    if (links.length > 1) for (const url of links) await start({ url });
    else if (links.length) await add(links[0]);
  } catch (e) {
    close();
    say(e.message);
  }
  go.disabled = false;
};
$("open").onclick = () => ((onlyDone = false), draw());
$("done").onclick = () => ((onlyDone = true), draw());
$("limit").onchange = () => (send("limit", { limit: Number($("limit").value) }), $("limit").blur());

/** The request to connect. QLDM shows a PIN for it. */
let request = null;

/** Shows the form for the PIN of a request, or the button to ask for one. */
function begin(asked = null, trouble = "") {
  request = asked;
  $("pin").hidden = $("back").hidden = !asked;
  $("pin").value = "";
  $("connect").querySelector("label").textContent = asked ? t("Enter the PIN that QLDM shows.") : t("Select Connect. QLDM then shows a PIN for this device.");
  complain(trouble);
  if (asked) $("pin").focus();
}

function complain(text) {
  $("wrong").textContent = text;
  $("wrong").hidden = !text;
}

/** Asks for a PIN, or sends it and keeps the key that this device receives. */
async function connect() {
  try {
    if (!request) return begin((await ask("ask", {})).request);
    const pin = $("pin").value.replace(/\D/g, "");
    localStorage.setItem("key", (await ask("connect", { request, pin })).key);
    begin();
    await refresh();
  } catch (e) {
    if (e.status === 429) begin(null, t("QLDM does not accept requests from this device at the moment. Try again later."));
    else if (e.status === 410) begin(null, t("The PIN is no longer valid. Select Connect to get a new one."));
    else if (e.status === 403) complain(t("The PIN is wrong.")), $("pin").select();
    else say(t("QLDM cannot be reached. Is it open, and are both devices in the same network?"));
  }
}
$("connect").onsubmit = async (e) => {
  e.preventDefault();
  const go = $("connect").querySelector(".key");
  if (go.disabled) return;
  go.disabled = true;
  await connect();
  go.disabled = false;
};
$("back").onclick = () => begin();

let next;
async function refresh() {
  clearTimeout(next);
  let wait = 1000;
  try {
    shown = await ask("list");
    $("main").hidden = $("limit").hidden = false;
    $("connect").hidden = true;
    draw();
  } catch (e) {
    wait = 4000;
    if (e.status === 401) {
      $("main").hidden = $("limit").hidden = true;
      $("speed").textContent = "";
      close();
      if ($("connect").hidden) {
        $("connect").hidden = false;
        begin();
      }
    } else say(t("QLDM cannot be reached. Is it open, and are both devices in the same network?"));
  }
  if (!document.hidden) next = setTimeout(refresh, wait);
}

loadTexts().then(() => {
  // On Android, the app is used instead of the page.
  if (/Android/.test(navigator.userAgent)) {
    const [open, get] = $("app").children;
    open.textContent = t("Open in the QLDM app");
    open.href = `qldm://${location.hostname}:${location.port || 80}`;
    get.textContent = t("Download the app");
    $("app").hidden = false;
    return;
  }
  $("link").placeholder = t("Paste a link");
  $("link").setAttribute("aria-label", t("Paste a link"));
  $("limit").setAttribute("aria-label", t("Speed limit"));
  $("add").querySelector("button").textContent = t("Download");
  $("open").textContent = t("Active");
  $("done").textContent = t("Completed");
  $("connect").querySelector("h2").textContent = t("Connect this device");
  $("back").textContent = t("Cancel");
  $("connect").querySelector(".key").textContent = t("Connect");
  document.addEventListener("visibilitychange", () => document.hidden || refresh());
  refresh();
});
