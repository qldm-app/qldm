// Starts browsers with the extension and controls them.

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";

process.stdout.on("error", () => {});

const { ProgramFiles: x64, "ProgramFiles(x86)": x86, LOCALAPPDATA: user } = process.env;
export const WINDOWS = process.platform === "win32";
export const MAC = process.platform === "darwin";
export const EXE = WINDOWS ? ".exe" : "";
const LINUX_PLACES = {
  chrome: ["/opt/google/chrome/chrome"],
  edge: ["/opt/microsoft/msedge/msedge"],
  brave: ["/opt/brave.com/brave/brave"],
  firefox: [process.env.FIREFOX, "/usr/lib/firefox/firefox", "/opt/firefox/firefox"],
};
const MAC_PLACES = {
  chrome: ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"],
  edge: ["/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"],
  brave: ["/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"],
  firefox: [process.env.FIREFOX, "/Applications/Firefox.app/Contents/MacOS/firefox"],
};
/// Folders of the browsers in the home folder, where they look for the native messaging host
const SUPPORT = "Library/Application Support";
const HOSTS = MAC
  ? { "Google Chrome": `${SUPPORT}/Google/Chrome`, "Microsoft Edge": `${SUPPORT}/Microsoft Edge`, "Brave Browser": `${SUPPORT}/BraveSoftware/Brave-Browser` }
  : { chrome: ".config/google-chrome", msedge: ".config/microsoft-edge", brave: ".config/BraveSoftware/Brave-Browser" };
export const PROFILES = [...Object.values(HOSTS), MAC ? `${SUPPORT}/Mozilla` : ".mozilla"];
const WINDOWS_PLACES = {
  chrome: [x64, x86, user].map((p) => `${p}\\Google\\Chrome\\Application\\chrome.exe`),
  edge: [x86, x64].map((p) => `${p}\\Microsoft\\Edge\\Application\\msedge.exe`),
  brave: [x64, user].map((p) => `${p}\\BraveSoftware\\Brave-Browser\\Application\\brave.exe`),
  firefox: [process.env.FIREFOX, `${x64}\\Mozilla Firefox\\firefox.exe`],
};

export const installed = () =>
  Object.entries(WINDOWS ? WINDOWS_PLACES : MAC ? MAC_PLACES : LINUX_PLACES)
    .map(([name, places]) => [name, places.find((p) => p && existsSync(p))])
    .filter(([, path]) => path);

export const alive = (pid) => {
  try {
    return process.kill(pid, 0);
  } catch {
    return false;
  }
};

// Restores the registration of an installed application after the tests. On Linux and macOS the tests have a home folder of their own.
export function keepRegistration() {
  if (!WINDOWS) return () => {};
  const names = ["Google\\Chrome", "Microsoft\\Edge", "BraveSoftware\\Brave-Browser", "Chromium", "Mozilla"];
  const values = names.map((n) => [`HKCU\\Software\\${n}\\NativeMessagingHosts\\qldm.host`, ["/ve"]]);
  values.push(["HKCU\\Software\\Classes\\AppUserModelId\\QLDM.Desktop", ["/v", "IconUri"]]);
  // The offers of the extension in the stores
  const root = new URL("../../", import.meta.url);
  const stores = /STORES: Stores = Stores \{([^}]*)\}/.exec(readFileSync(new URL("crates/host/src/stores.rs", root), "utf8"))[1];
  for (const [, id] of stores.matchAll(/"([a-p]{32})"/g))
    for (const n of names.slice(0, 2)) values.push([`HKCU\\Software\\${n}\\Extensions\\${id}`, ["/v", "update_url"]]);
  const reg = (...args) => spawnSync("reg", args, { encoding: "utf8" });
  const now = ([key, value]) => /REG_\w+\s+(.*\S)/.exec(reg("query", key, ...value).stdout)?.[1];
  const isTest = (path) => /\\target\\test-files\\/i.test(path ?? "");
  const note = join(fileURLToPath(root), "target", "registration.json");
  const { run, before: noted } = existsSync(note) ? JSON.parse(readFileSync(note, "utf8")) : { before: [] };
  if (run && alive(run)) {
    console.error(`Another test run (process ${run}) is still going on. Try again when it has ended.`);
    process.exit(3);
  }
  rmSync(note, { force: true });
  // After an interrupted run the values can be those of the test or missing.
  const before = values.map((v, i) => (isTest(now(v)) ? noted[i] : (now(v) ?? noted[i])) ?? null);
  writeFileSync(note, JSON.stringify({ run: process.pid, before }), { flag: "wx" });
  return () => {
    values.forEach((v, i) => {
      const [key, value] = v;
      if (before[i]) reg("add", key, ...value, "/d", before[i], "/f");
      else if (isTest(now(v))) reg("delete", key, "/f");
      // QLDM was installed while the tests were running.
      if (key.endsWith("QLDM.Desktop") && !now(v) && now(["HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\QLDM", ["/v", "UninstallString"]])) {
        reg("add", key, "/v", "DisplayName", "/d", "QLDM", "/f");
        reg("add", key, ...value, "/d", join(user, "QLDM", "icon.png"), "/f");
      }
    });
    rmSync(note);
  };
}

/// Shows a failure on the page of the GitHub Actions run.
export function report(title, text = "") {
  if (!process.env.GITHUB_ACTIONS) return;
  const plain = (t) => t.replace(/%/g, "%25").replace(/\r/g, "%0D").replace(/\n/g, "%0A");
  console.log(`::error title=${plain(title).replace(/:/g, "%3A").replace(/,/g, "%2C")}::${plain(text.slice(0, 20_000)) || "failed"}`);
}

export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

export async function until(what, check, ms = 20_000) {
  const end = Date.now() + ms;
  for (;;) {
    const value = await check();
    if (value) return value;
    if (Date.now() > end) throw new Error(`waited too long for: ${what}`);
    await sleep(50);
  }
}

export function talk(send) {
  const waiting = new Map();
  const events = [];
  let last = 0;
  let over = false;
  return {
    events,
    heard(text) {
      const m = JSON.parse(text);
      if (m.id === undefined || m.id === null) return events.forEach((e) => e(m));
      const { done, failed, method } = waiting.get(m.id) ?? {};
      waiting.delete(m.id);
      if (m.error) failed?.(new Error(`${method}: ${typeof m.error === "string" ? `${m.error}: ${m.message}` : m.error.message}`));
      else done?.(m.result);
    },
    lost(why = "") {
      over = `the connection was closed. ${why}`;
      for (const { failed } of waiting.values()) failed(new Error(over));
      waiting.clear();
    },
    ask(method, params = {}, more = {}) {
      if (over) return Promise.reject(new Error(over));
      const id = ++last;
      send(JSON.stringify({ id, method, params, ...more }));
      return new Promise((done, failed) => {
        waiting.set(id, { done, failed, method });
        setTimeout(() => waiting.delete(id) && failed(new Error(`no answer to ${method}`)), 90_000).unref();
      });
    },
  };
}

// Browsers leave files in the temporary folder. This one is deleted after the test.
function withOwnTemp(env, dir) {
  if (!WINDOWS) return env;
  const temp = join(dir, "temp");
  mkdirSync(temp, { recursive: true });
  return { ...env, TEMP: temp, TMP: temp };
}

const ended = (child) => new Promise((done) => (child.exitCode === null ? child.once("exit", done) : done()));

// Chromium-based browsers, controlled through the DevTools protocol.
export async function chromium(path, { dir, extension, env, shown }) {
  const profile = join(dir, "profile");
  const downloads = join(dir, "downloads");
  mkdirSync(join(profile, "Default"), { recursive: true });
  mkdirSync(downloads);
  const preferences = { download: { default_directory: downloads, prompt_for_download: false }, safebrowsing: { enabled: false } };
  writeFileSync(join(profile, "Default", "Preferences"), JSON.stringify(preferences));
  // With another profile folder, the browser looks for the native messaging host there.
  if (!WINDOWS) symlinkSync(join(env.HOME, HOSTS[basename(path)], "NativeMessagingHosts"), join(profile, "NativeMessagingHosts"));
  const args = [
    ...(process.env.CHROMIUM_FLAGS?.split(" ") ?? []),
    `--user-data-dir=${profile}`,
    "--remote-debugging-pipe",
    "--enable-unsafe-extension-debugging",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-sync",
    "--disable-background-networking",
    // The password store of the desktop may ask the user for a password.
    ...(WINDOWS ? [] : MAC ? ["--use-mock-keychain"] : ["--password-store=basic"]),
    ...(shown ? [] : ["--headless=new"]),
    "about:blank",
  ];
  const child = spawn(path, args, { env: withOwnTemp(env, dir), stdio: ["ignore", "ignore", "pipe", "pipe", "pipe"] });
  const [, , , commands, answers] = child.stdio;
  let said = "";
  child.stderr.setEncoding("utf8").on("data", (chunk) => (said = (said + chunk).slice(-2000)));
  commands.on("error", () => {});
  const { ask, heard, events, lost } = talk((text) => commands.write(`${text}\0`));
  answers.on("close", () => lost(said));
  let rest = "";
  answers.setEncoding("utf8");
  answers.on("data", (chunk) => {
    const parts = (rest + chunk).split("\0");
    rest = parts.pop();
    parts.forEach(heard);
  });
  const { id } = extension ? await ask("Extensions.loadUnpacked", { path: extension }) : {};

  const targets = async () => (await ask("Target.getTargets")).targetInfos;
  const evaluate = async (targetId, code) => {
    const { sessionId } = await ask("Target.attachToTarget", { targetId, flatten: true });
    const params = { expression: code, awaitPromise: true, returnByValue: true, userGesture: true };
    const { result, exceptionDetails } = await ask("Runtime.evaluate", params, { sessionId });
    await ask("Target.detachFromTarget", { sessionId });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
    return result.value;
  };
  const open = async (url, more = {}, ms) => {
    const { targetId } = await ask("Target.createTarget", { url, ...more });
    return loaded(targetId, url, ms);
  };
  // Opens an address of another site. No request leaves the browser: each one is answered with `html`.
  const openAs = async (url, html) => {
    const { targetId } = await ask("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await ask("Target.attachToTarget", { targetId, flatten: true });
    events.push(({ method, params, sessionId: from }) => {
      if (from !== sessionId || method !== "Fetch.requestPaused") return;
      const answer = { responseCode: params.resourceType === "Document" ? 200 : 404, responseHeaders: [{ name: "content-type", value: "text/html; charset=utf-8" }], body: Buffer.from(html).toString("base64") };
      ask("Fetch.fulfillRequest", { requestId: params.requestId, ...answer }, { sessionId }).catch(() => {});
    });
    await ask("Fetch.enable", { patterns: [{ urlPattern: "*" }] }, { sessionId });
    await ask("Page.navigate", { url }, { sessionId });
    return loaded(targetId, url);
  };
  const openOnAndroid = async (url) => {
    const { targetId } = await ask("Target.createTarget", { url: "about:blank" });
    const { sessionId } = await ask("Target.attachToTarget", { targetId, flatten: true });
    await ask("Emulation.setUserAgentOverride", { userAgent: "Mozilla/5.0 (Linux; Android 16) Chrome/140.0.0.0 Mobile Safari/537.36" }, { sessionId });
    await ask("Page.navigate", { url }, { sessionId });
    return loaded(targetId, url);
  };
  const loaded = async (targetId, url, ms) => {
    await until(`${url} to load`, async () => (await evaluate(targetId, "document.readyState + location.href").catch(() => "")).startsWith(`complete${url}`), ms);
    return {
      run: (code) => evaluate(targetId, code),
      async click(selector, { button = "left", modifiers = 0 } = {}) {
        const box = await evaluate(targetId, `(() => { const e = document.querySelector(${JSON.stringify(selector)}); e.scrollIntoView({ block: "center" }); const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()`);
        await this.clickAt(box, { button, modifiers });
      },
      async clickAt([x, y], { button = "left", modifiers = 0, only, frame } = {}) {
        if (frame) [x, y] = [x + frame.at[0], y + frame.at[1]];
        const { sessionId } = await ask("Target.attachToTarget", { targetId, flatten: true });
        for (const type of only ?? ["mousePressed", "mouseReleased"])
          await ask("Input.dispatchMouseEvent", { type, x, y, ...(type === "mouseMoved" ? {} : { button, modifiers, clickCount: 1 }) }, { sessionId });
        await ask("Target.detachFromTarget", { sessionId }).catch(() => {});
      },
      moveTo(at) {
        return this.clickAt(at, { only: ["mouseMoved"] });
      },
      picture: async () => {
        const { sessionId } = await ask("Target.attachToTarget", { targetId, flatten: true });
        const { data } = await ask("Page.captureScreenshot", {}, { sessionId });
        return Buffer.from(data, "base64");
      },
      front: () => ask("Target.activateTarget", { targetId }),
      close: () => ask("Target.closeTarget", { targetId }),
    };
  };
  const findWorker = async () => (await targets()).find((t) => t.type === "service_worker" && t.url.includes(id));
  const worker = async () => {
    const page = await open(popup);
    try {
      return await until("the extension's script", findWorker);
    } finally {
      await page.close();
    }
  };
  const popup = `chrome-extension://${id}/popup.html`;
  if (extension && !/(msedge(\.exe)?|Microsoft Edge)$/.test(path)) {
    const page = await open("chrome://extensions/");
    await page.run("chrome.developerPrivate.updateProfileConfiguration({ inDeveloperMode: true })");
    await page.close();
  }
  return {
    id,
    downloads,
    open,
    openAs,
    openOnAndroid,
    load: async (path) => (await ask("Extensions.loadUnpacked", { path })).id,
    popup,
    openPrivate: async (url) => open(url, await ask("Target.createBrowserContext")),
    async inExtension(code, ms) {
      const page = await open(popup, {}, ms);
      try {
        return await page.run(code);
      } finally {
        await page.close();
      }
    },
    async inWorker(code) {
      return evaluate((await worker()).targetId, code);
    },
    async stopWorker() {
      const worker = await findWorker();
      if (worker) await ask("Target.closeTarget", { targetId: worker.targetId });
      return !!worker;
    },
    async close() {
      ask("Browser.close").catch(() => {});
      const timer = setTimeout(() => child.kill("SIGKILL"), 10_000);
      await ended(child);
      clearTimeout(timer);
    },
  };
}

// Firefox, controlled through WebDriver BiDi.
export async function firefox(path, { dir, extension, env, shown }) {
  const profile = join(dir, "profile");
  const downloads = join(dir, "downloads");
  mkdirSync(profile, { recursive: true });
  mkdirSync(downloads);
  const { id } = JSON.parse(env.EXTENSION_MANIFEST).browser_specific_settings.gecko;
  const uuid = "11111111-2222-4333-8444-555555555555";
  const preferences = {
    "browser.download.folderList": 2,
    "browser.download.dir": downloads,
    "browser.download.useDownloadDir": true,
    "browser.download.alwaysOpenPanel": false,
    "browser.shell.checkDefaultBrowser": false,
    "datareporting.policy.dataSubmissionEnabled": false,
    "app.normandy.enabled": false,
    "extensions.webextensions.uuids": JSON.stringify({ [id]: uuid }),
  };
  const lines = Object.entries(preferences).map(([k, v]) => `user_pref(${JSON.stringify(k)}, ${JSON.stringify(v)});`);
  writeFileSync(join(profile, "user.js"), lines.join("\n"));
  const args = ["--profile", profile, "--remote-debugging-port=0", "--no-remote", ...(shown ? [] : ["--headless"])];
  const child = spawn(path, args, { env: { ...withOwnTemp(env, dir), MOZ_REMOTE_ALLOW_SYSTEM_ACCESS: "1" }, stdio: ["ignore", "ignore", "pipe"] });
  let said = "";
  child.stderr.setEncoding("utf8").on("data", (chunk) => (said += chunk));
  const address = await until("Firefox to start", () => said.match(/WebDriver BiDi listening on (ws:\S+)/)?.[1], 40_000);
  const socket = new WebSocket(`${address}/session`);
  await new Promise((done, failed) => Object.assign(socket, { onopen: done, onerror: failed }));
  const { ask, heard, lost } = talk((text) => socket.send(text));
  socket.onclose = () => lost(said.slice(-2000));
  socket.onmessage = (m) => heard(m.data);
  await ask("session.new", { capabilities: {} });
  await ask("webExtension.install", { extensionData: { type: "path", path: extension } });
  const popup = `moz-extension://${uuid}/popup.html`;
  const openAsBrowser = async (url) => {
    const [window] = (await ask("browsingContext.getTree", { "moz:scope": "chrome" })).contexts;
    const expression = `void gBrowser.addTab(${JSON.stringify(url)}, { triggeringPrincipal: Services.scriptSecurityManager.getSystemPrincipal(), inBackground: false })`;
    const known = new Set((await ask("browsingContext.getTree")).contexts.map((c) => c.context));
    const reply = await ask("script.evaluate", { expression, target: { context: window.context }, awaitPromise: false });
    if (reply.type === "exception") throw new Error(reply.exceptionDetails.text);
    return until("the extension's page", async () => (await ask("browsingContext.getTree")).contexts.find((c) => !known.has(c.context) && c.url === url)?.context, 3000);
  };
  const open = async (url) => {
    let context;
    if (url.startsWith("moz-extension:")) context = await openAsBrowser(url).catch(() => openAsBrowser(url));
    else {
      ({ context } = await ask("browsingContext.create", { type: "tab" }));
      await ask("browsingContext.navigate", { context, url, wait: "complete" });
    }
    const run = async (code) => {
      const params = { expression: `(async () => JSON.stringify(await (${code})) ?? "null")()`, target: { context }, awaitPromise: true, userActivation: true };
      const reply = await ask("script.evaluate", params);
      if (reply.type === "exception") throw new Error(reply.exceptionDetails.text);
      return JSON.parse(reply.result.value);
    };
    return {
      run,
      async click(selector, { button = "left", modifiers = 0 } = {}) {
        const at = await run(`(() => { const e = document.querySelector(${JSON.stringify(selector)}); e.scrollIntoView({ block: "center" }); const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()`);
        await this.clickAt(at, { button, modifiers });
      },
      async clickAt([x, y], { button = "left", modifiers = 0, only, frame } = {}) {
        const inside = async () => (await ask("browsingContext.getTree", { root: context })).contexts[0].children.find((c) => c.url === frame.url).context;
        const target = frame ? await inside() : context;
        [x, y] = [Math.round(x), Math.round(y)];
        const n = button === "right" ? 2 : 0;
        const pointer = [{ type: "pointerMove", x, y }, ...(only ? [] : [{ type: "pointerDown", button: n }, { type: "pointerUp", button: n }])];
        const alt = "\uE00A";
        const pause = { type: "pause" };
        const keys = modifiers ? [{ type: "keyDown", value: alt }, pause, pause, { type: "keyUp", value: alt }] : [];
        if (modifiers) pointer.unshift(pause);
        const actions = [
          { type: "pointer", id: "mouse", actions: pointer },
          { type: "key", id: "keys", actions: keys },
        ];
        await ask("input.performActions", { context: target, actions });
      },
      moveTo(at) {
        return this.clickAt(at, { only: true });
      },
      front: () => ask("browsingContext.activate", { context }),
      picture: async () => Buffer.from((await ask("browsingContext.captureScreenshot", { context })).data, "base64"),
      close: () => ask("browsingContext.close", { context }),
    };
  };
  return {
    id,
    downloads,
    open,
    popup,
    async inExtension(code, ms) {
      const page = await open(popup, {}, ms);
      try {
        return await page.run(code);
      } finally {
        await page.close();
      }
    },
    async close() {
      ask("browser.close").catch(() => {});
      const timer = setTimeout(() => child.kill("SIGKILL"), 10_000);
      await ended(child);
      clearTimeout(timer);
    },
  };
}
