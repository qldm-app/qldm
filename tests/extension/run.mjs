// End-to-end tests of the browser extension.
//
//   cargo build && node tests/extension/run.mjs [chrome|edge|brave|firefox ...] [--shown] [--only=TEXT]
//
// FIREFOX sets the path of the Firefox executable.

import { execFile, execFileSync, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { EXE, MAC, PROFILES, WINDOWS, chromium, firefox, installed, keepRegistration, report, sleep, until } from "./browsers.mjs";
import { videoSite, videoTests } from "./video.mjs";

const root = fileURLToPath(new URL("../..", import.meta.url));
const extension = join(root, "extension");
const words = process.argv.slice(2);
const flag = (name) => words.find((w) => w.startsWith(`--${name}`))?.split("=")[1] ?? words.includes(`--${name}`);
const wanted = words.filter((w) => !w.startsWith("--"));
const target = process.env.CARGO_TARGET_DIR ?? join(root, "target");
const built = join(target, process.env.PROFILE ?? "debug");

const MB = 1024 * 1024;
const FILES = Object.fromEntries(["ordinary", "once", "signed-in", "form", "form-link", "alt", "saved", "private", "menu", "menu-alone", "off", "slow", "held", "twice", "page-sized", "race", "tie", "expired"].map((n) => [n, randomBytes(3 * MB)]));
FILES.small = randomBytes(1000);
const used = new Set();
const asked = [];
let pass = 1;
let passed = 0;

const scratch = join(root, "target", "test-files", "extension");
mkdirSync(scratch, { recursive: true });
const standIn = [built, join(target, "debug")].map((d) => join(d, `stand-in${EXE}`)).find(existsSync);
execFileSync(standIn, ["films-for-pages", scratch]);
const videos = videoSite(root, scratch);

const site = createServer(async (req, res) => {
  if (await videos(req, res)) return;
  const url = new URL(req.url, "http://localhost");
  const name = url.pathname.split("/").pop().replace(/\.bin$/, "");
  asked.push({ method: req.method, name, headers: req.headers });
  const page = (html) => res.writeHead(200, { "content-type": "text/html" }).end(`<!doctype html><title>Site</title><body>${html}`);
  if (url.pathname === "/") {
    res.setHeader("set-cookie", ["sid=s3cret; HttpOnly; Path=/", "theme=dark"]);
    const links = Object.keys(FILES).map((n) => `<p><a id="${n}" href="/files/${n}.bin${n === "expired" ? `?pass=${pass}` : ""}">${n}</a></p>`);
    const forms = ["form", "form-link"].map((n) => `<form method="post" action="/send/${n}"><button id="post-${n}">${n}</button></form>`);
    return page([...links, ...forms].join(""));
  }
  if (url.pathname === "/player") return page(`<video src="/media/film.mp4" preload="auto" muted autoplay></video><script>fetch("/media/live/list.m3u8?token=1")</script>`);
  if (url.pathname === "/media/film.mp4") return res.writeHead(200, { "content-type": "video/mp4", "content-length": FILES.ordinary.length }).end(FILES.ordinary);
  if (name === "list.m3u8") return res.writeHead(200, { "content-type": "application/vnd.apple.mpegurl" }).end("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n1.ts\n#EXT-X-ENDLIST");
  if (url.pathname === "/lesson" && !req.headers["x-command-line"]) return page("Nothing to see here.");
  if (url.pathname === "/lesson") {
    const body = Buffer.from((req.headers.cookie ?? "").includes("sid=s3cret") ? JSON.stringify({ title: "The lesson", formats: [{ format_id: "1", url: `http://localhost/x`, ext: "mp4", protocol: "http", height: 720 }] }) : "ERROR: Sign in to see this");
    return res.writeHead(200, { "content-type": "text/html", "content-length": body.length, connection: "close" }).end(body);
  }
  if (url.pathname.startsWith("/send/")) {
    if (req.method !== "POST") return page("Please use the form.");
    if (name === "form-link") return res.writeHead(303, { location: "/files/form-link.bin" }).end();
  } else if (!url.pathname.startsWith("/files/")) return res.writeHead(404).end();
  if (name === "once" && used.has(name)) return page("This link has been used.");
  const over = () => name === "expired" && Number(url.searchParams.get("pass")) !== pass;
  if (over()) return res.writeHead(403).end();
  used.add(name);
  if (name === "signed-in" && !(req.headers.cookie ?? "").includes("sid=s3cret")) return page("Please sign in.");
  let body = FILES[name];
  const range = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "");
  const whole = body.length;
  const from = range ? Number(range[1]) : 0;
  const to = range?.[2] ? Math.min(Number(range[2]), whole - 1) : whole - 1;
  body = body.subarray(from, to + 1);
  const headers = {
    "content-type": "application/octet-stream",
    "content-disposition": `attachment; filename="${name}.bin"`,
    "content-length": body.length,
    ...(name === "once" ? {} : { "accept-ranges": "bytes", etag: `"${name}"` }),
    ...(range ? { "content-range": `bytes ${from}-${to}/${whole}` } : {}),
  };
  res.writeHead(range ? 206 : 200, headers);
  const pause = { slow: 60, held: 60, alt: 60, once: 20, ordinary: 40, tie: 25, expired: 60, race: 5 }[name] ?? 30;
  for (let at = 0; at < body.length && !res.destroyed; at += 64 * 1024) {
    if (over()) return res.destroy();
    const part = body.subarray(at, at + 64 * 1024);
    // The browser's own request runs until the program takes over.
    if (name === "expired" && !req.headers["sec-fetch-mode"]) passed += part.length;
    res.write(part);
    await sleep(pause);
  }
  res.end();
});

const digest = (bytes) => createHash("sha256").update(bytes).digest("hex");

/// On macOS, Firefox looks for the host in the real home folder, whatever HOME says.
const HOSTS_OF_FIREFOX = "Library/Application Support/Mozilla/NativeMessagingHosts";
function linkHosts(to) {
  const from = join(homedir(), HOSTS_OF_FIREFOX);
  if (lstatSync(from, { throwIfNoEntry: false })) throw new Error(`Firefox cannot be tested while this exists: ${from}`);
  mkdirSync(to, { recursive: true });
  mkdirSync(dirname(from), { recursive: true });
  symlinkSync(to, from);
  process.on("exit", () => unlinkSync(from));
}

async function test(browserName, path, attempt = 1) {
  const dir = join(root, "target", "test-files", "extension", `${browserName}-${process.pid}-${attempt}`);
  const programs = join(dir, "programs");
  const taken = join(dir, "taken");
  for (const d of [programs, taken]) mkdirSync(d, { recursive: true });
  for (const p of ["qldm", "qldmd", "qldm-host"]) copyFileSync(join(built, p + EXE), join(programs, p + EXE));
  copyFileSync(standIn, join(programs, `qldm-desktop${EXE}`));
  const manifest = readFileSync(join(extension, "manifest.json"), "utf8");
  const components = join(dir, "components");
  const env = { ...process.env, QLDM_DATA: join(dir, "data"), QLDM_COMPONENTS: components, EXTENSION_MANIFEST: manifest };
  if (!WINDOWS) {
    env.HOME = join(dir, "home");
    for (const v of ["XDG_CONFIG_HOME", "XDG_DATA_HOME"]) delete env[v];
    // The host is only registered for installed browsers, which are recognized by their folders.
    for (const f of PROFILES) mkdirSync(join(env.HOME, f), { recursive: true });
    if (MAC && browserName === "firefox") linkHosts(join(env.HOME, HOSTS_OF_FIREFOX));
  }
  const qldm = (...args) => execFileSync(join(programs, `qldm${EXE}`), args, { env, encoding: "utf8" });
  const start = () => (qldm("daemon", "start"), qldm("queue", "settings", "download_dir", taken), qldm("queue", "settings", "categories", "[]"));
  const list = () => JSON.parse(qldm("queue", "list", "--json"));
  execFileSync(standIn, ["install", components]);
  qldm("browser", "install");
  start();
  qldm("queue", "settings", "ask", '"never"');
  const lessons = join(dir, "Lessons");
  qldm("queue", "settings", "categories", JSON.stringify([{ name: "Lessons", dir: lessons, extensions: [] }]));
  const isFirefox = browserName === "firefox";
  const browser = await (isFirefox ? firefox : chromium)(path, { dir, extension, env, shown: flag("shown") });
  const has = (folder, name) => {
    const file = join(folder, `${name}.bin`);
    return existsSync(file) && digest(readFileSync(file)) === digest(FILES[name]);
  };
  const byProgram = (name) => until(`${name} to be downloaded by the program`, () => has(taken, name));
  const byBrowser = (name) => until(`${name} to be downloaded by the browser`, () => has(browser.downloads, name));
  const inBrowser = (name) => browser.inExtension(`chrome.downloads.search({}).then((all) => all.filter((d) => d.url.includes("/${name}")).map((d) => [d.state, d.paused]))`);
  const onlyProgram = async (name) => {
    await byProgram(name);
    await until(`${name} to leave the browser`, async () => !(await inBrowser(name)).length);
    if (readdirSync(browser.downloads).some((f) => f.startsWith(name))) throw new Error("the browser kept a file");
  };
  const onlyBrowser = async (name) => {
    await byBrowser(name);
    // The program may have tried it, and removes it when it gets something else than the file.
    await until(`${name} to leave the program`, () => !list().some((d) => d.url.includes(`/${name}`)), 5000);
    if (readdirSync(taken).some((f) => f.startsWith(name))) throw new Error("the program kept a file");
  };
  const origin = `http://localhost:${site.address().port}`;
  const click = async (selector, how) => {
    const page = await browser.open(`${origin}/`);
    await page.click(selector, how);
    return page;
  };
  const save = (settings) => browser.inExtension(`chrome.storage.sync.set(${JSON.stringify(settings)})`);
  const picture = async (name, page) => flag("pictures") && writeFileSync(join(root, "target", `${name}-${browserName}.png`), await page.picture());
  const started = () => (existsSync(join(programs, "desktop.txt")) ? readFileSync(join(programs, "desktop.txt"), "utf8") : "");
  used.clear();
  asked.length = 0;

  const tests = {
    async "the popup reaches the program"() {
      const page = await browser.open(browser.popup);
      await until("the state", async () => (await page.run(`document.getElementById("state").textContent`)) === "Connected");
      await page.close();
    },
    async "the program knows which browser it hears from"() {
      const name = { chrome: "Chrome", edge: "Edge", brave: "Brave", firefox: "Firefox" }[browserName];
      await until("the sign", () => existsSync(join(dir, "data", "browsers", `${name}.seen`)));
    },
    async "an ordinary download is taken, with the page and the browser's name"() {
      await click("#ordinary");
      await onlyProgram("ordinary");
      const agents = new Set(asked.filter((a) => a.name === "ordinary").map((a) => a.headers["user-agent"]));
      const pages = asked.filter((a) => a.name === "ordinary").map((a) => a.headers.referer);
      if (agents.size !== 1) throw new Error([...agents].join(" / "));
      if (pages.some((p) => p !== `${origin}/`)) throw new Error(pages.join(" "));
    },
    async "a link that works once stays with the browser and is not lost"() {
      await click("#once");
      await onlyBrowser("once");
    },
    async "a signed-in download is taken"() {
      await click("#signed-in");
      await onlyProgram("signed-in");
    },
    async "the answer to a form stays with the browser"() {
      await click("#post-form");
      await onlyBrowser("form");
      if (asked.some((a) => a.name === "form" && a.method === "GET")) throw new Error("the form's address was asked for without the form");
    },
    async "a form that leads to a file is taken"() {
      await click("#post-form-link");
      await onlyProgram("form-link");
    },
    async "clicking twice gives one download"() {
      const page = await click("#twice");
      await page.click("#twice");
      await onlyProgram("twice");
      await sleep(500);
      const count = list().filter((d) => d.url.includes("/twice")).length;
      if (count !== 1) throw new Error(`${count} downloads`);
    },
    async "a link that has expired is clicked again, and the old download goes on"() {
      passed = 0;
      const old = () => list().filter((d) => d.url.includes("/expired"));
      await click("#expired");
      await until("a part of it", () => old()[0]?.done > MB);
      pass++;
      await until("the failure", () => old()[0].state === "failed");
      await click("#expired");
      await onlyProgram("expired");
      if (old().length !== 1) throw new Error(`${old().length} downloads`);
      if (passed > FILES.expired.length + MB) throw new Error(`${passed} bytes were sent for ${FILES.expired.length}`);
      const { log } = await browser.inExtension(`chrome.storage.local.get("log")`);
      if (!log.some((l) => l.why === "resumed an earlier download")) throw new Error(JSON.stringify(log.slice(0, 3)));
    },
    async "a small file stays with the browser"() {
      await click("#small");
      await onlyBrowser("small");
    },
    async "a file chosen in the browser's menu stays with the browser"() {
      const page = await click("#saved", { button: "right" });
      await sleep(300);
      await page.run(`(() => { const a = document.querySelector("#saved"); a.click(); return 1; })()`);
      await onlyBrowser("saved");
    },
    async "switched off, the browser keeps everything"() {
      await save({ enabled: false });
      await click("#off");
      await onlyBrowser("off");
      await save({ enabled: true });
    },
    ...(!isFirefox && {
      async "a private window leaves no trace in the program"() {
        const page = await browser.openPrivate(`${origin}/`);
        await page.click("#private");
        await sleep(2500);
        if (list().some((d) => d.url.includes("/private"))) throw new Error("the program has it");
      },
      async "the menu entry hands over a link, and gives it to the browser if it cannot"() {
        const choose = (name) => {
          const info = { menuItemId: "download", linkUrl: `${origin}/files/${name}.bin`, pageUrl: `${origin}/some/page#part` };
          return browser.inWorker(`void chrome.contextMenus.onClicked.dispatch(${JSON.stringify(info)}, { id: 1, incognito: false })`);
        };
        await choose("menu");
        await byProgram("menu");
        const { headers } = asked.find((a) => a.name === "menu");
        if (headers.referer !== `${origin}/some/page`) throw new Error(headers.referer);
        if (!headers.cookie?.includes("sid=s3cret")) throw new Error("no cookies");
        qldm("browser", "uninstall");
        await choose("menu-alone");
        await byBrowser("menu-alone");
        qldm("browser", "install");
      },
      async "a download whose script was stopped goes on in the browser"() {
        await browser.inExtension(`chrome.storage.session.set({ held: [] })`);
        await save({ enabled: false });
        await click("#held");
        const id = await until("the download", () => browser.inExtension(`chrome.downloads.search({}).then((all) => all.find((d) => d.url.includes("/held"))?.id)`));
        await browser.inExtension(`chrome.downloads.pause(${id}).then(() => chrome.storage.session.set({ held: [${id}] }))`);
        if (!(await browser.stopWorker())) throw new Error("no script to stop");
        await browser.inExtension(`chrome.runtime.sendMessage({ ask: "hello" })`);
        await save({ enabled: true });
        await onlyBrowser("held");
      },
    }),
    ...(isFirefox && {
      async "when the browser may finish first, there is still one file"() {
        qldm("daemon", "stop");
        await click("#race");
        const copies = () => [has(browser.downloads, "race"), has(taken, "race")].filter(Boolean).length;
        await until("the file", copies);
        await sleep(1500);
        if (copies() !== 1) throw new Error(`${copies()} files`);
      },
    }),
    ...(isFirefox && {
      async "when the browser finishes just before it is told to stop, there is still one file"() {
        const inside = await browser.open(browser.popup);
        await inside.run(`chrome.runtime.getBackgroundPage().then((page) => {
          const { downloads } = page.chrome;
          const cancel = downloads.cancel.bind(downloads);
          page.realCancel = downloads.cancel;
          const late = async (id) => {
            while ((await downloads.search({ id }))[0]?.state === "in_progress") await new Promise((done) => setTimeout(done, 20));
            page.wasLate = true;
            return cancel(id);
          };
          Object.defineProperty(downloads, "cancel", { value: late, configurable: true, writable: true });
        })`);
        await click("#tie");
        await byBrowser("tie");
        await until("the late request", () => inside.run("chrome.runtime.getBackgroundPage().then((page) => page.wasLate === true)"));
        await sleep(1500);
        const copies = [has(browser.downloads, "tie"), has(taken, "tie")];
        if (copies.filter(Boolean).length !== 1) throw new Error(`browser, program: ${copies}`);
        await inside.run(`chrome.runtime.getBackgroundPage().then((page) => { Object.defineProperty(page.chrome.downloads, "cancel", { value: page.realCancel, configurable: true, writable: true }); })`);
        await inside.close();
      },
    }),
    async "what a page plays is offered, and a video goes to the window with its sign-in"() {
      const page = await browser.open(`${origin}/player`);
      const ask = (what) => browser.inExtension(`chrome.tabs.query({}).then((all) => all.find((t) => t.url?.endsWith("/player"))).then(({ id, url, cookieStoreId }) => chrome.runtime.sendMessage({ video: { tab: { id, url, cookieStoreId }, ...${JSON.stringify(what)} } }))`);
      const found = await until("both to be noticed", async () => {
        const found = await ask({});
        return found.length === 2 && found;
      });
      const [file, stream] = [found.find((f) => !f.stream), found.find((f) => f.stream)];
      if (file?.name !== "film.mp4" || file.size !== FILES.ordinary.length || !stream?.url.endsWith("list.m3u8?token=1")) throw new Error(JSON.stringify(found));
      if (!(await ask({ take: stream.url })).ok) throw new Error("the stream");
      await until("the window", () => started().includes(`--video ${stream.url}`));
      if (!(await ask({ take: file.url })).ok) throw new Error("the file");
      await until("the file", () => list().some((d) => d.url === file.url && d.state === "done"));
      if ((await ask({ take: "http://elsewhere.example/" })).ok) throw new Error("it takes what was not found");
      await page.close();
      const lesson = `${origin}/lesson`;
      const look = () => new Promise((done) => execFile(join(programs, `qldm${EXE}`), ["video", "look", lesson], { env }, (_, out, err) => done(out + err)));
      const alone = await look();
      if (!alone.includes("sign-in")) throw new Error(`without the browser: ${alone}`);
      const tab = await browser.open(lesson);
      const reply = await browser.inExtension(`chrome.tabs.query({}).then((all) => all.find((t) => t.url?.endsWith("/lesson"))).then(({ id, url, cookieStoreId }) => chrome.runtime.sendMessage({ video: { tab: { id, url, cookieStoreId }, look: true } }))`);
      if (!reply.ok) throw new Error(reply.error);
      await until("the window", () => started().includes(`--video ${lesson}`));
      if (started().includes("s3cret")) throw new Error("the cookie is on a command line");
      const signedIn = await look();
      if (!signedIn.startsWith("The lesson")) throw new Error(`the sign-in did not arrive: ${signedIn}`);
      await tab.close();
    },
    ...videoTests({ browser, origin, qldm, list, standIn, components, picture, lessons, started, appearance: join(dir, "data", "desktop.json") }),
    async "a new version over a running one takes effect by itself"() {
      const place = join(dir, "upgrade");
      const folder = join(place, "extension");
      cpSync(extension, folder, { recursive: true });
      writeFileSync(join(folder, "background.js"), `chrome.runtime.onMessage.addListener((m, sender, reply) => { if (!m.ask) return false; reply({ ok: true }); return true; });`);
      writeFileSync(join(folder, "popup.js"), "");
      writeFileSync(join(folder, "manifest.json"), manifest.replace(/"version": "[^"]+"/, '"version": "0.0.9"'));
      const other = await (isFirefox ? firefox : chromium)(path, { dir: place, extension: folder, env, shown: flag("shown") });
      try {
        if (!(await other.inExtension(`chrome.runtime.sendMessage({ ask: "hello" })`)).ok) throw new Error("the old one does not run");
        cpSync(extension, folder, { recursive: true });
        // It stays open if the new script was already running when it was opened.
        const renewed = `chrome.runtime.id ? chrome.runtime.sendMessage({ version: true }).then((v) => v?.version === chrome.runtime.getManifest().version, () => false) : true`;
        const version = () => other.inExtension(`chrome.runtime.sendMessage({ version: true })`, 3000).then((v) => v?.version).catch(() => "");
        // On a slow computer the popup can open while the browser still replaces the extension. A user would open it again.
        for (let i = 0; ; i++) {
          const popup = await other.open(other.popup, {}, 3000).catch(() => null);
          await until("the popup to close or to be the new one", () => !popup || popup.run(renewed).catch(() => true));
          const done = until("the new script", async () => (await version()) === JSON.parse(manifest).version);
          if (await done.then(() => true, (e) => { if (i === 2) throw e; })) break;
        }
      } finally {
        await other.close();
      }
    },
    async "with the program gone, the browser works as ever"() {
      qldm("daemon", "stop");
      copyFileSync(join(programs, `qldmd${EXE}`), join(programs, `away${EXE}`));
      rmSync(join(programs, `qldmd${EXE}`));
      await click("#slow");
      await byBrowser("slow");
      qldm("browser", "uninstall");
      await click("#page-sized");
      await byBrowser("page-sized");
      qldm("browser", "install");
      copyFileSync(join(programs, `away${EXE}`), join(programs, `qldmd${EXE}`));
    },
    async "a download starts the program, which outlives the browser"() {
      qldm("daemon", "stop");
      const page = await click("#alt");
      if (flag("pictures")) {
        const popup = await browser.open(browser.popup);
        await sleep(700);
        writeFileSync(join(root, "target", `popup-${browserName}.png`), await popup.picture());
        await page.close();
      }
      await byProgram("alt");
      await browser.close();
      if (!qldm("daemon", "status").startsWith("running")) throw new Error("it ended with the browser");
    },
  };

  let failed = 0;
  for (const [name, body] of Object.entries(tests)) {
    if (flag("only") && !name.includes(flag("only"))) continue;
    const began = Date.now();
    try {
      await body();
      console.log(`${browserName}: ok      ${name} (${((Date.now() - began) / 1000).toFixed(1)} s)`);
    } catch (e) {
      failed++;
      console.log(`${browserName}: FAILED  ${name}: ${e.message}`);
      const log = await browser.inExtension(`chrome.storage.local.get({ log: [] }).then((s) => s.log.slice(0, 3))`).catch((e) => e.message);
      const more = [`last decisions: ${JSON.stringify(log)}`];
      const daemonLog = join(dir, "data", "qldmd.log");
      if (existsSync(daemonLog)) more.push(...readFileSync(daemonLog, "utf8").trim().split("\n").slice(-6));
      more.push(`list: ${spawnSync(join(programs, `qldm${EXE}`), ["queue", "list"], { env, encoding: "utf8" }).stdout}`);
      console.log(more.map((l) => `    ${l}`).join("\n"));
      report(`${browserName}: ${name}`, [e.stack, ...more].join("\n"));
    }
  }
  await browser.close();
  spawnSync(join(programs, `qldm${EXE}`), ["daemon", "stop"], { env });
  qldm("browser", "uninstall");
  for (let i = 0; i < 20; i++) {
    try {
      rmSync(dir, { recursive: true, force: true });
      break;
    } catch {
      await sleep(250);
    }
  }
  return failed;
}

const putBack = keepRegistration();
await new Promise((done) => site.listen(0, "127.0.0.1", done));
let failed = 0;
try {
  const browsers = installed().filter(([name]) => !wanted.length || wanted.includes(name));
  const absent = wanted.filter((w) => !browsers.some(([name]) => name === w));
  if (!browsers.length || absent.length) throw new Error(`not installed: ${absent.join(", ") || "any browser"}`);
  for (const [name, path] of browsers) {
    if (!(await test(name, path))) continue;
    // Firefox sometimes loses the tabs of a whole session. What fails then has to pass with a new profile.
    console.log(`${name}: again, with a new profile`);
    failed += await test(name, path, 2);
  }
} catch (e) {
  report("extension tests", e.stack);
  throw e;
} finally {
  putBack();
  site.close();
  site.closeAllConnections();
}
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
