// Toolbar popup: status, downloads, videos of the page and settings.

const $ = (id) => document.getElementById(id);
const DEFAULTS = { enabled: true, minMb: 1, excluded: [], videoButton: true, noButton: [] };
const NAME = chrome.runtime.getManifest().short_name;
$("name").textContent = NAME;

const make = (tag, className, text) => Object.assign(document.createElement(tag), { className, textContent: text });

function size(bytes) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  for (; bytes >= 1024 && i < units.length - 1; i++) bytes /= 1024;
  return `${i && bytes < 100 ? bytes.toFixed(1) : Math.round(bytes)} ${units[i]}`;
}

// The texts of the page are the keys of their translations.
function translate() {
  document.documentElement.dir = texts.direction();
  document.documentElement.lang = texts.code();
  for (const element of document.querySelectorAll("[data-t]")) {
    const text = [...element.childNodes].find((node) => node.nodeType === Node.TEXT_NODE && node.data.trim()) ?? element;
    text.textContent = text.textContent.replace(text.textContent.trim(), t(element.dataset.t || text.textContent.trim()));
  }
  for (const element of document.querySelectorAll("[data-label]")) element.setAttribute("aria-label", t(element.dataset.label));
}

// Applies the appearance of the application window.
async function wear() {
  const { look } = await chrome.storage.local.get("look");
  if (!look) return;
  document.documentElement.style.colorScheme = look.dark ? "dark" : "light";
  document.documentElement.classList.toggle("glass", look.glass);
  for (const [name, color] of Object.entries(look.colors ?? {})) document.documentElement.style.setProperty(`--${name}`, color);
}
wear();

// Whether the background script has the same version as the installed files.
async function isCurrent() {
  const { version } = await fetch("manifest.json", { cache: "no-store" }).then((r) => r.json());
  const running = await chrome.runtime.sendMessage({ version: true }).catch(() => null);
  return running?.version === version;
}

const domain = (line) =>
  line.trim().toLowerCase().replace(/^[a-z]+:\/\//, "").replace(/^\*\./, "").replace(/[/:?#].*$/, "");

async function settings() {
  const s = await chrome.storage.sync.get(DEFAULTS);
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  const url = tab?.url ? new URL(tab.url) : null;
  const site = url && /^https?:$/.test(url.protocol) ? url.hostname : "";
  const covers = (entry) => site === entry || site.endsWith(`.${entry}`);
  const wasHidden = s.noButton.some(covers);
  const save = (change) => {
    Object.assign(s, change);
    show();
    return chrome.storage.sync.set(change);
  };
  function show() {
    $("enabled").checked = s.enabled;
    $("min").value = s.minMb;
    $("excluded").value = s.excluded.join("\n");
    $("site-row").hidden = !site;
    $("site-name").textContent = site;
    $("site").disabled = !s.enabled;
    $("site").checked = s.enabled && !s.excluded.some(covers);
    $("button").checked = s.videoButton;
    $("button-site-row").hidden = !s.videoButton || !wasHidden;
    $("button-site-name").textContent = site;
    $("button-site").checked = !s.noButton.some(covers);
  }
  show();
  $("enabled").onchange = (e) => save({ enabled: e.target.checked });
  $("button").onchange = (e) => save({ videoButton: e.target.checked });
  $("button-site").onchange = (e) => save({ noButton: e.target.checked ? s.noButton.filter((entry) => !covers(entry)) : [...s.noButton, site] });
  $("min").onchange = (e) => save({ minMb: Math.max(0, Number(e.target.value) || 0) });
  $("excluded").onchange = (e) => save({ excluded: [...new Set(e.target.value.split("\n").map(domain).filter(Boolean))] });
  $("site").onchange = (e) =>
    save({ excluded: e.target.checked ? s.excluded.filter((entry) => !covers(entry)) : [...s.excluded, site] });
}

const STATES = { queued: () => t("queued"), paused: () => t("paused"), failed: () => t("failed") };

async function downloads() {
  const reply = await chrome.runtime.sendMessage({ ask: "list" });
  if (!reply?.ok) return false;
  $("running").hidden = !reply.downloads.length;
  $("running").replaceChildren(
    ...reply.downloads.slice(0, 5).map((d) => {
      const one = make("div", `one ${d.state}`, "");
      const bar = document.createElement("progress");
      bar.setAttribute("aria-label", d.name);
      if (d.total) bar.value = d.done / d.total;
      else if (d.state !== "running") bar.value = 0;
      const parts = [d.state === "running" ? `${size(d.speed)}/s` : STATES[d.state](), d.total ? t("{done} of {total}", { done: size(d.done), total: size(d.total) }) : size(d.done)];
      one.append(make("span", "name", d.name), bar, make("span", "detail", parts.join(" · ")));
      return one;
    })
  );
  return true;
}

async function connection() {
  const reply = await chrome.runtime.sendMessage({ ask: "hello" });
  $("state").className = reply?.ok ? "good" : "bad";
  $("state").textContent = reply?.ok ? (reply.running ? t("Connected") : t("Ready")) : t("Not connected");
  if (!reply?.ok) {
    $("state").title = reply?.error ?? "";
    $("running").hidden = false;
    $("running").textContent = t("{name} is not installed or not set up for this browser. Downloads stay in the browser.", { name: NAME });
    return;
  }
  const again = async () => (await downloads()) && setTimeout(again, 1000);
  again();
}

async function videos() {
  const [active] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!/^https?:/i.test(active?.url ?? "")) return;
  const tab = { id: active.id, url: active.url, cookieStoreId: active.cookieStoreId };
  const go = async (what) => {
    const reply = await chrome.runtime.sendMessage({ video: { tab, ...what } });
    if (reply?.ok) return window.close();
    $("video-error").hidden = false;
    $("video-error").textContent = t("Failed: {error}.", { error: reply?.error ?? t("no response") });
  };
  const found = await chrome.runtime.sendMessage({ video: { tab } });
  if (!found) return;
  $("videos").hidden = false;
  $("look").onclick = () => go({ look: true });
  $("links").onclick = () => go({ links: true });
  $("images").onclick = () => go({ images: true });
  $("found").replaceChildren(
    ...found.map((f) => {
      const li = make("li", "", "");
      const what = make("span", "what", "");
      what.append(make("span", "name", f.name), make("span", "detail", f.stream ? t("Stream") : t("File, {size}", { size: size(f.size) })));
      const button = make("button", "", f.stream ? t("Select") : t("Download"));
      button.setAttribute("aria-label", `${button.textContent}: ${f.name}`);
      button.onclick = () => go({ take: f.url });
      li.append(what, button);
      return li;
    })
  );
}

async function decisions() {
  const { log } = await chrome.storage.local.get({ log: [] });
  $("log").replaceChildren(
    ...log.map((d) => {
      const li = make("li", d.taken ? "taken" : "", "");
      li.title = `${d.site}, ${new Date(d.at).toLocaleString()}`;
      li.append(make("span", "name", d.name), make("span", "detail", d.taken ? `${t("Sent to {name}", { name: NAME })}${d.why ? `: ${d.why}` : ""}` : t("Not captured: {why}", { why: d.why })));
      return li;
    })
  );
  if (!log.length) $("log").append(make("li", "detail", t("No activity yet.")));
}

isCurrent().then(async (current) => {
  if (!current) {
    const { renewed } = await chrome.storage.local.get({ renewed: 0 });
    if (Date.now() - renewed > 60_000) {
      await chrome.storage.local.set({ renewed: Date.now() });
      return chrome.runtime.reload();
    }
  }
  await texts.ready;
  translate();
  settings();
  videos();
  decisions();
  connection();
  chrome.storage.local.onChanged.addListener((changes) => (changes.look ? wear() : decisions()));
});
