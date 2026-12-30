// Hands browser downloads to the application through native messaging. A browser download is only held at
// first; it is canceled when the application has started a download of the same size.
//
// Based on the extension of HyperDownload (MIT, see THIRD-PARTY-NOTICES.md).

if (globalThis.importScripts) importScripts("texts.js");
if (globalThis.importScripts) importScripts("sites.js");

const HOST = "qldm.host";
const MANIFEST = chrome.runtime.getManifest();
const NAME = MANIFEST.short_name;
const SITES = globalThis.sites ?? { hasOnlyPage: () => false, addressOf: (url) => url, listOf: () => null, knownOnPage: async () => ({}) };
// The extension in the installation folder of the application.
const OWN_ID = "afekmgifefhfmdgnkmflkkccohfiphdm";
const DEFAULTS = { enabled: true, minMb: 1, excluded: [] };
const MB = 1024 * 1024;

// Browsers keep running the old script after the files of an unpacked extension were updated.
const VERSION = MANIFEST.version;
const inFolder = () => fetch(chrome.runtime.getURL("manifest.json"), { cache: "no-store" }).then((r) => r.json());

async function renew() {
  const { version } = await inFolder().catch(() => ({}));
  if (!version || version === VERSION) return;
  await new Promise((done) => setTimeout(done, 2000));
  if ((await inFolder().catch(() => ({}))).version === version) chrome.runtime.reload();
}
renew();

// Restarts the content scripts in pages that were open during an update.
async function intoOpenPages() {
  const tabs = await chrome.tabs.query({ url: ["http://*/*", "https://*/*"] });
  for (const { js, exclude_matches } of MANIFEST.content_scripts)
    for (const tab of tabs) {
      if (exclude_matches && isLeftOut(tab.url)) continue;
      chrome.scripting.executeScript({ target: { tabId: tab.id, allFrames: !exclude_matches }, files: js }).catch(() => {});
    }
}
chrome.runtime.onInstalled.addListener(intoOpenPages);

// Sites on which this version of the extension does not offer videos.
const LEFT_OUT = MANIFEST.content_scripts.flatMap((c) => c.exclude_matches ?? []).map((pattern) => /^\*:\/\/\*\.([^/]+)\//.exec(pattern)[1]);
function isLeftOut(url) {
  const host = parsed(url)?.hostname ?? "";
  return LEFT_OUT.some((site) => host === site || host.endsWith(`.${site}`));
}

let notes = [];
let held = [];
// The browser stops this script when it is idle, so its state is kept in the session storage.
const restored = chrome.storage.session.get({ notes: [], held: [] }).then(async (saved) => {
  notes = saved.notes;
  for (const id of saved.held) await chrome.downloads.resume(id).catch(() => {});
});
const keep = () => chrome.storage.session.set({ notes, held });

const bare = (url) => url.split("#")[0];

// Notes URLs that affect a following download. "form": response to a form; "save": the context menu was
// opened on it.
async function remember(kind, urls) {
  await restored;
  const until = Date.now() + 120_000;
  notes = notes.filter((n) => n.until > Date.now() && !(kind === "save" && n.kind === "save"));
  notes.push(...urls.map((url) => ({ kind, url: bare(url), until })));
  notes = notes.slice(-50);
  await keep();
}

const noted = (kind, url) => notes.some((n) => n.kind === kind && n.url === bare(url) && n.until > Date.now());

async function ask(message) {
  try {
    const reply = await chrome.runtime.sendNativeMessage(HOST, message);
    if (reply?.look) await wear(reply.look);
    return reply ?? { ok: false, error: "no response" };
  } catch (e) {
    return { ok: false, unreachable: true, error: e.message };
  }
}

// Keeps the appearance of the application window for the video button and the popup.
let lookedAt = 0;
async function wear(look) {
  lookedAt = Date.now();
  const before = (await chrome.storage.local.get("look")).look;
  if (JSON.stringify(before) !== JSON.stringify(look)) await chrome.storage.local.set({ look });
  if (await texts.choose(look.language)) install();
}

function checkLook() {
  if (Date.now() - lookedAt < 1_500) return;
  lookedAt = Date.now();
  ask({ type: "hello" });
}

const settings = () => chrome.storage.sync.get(DEFAULTS);

// Cookies from the cookie store of the window or container the download belongs to.
async function cookies(url, store) {
  try {
    const all = await chrome.cookies.getAll(store ? { url, storeId: store } : { url });
    return all.map((c) => `${c.name}=${c.value}`).join("; ");
  } catch {
    return "";
  }
}

const parsed = (url) => {
  try {
    return new URL(url);
  } catch {
    return null;
  }
};

// Follows the browsers' default policy, strict-origin-when-cross-origin.
function referrerFor(page, url) {
  const [from, to] = [parsed(page), parsed(url)];
  if (!from || !to || !/^https?:$/.test(from.protocol)) return "";
  if (from.origin === to.origin) return bare(page);
  return from.protocol === "https:" && to.protocol === "http:" ? "" : `${from.origin}/`;
}

async function log(item, taken, why) {
  if (item.incognito) return;
  const { log } = await chrome.storage.local.get({ log: [] });
  const url = parsed(item.url);
  const name = baseName(item.filename) || url?.pathname.split("/").pop() || url?.hostname;
  log.unshift({ at: Date.now(), name, site: url?.hostname, taken, why });
  await chrome.storage.local.set({ log: log.slice(0, 15) });
}

function badge(good) {
  chrome.action.setBadgeBackgroundColor({ color: good ? "#1a7f37" : "#b42318" });
  chrome.action.setBadgeText({ text: good ? "✓" : "!" });
  setTimeout(() => chrome.action.setBadgeText({ text: "" }), 4000);
}

const baseName = (path) => (path ?? "").split(/[\\/]/).pop();

// Returns why the browser keeps the download, or nothing.
async function reasonToLeave(item, url) {
  const s = await settings();
  if (!s.enabled) return { silent: true };
  if (!/^https?:/i.test(url)) return { silent: true };
  if (item.incognito) return { silent: true };
  if (noted("save", item.url) || noted("save", url)) return { why: t("skipped with Alt or the browser menu") };
  if (noted("form", url)) return { why: t("form submission") };
  const hosts = [item.url, url].map((u) => parsed(u)?.hostname ?? "");
  if (hosts.some((h) => s.excluded.some((site) => h === site || h.endsWith(`.${site}`)))) return { why: t("excluded site") };
  if (/^(text\/html|application\/xhtml|multipart\/related)/i.test(item.mime ?? "")) return { silent: true };
  const size = sizeOf(item);
  if (size && size < s.minMb * MB) return { why: t("below the minimum size of {size}", { size: `${s.minMb} MB` }) };
  return null;
}

const sizeOf = (item) => [item.totalBytes, item.fileSize].find((n) => n > 0);

// Repeated clicks on the same link share one decision.
const recent = new Map();

async function offer(item) {
  const last = item.finalUrl || item.url;
  const url = noted("form", item.url) ? last : item.url;
  const leave = await reasonToLeave(item, url);
  if (leave) return leave;
  const before = recent.get(url);
  if (before) return before;
  const answer = (async () => {
    const reply = await ask({
      type: "add",
      held: true,
      url,
      finalUrl: last,
      name: baseName(item.filename),
      referrer: item.referrer,
      cookie: await cookies(url, item.cookieStoreId),
      userAgent: navigator.userAgent,
      size: sizeOf(item),
    });
    if (reply.ok) return { taken: true, id: reply.id, why: reply.continued ? t("resumed an earlier download") : undefined };
    return { why: reply.unreachable ? t("{name} is not available", { name: NAME }) : reply.error, failed: true };
  })();
  recent.set(url, answer);
  answer.then((a) => setTimeout(() => recent.delete(url), a.taken ? 5000 : 0));
  return answer;
}

async function decide(item) {
  await restored;
  return offer(item).catch((e) => ({ why: String(e), failed: true }));
}

function report(item, { taken, why, silent, failed }) {
  if (silent) return;
  log(item, !!taken, why);
  if (taken || failed) badge(!!taken);
}

const giveUp = async (id) => {
  await chrome.downloads.cancel(id).catch(() => {});
  await chrome.downloads.erase({ id }).catch(() => {});
};

// Chromium asks for the file name before it completes a download. The download is held at this point.
async function hold(item, suggest) {
  await restored;
  held.push(item.id);
  await keep();
  await chrome.downloads.pause(item.id).catch(() => {});
  const decision = await decide(item);
  const { taken } = decision;
  report(item, decision);
  if (taken) await giveUp(item.id);
  else await chrome.downloads.resume(item.id).catch(() => {});
  held = held.filter((id) => id !== item.id);
  await keep();
  if (!taken) suggest();
}

// Firefox reports the size later, or never.
async function withSize(created) {
  let item = created;
  for (let i = 0; i < 10 && item && item.state === "in_progress" && !sizeOf(item); i++) {
    await new Promise((done) => setTimeout(done, 50));
    [item] = await chrome.downloads.search({ id: created.id });
  }
  return item;
}

const ours = (item) => item.byExtensionId === chrome.runtime.id;

if (chrome.downloads.onDeterminingFilename) {
  chrome.downloads.onDeterminingFilename.addListener((item, suggest) => {
    if (ours(item)) return false;
    hold(item, suggest);
    return true;
  });
} else {
  // Firefox can report the request of a download after the download, and `remember` must have seen it.
  const answers = new Map();
  chrome.webRequest.onHeadersReceived.addListener(
    ({ url, timeStamp }) => {
      answers.delete(bare(url));
      answers.set(bare(url), timeStamp);
      if (answers.size > 100) answers.delete(answers.keys().next().value);
    },
    { urls: ["http://*/*", "https://*/*"], types: ["main_frame", "sub_frame", "other"] }
  );
  const answered = async ({ url, startTime }) => {
    const since = Date.parse(startTime) - 2000;
    for (let i = 0; i < 60 && !(answers.get(bare(url)) >= since); i++) await new Promise((done) => setTimeout(done, 25));
  };
  const first = async (created) => {
    await answered(created);
    const item = await withSize(created);
    return !item || item.state === "complete" ? null : decide(item);
  };
  // A second click on a link must not overtake the first, whose file has the right name.
  const deciding = new Map();
  chrome.downloads.onCreated.addListener(async (created) => {
    if (ours(created)) return;
    const { id, url } = created;
    if (!deciding.has(url)) deciding.set(url, first(created).finally(() => deciding.delete(url)));
    const decision = await deciding.get(url);
    if (!decision) return;
    const [item = created] = await chrome.downloads.search({ id });
    if (!decision.taken) return report(item, decision);
    await chrome.downloads.cancel(id).catch(() => {});
    const [now] = await chrome.downloads.search({ id });
    if (now?.state === "complete" && (await ask({ type: "drop", id: decision.id })).ok) {
      return report(item, { why: "already completed by the browser" });
    }
    report(item, decision);
    await chrome.downloads.erase({ id }).catch(() => {});
  });
}

chrome.webRequest.onBeforeRequest.addListener(
  (request) => {
    if (request.method === "POST") remember("form", [request.url]);
  },
  { urls: ["http://*/*", "https://*/*"], types: ["main_frame", "sub_frame"] }
);

const install = () =>
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({ id: "download", title: t("Download with {name}", { name: NAME }), contexts: ["link", "image", "video", "audio"] });
    chrome.contextMenus.create({ id: "selected", title: t("List the selected links with {name}", { name: NAME }), contexts: ["selection"], documentUrlPatterns: ["http://*/*", "https://*/*"] });
    chrome.contextMenus.create({ id: "links", title: t("List the links on this page with {name}", { name: NAME }), contexts: ["page", "frame"], documentUrlPatterns: ["http://*/*", "https://*/*"] });
    chrome.contextMenus.create({ id: "images", title: t("List the images on this page with {name}", { name: NAME }), contexts: ["page", "frame", "image"], documentUrlPatterns: ["http://*/*", "https://*/*"] });
    chrome.contextMenus.create({ id: "page", title: t("Find videos on this page with {name}", { name: NAME }), contexts: ["page", "frame", "video"], documentUrlPatterns: ["http://*/*", "https://*/*"] });
  });
const begin = async () => {
  await texts.ready;
  install();
  const { look } = await chrome.storage.local.get("look");
  if (!look) await texts.choose() && install();
  const { stores } = await ask({ type: "hello" });
  if (chrome.runtime.id === OWN_ID) makeWay(stores ?? []);
  else chrome.runtime.sendMessage(OWN_ID, { arrived: true }).catch(() => {});
};

// The extension from the installation folder passes its settings on to the one from the store and removes itself,
// because two of them would take every download twice.
async function makeWay(stores) {
  const settings = await chrome.storage.sync.get(null);
  for (const id of stores) {
    const reply = await chrome.runtime.sendMessage(id, { settings }).catch(() => null);
    if (reply?.ok) return chrome.management.uninstallSelf();
  }
}

async function adopt(settings) {
  if (!Object.keys(await chrome.storage.sync.get(null)).length) await chrome.storage.sync.set(settings);
  return { ok: true };
}

chrome.runtime.onMessageExternal?.addListener((message, sender, reply) => {
  if (chrome.runtime.id === OWN_ID) {
    if (message.arrived) begin();
    return false;
  }
  if (sender.id !== OWN_ID || !message.settings) return false;
  adopt(message.settings).then(reply);
  return true;
});
chrome.runtime.onInstalled.addListener(begin);
chrome.runtime.onStartup.addListener(begin);

async function storeOf(tab) {
  if (tab?.cookieStoreId) return tab.cookieStoreId;
  const stores = await chrome.cookies.getAllCookieStores();
  return stores.find((s) => s.tabIds.includes(tab?.id))?.id;
}

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  remember("save", []);
  if (info.menuItemId === "links" || info.menuItemId === "selected") return badge((await showLinks(tab, { selected: info.menuItemId === "selected" })).ok);
  if (info.menuItemId === "images") return badge((await showLinks(tab, { images: true })).ok);
  if (info.menuItemId === "page") return badge((await showVideo(info.pageUrl, tab)).ok);
  const url = info.linkUrl || info.srcUrl || "";
  if (/^blob:/i.test(url) && info.pageUrl) return badge((await showVideo(info.pageUrl, tab)).ok);
  const item = { url, incognito: !!tab?.incognito };
  if (!/^https?:/i.test(url)) {
    badge(false);
    return log(item, false, "unsupported address");
  }
  const reply = await ask({
    type: "add",
    url,
    referrer: referrerFor(info.frameUrl || info.pageUrl || "", url),
    cookie: await cookies(url, await storeOf(tab)),
    userAgent: navigator.userAgent,
  });
  badge(reply.ok);
  log(item, reply.ok, reply.unreachable ? t("{name} is not available", { name: NAME }) : reply.error);
  if (!reply.ok && !item.incognito) chrome.downloads.download({ url }).catch(() => {});
});

// Runs in the page. Returns the links, or only those in the selection.
function linksHere(selected) {
  const selection = getSelection();
  const wanted = (element) => !selected || selection.containsNode(element, true);
  const words = (text) => (text ?? "").replace(/\s+/g, " ").trim().slice(0, 120);
  const links = [...document.querySelectorAll("a[href], area[href]")].filter(wanted).map((a) => [a.href, words(a.innerText || a.title || a.getAttribute("aria-label") || a.alt)]);
  const media = [...document.querySelectorAll("img, video, audio, source[src]")].filter(wanted).map((m) => [m.currentSrc || m.src, words(m.alt || m.title)]);
  return [...links, ...media];
}

// Runs in the page. Returns the images in their largest size, without icons.
function imagesHere() {
  const SMALLEST = 100;
  const words = (text) => (text ?? "").replace(/\s+/g, " ").trim().slice(0, 120);
  const whole = (url) => {
    try {
      return new URL(url, document.baseURI).href;
    } catch {
      return "";
    }
  };
  const isImage = (url) => /\.(jpe?g|png|webp|gif|avif|bmp|tiff?|jxl|heic|svg)$/i.test(url.split(/[?#]/)[0]);
  const largest = (set) => {
    const all = [...(set ?? "").matchAll(/([^\s,]\S*[^\s,])(?:\s+([\d.]+)[wx])?\s*(?:,|$)/g)].map((m) => [m[1], Number(m[2] ?? 1)]);
    return all.sort((a, b) => b[1] - a[1])[0]?.[0];
  };
  const found = [];
  for (const image of document.images) {
    const box = image.getBoundingClientRect();
    const [width, height] = [image.naturalWidth || box.width, image.naturalHeight || box.height];
    const link = image.closest("a[href]")?.href ?? "";
    const sets = [image, ...(image.closest("picture")?.querySelectorAll("source") ?? [])].flatMap((e) => [e.srcset, e.dataset.srcset, e.dataset.lazySrcset]);
    const late = ["full", "fullSrc", "original", "origFile", "largeFile", "zoomImage", "src", "lazySrc"].map((name) => image.dataset[name]).find((v) => v && /[/.]/.test(v));
    // Before such an image is loaded, a tiny one takes its place.
    if (!late && image.complete && width && Math.max(width, height) < SMALLEST) continue;
    const better = isImage(link) ? link : (sets.map(largest).find(Boolean) ?? late);
    const url = whole(better ?? (image.currentSrc || image.src));
    const size = !better && image.naturalWidth ? `${image.naturalWidth} × ${image.naturalHeight}` : "";
    found.push([url, [words(image.alt), size].filter(Boolean).join(" · ")]);
  }
  for (const link of document.querySelectorAll("a[href]")) if (isImage(link.href)) found.push([link.href, words(link.innerText || link.title)]);
  for (const element of document.querySelectorAll('[style*="background"]')) {
    const box = element.getBoundingClientRect();
    const url = getComputedStyle(element).backgroundImage.match(/url\("([^"]+)"\)/)?.[1];
    if (url && Math.max(box.width, box.height) >= SMALLEST) found.push([url, words(element.title)]);
  }
  return found;
}

// The host accepts messages of up to 1 MB.
const LONGEST_LIST = 900_000;

async function showLinks(tab, { selected = false, images = false } = {}) {
  const url = bare(tab?.url ?? "");
  if (!/^https?:/i.test(url)) return { ok: false, error: "unsupported address" };
  const frames = await chrome.scripting.executeScript({ target: { tabId: tab.id, allFrames: true }, ...(images ? { func: imagesHere } : { func: linksHere, args: [selected] }) }).catch(() => []);
  const links = new Map();
  let long = 0;
  for (const [address, text] of frames.flatMap((f) => f.result ?? [])) {
    if (!/^(https?|ftp|magnet):/i.test(address ?? "") || address.length > 4000) continue;
    const link = /^magnet:/i.test(address) ? address : bare(address);
    if (links.get(link)) continue;
    long += (link.length + text.length) * 2 + 24;
    if (long > LONGEST_LIST) break;
    links.set(link, text);
  }
  if (!links.size) return { ok: false, error: images ? "no images" : "no links" };
  const page = { url, title: tab.title, cookie: await cookies(url, await storeOf(tab)), userAgent: navigator.userAgent };
  return ask({ type: "links", images, page, links: [...links].map(([url, text]) => ({ url, text })) });
}

const STREAM = /^(application|audio)\/(vnd\.apple\.mpegurl|x-mpegurl|mpegurl|dash\+xml)/i;
const MOST_FOUND = 8;
// Media files and streams loaded by each tab.
const found = new Map();
const foundBefore = chrome.storage.session.get({ found: [] }).then((saved) => {
  for (const [tab, list] of saved.found) if (!found.has(tab)) found.set(tab, list);
});
const keepFound = () => chrome.storage.session.set({ found: [...found] });

chrome.webRequest.onHeadersReceived.addListener(
  (response) => {
    if (response.tabId < 0) return;
    if (response.type === "main_frame") {
      if (found.delete(response.tabId)) keepFound();
      return;
    }
    const header = (name) => response.responseHeaders?.find((h) => h.name.toLowerCase() === name)?.value ?? "";
    const type = header("content-type");
    const url = parsed(response.url);
    if (!url || response.statusCode >= 300) return;
    const stream = STREAM.test(type) || /\.(m3u8|mpd)$/i.test(url.pathname);
    const size = Number(/\/(\d+)$/.exec(header("content-range"))?.[1] ?? header("content-length")) || 0;
    const file = /^(video|audio)\//i.test(type) && response.type === "media" && !/mp2t/i.test(type) && size >= MB;
    if (stream || file) noteFound(response.tabId, { url: response.url, stream, size, name: url.pathname.split("/").pop() || url.hostname, frame: response.frameId, at: Date.now() });
  },
  { urls: ["http://*/*", "https://*/*"], types: ["main_frame", "media", "xmlhttprequest", "other"] },
  ["responseHeaders"]
);

async function noteFound(tab, one) {
  await foundBefore;
  const list = found.get(tab) ?? [];
  if (list.some((f) => f.url === one.url)) return;
  found.set(tab, [...list, one].slice(0, MOST_FOUND));
  await keepFound();
}

chrome.tabs.onUpdated.addListener(async (tab, { url }) => {
  if (!url) return;
  await foundBefore;
  const list = found.get(tab) ?? [];
  const recent = list.filter((f) => f.at > Date.now() - 3000);
  if (recent.length === list.length) return;
  found.set(tab, recent);
  await keepFound();
});
chrome.tabs.onRemoved.addListener((tab) => found.delete(tab) && keepFound());

async function showVideo(url, tab, referrer = "") {
  if (!/^https?:/i.test(url ?? "") || isLeftOut(url)) return { ok: false, error: "unsupported address" };
  return ask({ type: "video", url, title: tab?.title, referrer, cookie: await cookies(url, await storeOf(tab)), userAgent: navigator.userAgent });
}

async function openList(sender, at) {
  const list = parsed(at)?.origin === parsed(sender.url)?.origin && SITES.listOf(at);
  const reply = list ? await showVideo(list, sender.tab) : { ok: false, error: "no playlist" };
  badge(reply.ok);
  return reply;
}

async function takeFound(tab, url) {
  await foundBefore;
  const one = found.get(tab.id)?.find((f) => f.url === url);
  if (!one) return { ok: false, error: "no longer available" };
  const referrer = referrerFor(tab.url ?? "", url);
  if (one.stream) return showVideo(url, tab, referrer);
  return ask({ type: "add", url, referrer, cookie: await cookies(url, await storeOf(tab)), userAgent: navigator.userAgent });
}

// Sites change the URL without loading a page. The URL reported by the page is only accepted for the same
// origin.
function addressNow(sender, at) {
  const [known, said] = [parsed(sender.url), parsed(at)];
  if (!known || !/^https?:$/.test(known.protocol)) return bare(sender.tab.url);
  const url = bare(said?.origin === known.origin ? said.href : known.href);
  return SITES.addressOf(url);
}

// Possible sources of a video, the most likely one first.
async function sourcesFor(sender, { at, src, since }) {
  await foundBefore;
  const { tab, frameId } = sender;
  const frame = addressNow(sender, at);
  const page = { kind: "page", url: frame, referrer: frameId ? referrerFor(tab.url ?? "", frame) : "" };
  if (SITES.hasOnlyPage(frame)) return [page];
  const all = (found.get(tab.id) ?? []).filter((f) => f.frame === undefined || f.frame === frameId);
  const isNear = (f) => since && f.at > since - 8000 && f.at < since + 15_000;
  const near = all.filter(isNear);
  const order = [...near, ...all.filter((f) => !isNear(f)).reverse()];
  const known = (f) => ({ kind: f.stream ? "stream" : "file", url: f.url, name: f.name, size: f.size, referrer: referrerFor(frame, f.url) });
  const list = [...order.filter((f) => f.stream), ...order.filter((f) => !f.stream)].map(known);
  const own = list.find((f) => f.url === src) ?? (src && { kind: "file", url: src, name: parsed(src)?.pathname.split("/").pop(), referrer: referrerFor(frame, src), foreign: parsed(src)?.origin !== parsed(frame)?.origin });
  return [...(own ? [own] : []), ...list.filter((f) => f !== own), page];
}

async function offerOf(sender, { url, referrer, foreign, kind }) {
  const { title, known } = kind === "page" ? await SITES.knownOnPage(sender, url) : {};
  return {
    url,
    referrer,
    title: title ?? (await chrome.tabs.get(sender.tab.id).catch(() => sender.tab)).title,
    known,
    cookie: foreign ? "" : await cookies(url, await storeOf(sender.tab)),
    userAgent: navigator.userAgent,
  };
}

// Serves the video button of a page. The page only sends numbers and choices, never URLs to download.
async function prepare(sender, asked) {
  if (!sender.tab || sender.tab.incognito) return;
  const [first] = await sourcesFor(sender, asked);
  if (asked.near || first.kind === "stream") ask({ type: "look", ...(await offerOf(sender, first)), prepare: !asked.near });
}

chrome.runtime.onConnect.addListener((port) => {
  const { sender } = port;
  if (port.name !== "video" || !sender?.tab) return;
  let open = true;
  let sources = [];
  let source = 0;
  let looked = null;
  let folders = [];
  let folder = 0;
  let turn = 0;
  port.onDisconnect.addListener(() => (open = false));
  const tell = (message) => open && port.postMessage({ ...message, source, sources: sources.map(({ kind, name, size }) => ({ kind, name, size })) });

  async function look(asked) {
    const mine = ++turn;
    looked = null;
    if (asked.source === undefined || !sources[asked.source]) sources = await sourcesFor(sender, asked);
    if (mine !== turn) return;
    const first = sources[asked.source] ? asked.source : 0;
    let problem;
    for (let i = first; open && i < Math.min(sources.length, asked.source === undefined ? 4 : first + 1); i++) {
      source = i;
      const reply = await ask({ type: "look", ...(await offerOf(sender, sources[i])) });
      if (mine !== turn) return;
      if (reply.ok) {
        looked = reply.found;
        const { last } = await chrome.storage.local.get({ last: null });
        if (mine !== turn) return;
        await useFolders(reply.folders ?? []);
        return tell({ found: reply.found, last, ...shownFolders() });
      }
      problem ??= { at: i, reply };
      if (reply.unreachable || /DRM/.test(reply.error)) break;
    }
    source = problem?.at ?? 0;
    tell(problem?.reply ?? { error: "no media found" });
  }

  const site = parsed(sender.tab.url)?.hostname ?? "";
  async function useFolders(all) {
    folders = all;
    const { places } = await chrome.storage.session.get({ places: {} });
    const last = places[site];
    if (last && !folders.some((f) => f.dir === last)) folders.push({ dir: last });
    folder = last ? folders.findIndex((f) => f.dir === last) : 0;
  }
  const short = (dir) => {
    const parts = dir.split(/[\\/]/).filter(Boolean);
    return parts.length > 2 ? `${parts[0]}\\…\\${parts.at(-1)}` : parts.join("\\");
  };
  const shownFolders = () => ({ folders: folders.map(({ name, dir }) => (name ? `${name} (${short(dir)})` : short(dir))), folder });

  async function pickFolder() {
    const reply = await ask({ type: "folder", start: folders[folder]?.dir });
    const dir = reply.folders?.[0]?.dir;
    if (dir) {
      folder = folders.findIndex((f) => f.dir === dir);
      if (folder < 0) folder = folders.push({ dir }) - 1;
    }
    tell(shownFolders());
  }

  // The page names a chapter by its number.
  function partOf(part) {
    const chapters = looked.chapters ?? [];
    if (part?.each) return { chapters };
    const { start, end } = chapters[part?.chapter] ?? part ?? {};
    return Number.isFinite(start) && Number.isFinite(end) ? { part: [start, end] } : {};
  }

  async function take({ height, codec, name, folder: chosen, part: wanted, ...wish }) {
    const { part, chapters } = partOf(wanted);
    const dir = chosen > 0 ? folders[chosen]?.dir : undefined;
    const place = { dir, name: name && name !== looked.title ? String(name) : undefined };
    const reply = await ask({ type: "take", page: await offerOf(sender, { ...sources[source], kind: undefined, url: looked.url }), wish: { ...wish, part, title: looked.title }, place, chapters: chapters?.map((c, i) => ({ ...c, title: c.title || t("Chapter {}").replace("{}", i + 1) })) });
    if (!reply.ok) return tell(reply);
    if (site && !sender.tab.incognito) {
      const { places } = await chrome.storage.session.get({ places: {} });
      chrome.storage.session.set({ places: { ...places, [site]: dir } });
    }
    chrome.storage.local.set({ last: { kind: wish.kind, ext: wish.ext, height, codec } });
    badge(true);
    tell({ taken: true });
  }

  port.onMessage.addListener(async (message) => {
    if (message.look) look(message.look);
    else if (message.take && looked) take(message.take);
    else if (message.folder) pickFolder();
    else if (message.open && sources[source]) {
      const { url, referrer } = sources[source];
      badge((await showVideo(url, sender.tab, referrer)).ok);
    } else if (message.never) {
      const site = parsed(sender.url)?.hostname.replace(/^www\./, "");
      const { noButton } = await chrome.storage.sync.get({ noButton: [] });
      if (site) chrome.storage.sync.set({ noButton: [...new Set([...noButton, site])] });
    }
  });
});

chrome.runtime.onMessage.addListener((message, sender, reply) => {
  if (message.version) {
    reply({ version: VERSION });
    return false;
  }
  if (message.dress) {
    checkLook();
    return false;
  }
  if (message.prepare) {
    checkLook();
    prepare(sender, message.prepare).catch(() => {});
    return false;
  }
  if (message.save) {
    remember("save", message.save);
    return false;
  }
  if (message.list) {
    openList(sender, message.list).then(reply);
    return true;
  }
  if (message.video && sender.url?.startsWith(chrome.runtime.getURL(""))) {
    const { tab, look, take, links, images } = message.video;
    if (isLeftOut(tab.url)) reply(null);
    else if (look) showVideo(tab.url, tab).then(reply);
    else if (links || images) showLinks(tab, { images }).then(reply);
    else if (take) takeFound(tab, take).then(reply);
    else foundBefore.then(() => reply(found.get(tab.id) ?? []));
    return true;
  }
  if (message.ask && sender.url?.startsWith(chrome.runtime.getURL(""))) {
    ask({ type: message.ask }).then(reply);
    return true;
  }
  return false;
});
