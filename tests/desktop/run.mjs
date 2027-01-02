// End-to-end tests of the desktop application.
//
//   cargo build --workspace --bins --examples && node tests/desktop/run.mjs [GROUP ...] [--only=TEXT] [--pictures]

import { spawn, spawnSync } from "node:child_process";
import { generateKeyPairSync, sign } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { availableParallelism, hostname } from "node:os";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";
import { alive, chromium, installed, keepRegistration, report, sleep, until } from "../extension/browsers.mjs";
import { giver } from "./give.mjs";
import { content, digest, site, zip } from "./site.mjs";
import { helper, over, processOf, windows } from "./ui.mjs";
import { native, setUp, start } from "./window.mjs";

const words = process.argv.slice(2);
const flag = (name) => words.find((w) => w.startsWith(`--${name}`))?.split("=")[1] ?? words.includes(`--${name}`);
const wanted = words.filter((w) => !w.startsWith("--"));
const MB = 1024 * 1024;
const LINE = "Paste a link, search, or enter a command";
const QUESTION = "Download file";
const TORRENT = "Download torrent";
const check = (ok, what) => {
  if (!ok) throw new Error(what);
};
const same = (got, want) => check(JSON.stringify(got) === JSON.stringify(want), `got ${JSON.stringify(got)}, expected ${JSON.stringify(want)}`);
const literal = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

const GROUPS = {
  first: { fresh: true },
  offer: { prefs: { offer_browsers: true } },
  downloads: {},
  names: {},
  list: {},
  table: { prefs: { view: "table" } },
  sources: {},
  trouble: {},
  together: {},
  video: {},
  torrents: {},
  window: {},
  ask: { prefs: { after: "progress", finished_card: true, notify_finished: true, sound: false }, tray: true },
  update: { prefs: { told_version: "99.0.0" }, skip: process.env.PROFILE === "release" },
  system: { tray: true },
};

async function releases(place) {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const setup = readFileSync(join(fileURLToPath(new URL("../..", import.meta.url)), "target", "debug", "stand-in.exe"));
  const server = createServer((req, res) => {
    const at = `http://127.0.0.1:${server.address().port}`;
    const notes = "Downloads can be planned for the night.\n\nVideos: yt-dlp 2027.1.1.";
    const json = JSON.stringify({ version: "99.0.0", notes, page: `${at}/page`, setup: { url: `${at}/setup.exe`, size: 31e6, sha256: digest(setup) } });
    const body = { "/update.json": json, "/update.json.sig": sign(null, Buffer.from(json), privateKey), "/setup.exe": setup }[req.url];
    res.writeHead(body ? 200 : 404).end(body);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  place.env.QLDM_UPDATES = `http://127.0.0.1:${server.address().port}`;
  place.env.QLDM_UPDATE_KEY = publicKey.export({ type: "spki", format: "der" }).subarray(-32).toString("hex");
  writeFileSync(join(place.programs, "Uninstall.exe"), "");
  return server;
}

async function run(group) {
  const { fresh, prefs, tray } = GROUPS[group];
  const place = setUp(group);
  const web = await site();
  const help = helper();
  const { qldm } = place;
  const givers = group === "torrents" ? await Promise.all([giver(join(place.dir, "given"), "Coast atlas", [1, 2, 3], 0.75 * MB), giver(join(place.dir, "given"), "Tide tables", [1, 1], 0)]) : [];
  place.env.QLDM_TORRENT_PEERS = givers.map((g) => g.address).join();
  const newer = group === "update" ? await releases(place) : null;
  const daemonStatus = () => spawnSync(join(place.programs, "qldm.exe"), ["daemon", "status"], { env: place.env, encoding: "utf8" }).stdout;
  const daemonPid = () => Number(/process (\d+)/.exec(daemonStatus())?.[1]) || null;
  const prefsFile = join(place.dir, "data", "desktop.json");
  if (!fresh) {
    mkdirSync(join(place.dir, "data"));
    const quiet = { welcomed: true, offer_browsers: false, language: "en", told_about_tray: true, told_about_asking: true, notify_finished: false, notify_failed: false, notify_started: false, after: "nothing", view: "list", quiet_in_full_screen: false };
    writeFileSync(prefsFile, JSON.stringify({ ...quiet, ...prefs }));
    qldm("daemon", "start");
    qldm("queue", "settings", "download_dir", place.files);
    qldm("queue", "settings", "categories", "[]");
    qldm("queue", "settings", "ask", ["ask", "torrents"].includes(group) ? '"always"' : '"never"');
  }
  let app = start(place, ...(tray ? ["--tray"] : []));

  let w;
  const windowPid = () => processOf(help, place.programs);
  const open = async (title) => {
    const pid = await windowPid();
    return pid ? (await windows(help, pid)).find((w) => w.title === title) : null;
  };
  const opened = async (title = "QLDM") => {
    const found = await until(`the window “${title}”`, () => open(title));
    const v = over(help, found.id);
    await until("its content", async () => (await v.read()).length > 4);
    await sleep(300);
    return v;
  };
  const closed = (title = "QLDM") => until(`the window “${title}” to close`, async () => !(await open(title)));
  const attach = async () => (w = await opened());
  if (!tray) await attach();
  if (fresh) qldm("queue", "settings", "download_dir", place.files);
  const picture = async (name, v = w) => flag("pictures") && (await sleep(250), await v.picture(join(PICTURES, `${name}.png`)));

  const has = (name, size = 100_000, as = name) => {
    const file = join(place.files, as);
    return existsSync(file) && digest(readFileSync(file)) === digest(content(name, size));
  };
  const nameOf = (d) => {
    if (d.file && d.state === "done") return basename(d.file);
    return d.to?.name ?? (d.file ? basename(d.file) : decodeURIComponent(new URL(d.url).pathname.slice(1)));
  };
  const job = (name) => place.list().find((d) => nameOf(d) === name || d.url.includes(`/${encodeURIComponent(name)}?`));
  const row = async (name, v = w) => (await v.find(new RegExp(`^${literal(name)}[.,] `), "ListItem"))?.name;
  const inState = (name, state) => until(`${name} to be ${state}`, () => {
    const d = job(name);
    if (state !== "failed" && d?.state === "failed") throw new Error(`${name} failed: ${d.error}`);
    return d?.state === state && d;
  });
  const rowSays = (name, what) => until(`the row of ${name} to say ${what}`, async () => {
    const said = await row(name);
    return said && what.test(said) && said;
  });
  const fill = async (field, text, v = w) => {
    await v.click(field, { role: "Edit" });
    await v.key("a", { ctrl: true });
    await v.type(text);
    await until(`“${field}” to have its text`, async () => {
      const now = (await v.find(field, "Edit"))?.value;
      if (now === text) return true;
      await sleep(300);
      if (now === (await v.find(field, "Edit"))?.value) await v.key("a", { ctrl: true }).then(() => v.type(text)).then(() => sleep(300));
    });
  };
  const give = async (text) => {
    // A window that has just been closed can take the focus back to the list, which hides the suggestions.
    for (let i = 0; ; i++) {
      await fill(LINE, text);
      const list = until("the suggestions", async () => {
        const list = (await w.read()).filter((e) => e.role === "ListItem" && /^(Download|Find videos|Limit|No speed|Pause|Resume|New download|Already in)/.test(e.name));
        return list.length && list.map((e) => e.name);
      }, i < 2 ? 4000 : undefined);
      const [found, why] = await list.then((l) => [l], (e) => [null, e]);
      if (found) return found;
      if (i === 2) throw why;
    }
  };
  const take = async (text, act) => {
    for (let i = 0; ; i++) {
      await give(text);
      const lost = await act().then(() => null, (e) => e);
      const taken = until("the field to be empty", async () => !(await w.find(LINE, "Edit"))?.value, 2000);
      if (await taken.then(() => true, () => false)) return;
      if (i === 2) throw lost ?? new Error(`"${text}" stays in the field`);
    }
  };
  const download = (url) => take(url, () => w.key("Enter"));
  const options = async (url, fields = {}) => {
    await take(url, () => w.click(/^Download with options/));
    await w.wait("New download", "Window");
    for (const [name, value] of Object.entries(fields)) await fill(name, value);
  };
  const choose = async (name) => w.click(new RegExp(`^${literal(name)}[.,] `), { role: "ListItem" });
  const fromOpenMenu = async (entry) => {
    await w.click(entry, { role: "MenuItem" });
    await sleep(200);
    if (await w.find(entry, "MenuItem")) await sleep(500), await w.click(entry, { role: "MenuItem" });
    await w.gone(entry, "MenuItem");
  };
  const fromMenu = async (name, entry) => {
    await w.click(new RegExp(`^${literal(name)}[.,] `), { role: "ListItem", right: true });
    await fromOpenMenu(entry);
  };
  const go = async (page) => (await w.click(page, { role: "TabItem" }), await until(page, async () => (await w.find(page, "TabItem"))?.selected));
  const pick = async (what, choice, v = w) => {
    await v.click(new RegExp(`^${literal(what)}: `), { role: "Button" });
    await v.click(choice, { role: "MenuItem" });
  };
  const setting = (name) => JSON.parse(qldm("queue", "settings"))[name];

  const history = (what) => spawnSync("powershell", ["-NoProfile", "-Command", `[void][Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime]; $h = [Windows.UI.Notifications.ToastNotificationManager]::History; $h.GetHistory('QLDM.Desktop') | ? { $_.Content.GetXml() -match 'told\\.zip|failed\\.zip|from-browser\\.zip' } | % { ${what} }`], { encoding: "utf8" }).stdout;
  const hand = (url, more = {}) => {
    const message = Buffer.from(JSON.stringify({ type: "add", held: true, url, ...more }));
    const length = Buffer.alloc(4);
    length.writeUInt32LE(message.length);
    const host = spawn(join(place.programs, "qldm-host.exe"), ["chrome-extension://afekmgifefhfmdgnkmflkkccohfiphdm/"], { env: place.env, stdio: ["pipe", "pipe", "inherit"] });
    host.stdin.end(Buffer.concat([length, message]));
    return new Promise((done) => host.stdout.once("data", (b) => done(JSON.parse(b.subarray(4)))));
  };

  const TESTS = {
    first: {
      async "the first start explains itself, once"() {
        await w.wait("Welcome to QaisLaib Download Manager", "Window");
        const folder = await w.wait("Save to", "Edit");
        check(folder.value.length > 3, "no folder");
        same((await w.wait(/^Confirm each browser/, "CheckBox")).on, true);
        same((await w.wait(/^Start with Windows/, "CheckBox")).on, true);
        await picture("welcome");
        await w.click(/^Start with Windows/, { role: "CheckBox" });
        await w.key("Enter");
        await w.gone("Welcome to QaisLaib Download Manager", "Window");
        await w.wait(/^No active downloads\. /);
        await picture("empty");
        await until("it to be noted", () => JSON.parse(readFileSync(prefsFile)).welcomed);
        same(setting("ask"), "always");
      },
      async "a pasted link is asked about, with its folder"() {
        const offered = await give(web.url("first.zip"));
        check(offered[0].startsWith("Download http"), offered[0]);
        check(offered.some((o) => o.startsWith("Find videos")), "no video");
        await w.key("Enter");
        await w.wait(QUESTION, "Window");
        same((await w.wait("Save to", "Edit")).value.toLowerCase(), join(place.files, "Archives").toLowerCase());
        await until("the name", async () => (await w.find("Name", "Edit"))?.value === "first.zip");
        await picture("question-inside");
        await w.key("Enter");
        await inState("first.zip", "done");
        check(has("first.zip", 100_000, "Archives/first.zip"), "the file is wrong");
        await w.gone(QUESTION, "Window");
      },
      async "the settings change what the daemon does"() {
        await go("Settings");
        same(setting("max_active"), 5);
        await pick("Maximum active downloads", "8");
        await until("the setting", () => setting("max_active") === 8);
        await w.click("Network", { role: "TabItem" });
        await pick("Speed limit", "1 MB/s");
        await until("the limit", () => setting("rate_limit") === MB);
        await pick("Speed limit", "None");
        await until("no limit", () => setting("rate_limit") === 0);
        await fill("Speed limit", "3.5");
        await w.key("Enter");
        await until("an entered limit", () => setting("rate_limit") === 3.5 * MB);
        await until("its text", async () => (await w.find("Speed limit", "Edit"))?.value === "3.5 MB/s");
        await fill("Connections per server", "999");
        await w.key("Enter");
        await w.wait("Enter 0 to 256");
        await picture("entered");
        same(setting("connections_per_host"), 16);
        await fill("Connections per server", "24");
        await w.click("Confirmation", { role: "TabItem" });
        await until("a value without Enter", () => setting("connections_per_host") === 24);
        const offered = await give("no speed");
        check(offered[0].startsWith("No speed limit"), offered[0]);
        await w.key("Enter");
        await until("the shortcut", () => setting("rate_limit") === 0);
        await w.click("Never", { role: "RadioButton" });
        await until("no questions", () => setting("ask") === "never");
        await w.click("Always", { role: "RadioButton" });
        await until("questions", () => setting("ask") === "always");
      },
      async "types get their own folders"() {
        await w.click("General", { role: "TabItem" });
        const all = setting("categories");
        for (const [name, extension] of [["Videos", "mkv"], ["Torrents", "torrent"]]) check(all.some((c) => c.name === name && c.extensions.includes(extension) && c.dir === join(place.files, name)), JSON.stringify(all));
        await picture("settings");
        await w.click("Categories", { role: "Button" });
        await until("none", () => setting("categories").length === 0);
        await w.click("Categories", { role: "Button" });
        await until("the folders", () => setting("categories").length === all.length);
        await w.click("Categories", { role: "Button" });
        await until("none", () => setting("categories").length === 0);
      },
      async "the page about browsers is honest and gives the steps"() {
        await w.click("Browsers", { role: "TabItem" });
        const first = await w.wait(/^Set up: /, "Button").catch(() => null);
        if (!first) return console.log("  (left out: there is no browser here)");
        const name = first.name.split(": ")[1];
        await w.wait(`${name}. Not connected`);
        await w.click(first.name);
        for (const step of [/^Open .* and go to/, /^(Click “Load|The extension folder)/, /^The status above/]) await w.wait(step);
        await picture("browsers");
        mkdirSync(join(place.dir, "data", "browsers"), { recursive: true });
        writeFileSync(join(place.dir, "data", "browsers", `${name}.seen`), "");
        await w.wait(new RegExp(`^${name}\\. Connected, last used`));
      },
      async "every control has a name, and one of its own"() {
        for (const page of ["General", "Confirmation", "Storage", "Network", "Videos", "Torrents", "Browsers", "Appearance", "Notifications", "About"]) {
          await w.click(page, { role: "TabItem" }).catch((e) => check(false, `before ${page}: ${e.message}`));
          await until(page, async () => (await w.find(page, "TabItem"))?.selected);
          await sleep(300);
          const all = (await w.read().catch((e) => check(false, `${page}: ${e.message}`))).filter((e) => e.depth > 1 && /Button|Edit|CheckBox|ListItem|TabItem|ComboBox/.test(e.role));
          same([page, all.filter((e) => !e.name).map((e) => e.role)], [page, []]);
          const names = all.filter((e) => e.role !== "TabItem").map((e) => e.name);
          same([page, names.filter((n, i) => names.indexOf(n) !== i)], [page, []]);
          await picture(`settings-${page.toLowerCase()}`);
        }
        await go("Downloads");
      },
    },

    offer: {
      async "the extension is offered until a browser has it, or it is declined"() {
        const title = "Add QLDM to your browser";
        const there = () => w.wait(title, "Window");
        if (!(await there().catch(() => null))) return console.log("  (left out: there is no browser here)");
        await picture("connect");
        const name = (await w.wait(/^(Set up…|Add extension): /, "Button")).name.split(": ")[1];
        await w.click("Don't show again", { role: "CheckBox" });
        await w.click("Later", { role: "Button" });
        await w.gone(title, "Window");
        await until("it to be noted", () => JSON.parse(readFileSync(prefsFile)).offer_browsers === false);
        await start(place, "--quit").ended;
        writeFileSync(prefsFile, JSON.stringify({ ...JSON.parse(readFileSync(prefsFile)), offer_browsers: true }));
        app = start(place);
        await attach();
        await there();
        mkdirSync(join(place.dir, "data", "browsers"), { recursive: true });
        writeFileSync(join(place.dir, "data", "browsers", `${name}.seen`), "");
        await w.wait("Connected");
        await w.click("Done", { role: "Button" });
        await w.gone(title, "Window");
      },
    },

    downloads: {
      async "a download shows its progress, and ends as a good file"() {
        await download(web.url("film.mkv", { size: 6 * MB, rate: 200_000 }));
        await rowSays("film.mkv", /of 6\.00 MB, .*\/s.* left/);
        await w.wait(/^[\d.]+ [KM]B\/s, 1 download, about .* left$/, "StatusBar");
        await picture("running");
        await inState("film.mkv", "done");
        check(has("film.mkv", 6 * MB), "the file is wrong");
        await rowSays("film.mkv", /, 6\.00 MB, \d\d:\d\d/);
      },
      async "pausing keeps what is there, and resuming goes on from it"() {
        await download(web.url("big.iso", { size: 8 * MB, rate: 100_000 }));
        await until("a megabyte", () => job("big.iso")?.done > MB);
        await choose("big.iso");
        await w.key("Space");
        await inState("big.iso", "paused");
        await rowSays("big.iso", /, \d+ %/);
        const before = job("big.iso").done;
        check(before > MB, "nothing was kept");
        web.asked.length = 0;
        await w.key("Space");
        await inState("big.iso", "running");
        await until("a request", () => web.asked.length);
        const now = job("big.iso").done;
        check(now >= before, `it went back from ${before} to ${now}`);
        await inState("big.iso", "done");
        check(has("big.iso", 8 * MB), "the file is wrong");
      },
      async "several at once, with one that is on the list already"() {
        await give([web.url("one.zip"), web.url("two.zip"), web.url("film.mkv", { size: 6 * MB, rate: 200_000 })].join(" "));
        await w.key("Enter");
        await w.wait("3 links", "Window");
        same((await w.wait("film.mkv", "CheckBox")).on, false);
        await picture("several");
        await w.click("Download 2 files");
        await w.gone("3 links", "Window");
        await inState("one.zip", "done");
        await inState("two.zip", "done");
        check(has("one.zip") && has("two.zip"), "a file is wrong");
        same(place.list().length, 4);
      },
      async "a name, a password and a checksum are used"() {
        const url = web.url("secret.bin", { user: "näme:pass word" });
        await options(url, { Name: "renamed.bin", "User name": "näme", "Checksum (SHA-256)": digest(content("secret.bin", 100_000)) });
        await w.click("Password", { role: "Edit" });
        await w.type("pass word");
        await sleep(200);
        check(!(await w.text()).includes("pass word"), "the password can be read");
        await picture("options");
        await w.key("Enter");
        await inState("renamed.bin", "done");
        check(has("secret.bin", 100_000, "renamed.bin"), "the file is wrong");
        await options(web.url("wrong.bin"), { "Checksum (SHA-256)": "0".repeat(64) });
        await w.click("Download", { role: "Button" });
        await inState("wrong.bin", "failed");
        await rowSays("wrong.bin", /Checksum mismatch/);
        check(!existsSync(join(place.files, "wrong.bin")), "the wrong file was kept");
      },
      async "what waits can be dragged into another order"() {
        const kept = setting("max_active");
        qldm("queue", "settings", "max_active", "1");
        const names = ["first.iso", "second.iso", "third.iso", "fourth.iso"];
        for (const n of names) qldm("queue", "add", web.url(n, { size: 8 * MB, rate: 100_000 }));
        const waiting = async () => (await w.read()).filter((e) => e.role === "ListItem" && names.some((n) => e.name.startsWith(n))).sort((a, b) => a.y - b.y);
        const order = async () => (await waiting()).map((e) => e.name.split(".")[0]).join();
        await until("all of them", async () => (await order()) === "first,second,third,fourth");
        await sleep(400);
        const [, a, , c] = await waiting();
        await help.ask("drag", { window: w.window, x: c.x + 100, y: c.y + (c.height >> 1), toX: a.x + 120, toY: a.y + (a.height >> 1) });
        await until("the new order", async () => (await order()) === "first,fourth,second,third");
        const queue = () => place.list().filter((d) => names.some((n) => d.url.includes(n))).sort((a, b) => a.position - b.position).map((d) => d.url.match(/\w+(?=\.iso)/)[0]).join();
        await until("the daemon's order", () => queue() === "first,fourth,second,third");
        await picture("order");
        qldm("queue", "remove", ...place.list().filter((d) => names.some((n) => d.url.includes(n))).map((d) => String(d.id)));
        qldm("queue", "settings", "max_active", String(kept));
      },
      async "one can be added for later"() {
        await options(web.url("later.zip"));
        await w.click("Download later", { role: "Button" });
        await inState("later.zip", "paused");
        check(!web.asked.some((a) => a.name === "later.zip"), "it was asked for");
      },
      async "what cannot be right is refused before anything is added"() {
        const count = place.list().length;
        await fill(LINE, "sftp://x.example/file");
        await sleep(300);
        check(!(await w.find(/^Download sftp/)), "it can be added");
        await fill(LINE, "ftp://x.example/file");
        await w.wait(/^Download ftp/);
        check(!(await w.find(/^Find videos on/)), "an FTP server has no pages");
        await w.key("Escape");
        await options(web.url("x.bin"), { "Checksum (SHA-256)": "abc" });
        await w.click("Download", { role: "Button" });
        await w.wait(/^A SHA-256 checksum must/);
        await fill("Link", "nonsense");
        await w.click("Download", { role: "Button" });
        await w.wait(/^Invalid address/);
        await w.key("Escape");
        await w.gone("New download", "Window");
        same(place.list().length, count);
      },
      async "failures say what to do, and can be tried again"() {
        await download(web.url("gone.bin", { status: 404 }));
        await inState("gone.bin", "failed");
        await rowSays("gone.bin", /File not found on the server/);
        web.bringBack("gone.bin");
        await fromMenu("gone.bin", "Resume");
        await inState("gone.bin", "done");
        await download(web.url("signin.bin", { page: "" }));
        await rowSays("signin.bin", /[Ww]eb page/);
      },
      async "a site that wants a password gets one, and the download goes on"() {
        await download(web.url("locked.bin", { user: "a:b" }));
        await inState("locked.bin", "failed");
        await rowSays("locked.bin", /requires a user name and password/);
        await picture("failures");
        await w.click("Sign in…", { role: "Button" });
        await w.wait(/^Sign in to 127/, "Window");
        await w.wait(/does not use HTTPS/);
        await picture("sign-in");
        await fill("User name", "a");
        await w.click("Password", { role: "Edit" });
        await w.type("b");
        await w.key("Enter");
        await until("the file", () => job("locked.bin").state === "done");
        await w.gone(/^Sign in to 127/, "Window");
        check(has("locked.bin"), "the file is wrong");
      },
      async "a link that has expired gets a new one, and nothing is fetched twice"() {
        const link = (n) => web.url("signed.iso", { size: 6 * MB, rate: 200_000, link: n });
        await download(link("old"));
        await until("a part of it", () => job("signed.iso")?.done > 1.5 * MB);
        await choose("signed.iso");
        await w.key("Space");
        await inState("signed.iso", "paused");
        await rowSays("signed.iso", /, \d+ %/);
        web.expire("old");
        await w.key("Space");
        await inState("signed.iso", "failed");
        await rowSays("signed.iso", /link may have expired/);
        const kept = job("signed.iso").done;
        check(kept > MB, `only ${kept} bytes`);
        await w.click("Update link…", { role: "Button" });
        await fill("Link", "nonsense");
        await w.key("Enter");
        await w.wait(/^Invalid address/);
        await picture("new-link");
        await fill("Link", link("new"));
        await w.key("Enter");
        await inState("signed.iso", "done");
        check(has("signed.iso", 6 * MB), "the file is wrong");
        const again = web.asked.filter((a) => a.name === "signed.iso" && a.link === "new");
        check(again.length > 0, "the new address was not asked");
      },
      async "the speed limit holds, and can be taken away"() {
        await give("limit 0.5");
        await w.key("Enter");
        await until("the limit", () => setting("rate_limit") === MB / 2);
        await download(web.url("limited.bin", { size: 5 * MB }));
        await inState("limited.bin", "running");
        await sleep(3000);
        const done = job("limited.bin").done;
        check(done < 2.6 * MB, `${done} bytes in three seconds`);
        await w.click(/^Speed limit: /);
        await w.wait("Speed limit", "Window");
        await w.click("None", { role: "RadioButton" });
        await until("no limit", () => setting("rate_limit") === 0);
        await until("the rest", () => has("limited.bin", 5 * MB), 4000);
      },
    },

    names: {
      async "name and folder can be changed while it runs, and when it is there"() {
        await download(web.url("wrong name.iso", { size: 3 * MB, rate: 30_000 }));
        await inState("wrong name.iso", "running");
        await fromMenu("wrong name.iso", "Rename or move…");
        await w.wait("Rename or move", "Window");
        await until("the name", async () => (await w.find("Name", "Edit"))?.value === "wrong name.iso");
        await picture("place");
        await w.type("Better");
        await until("the new name", async () => (await w.find("Name", "Edit"))?.value === "Better.iso");
        const goal = join(place.files, "Deeper", "There");
        await fill("Save to", goal);
        await w.key("Enter");
        await w.gone("Rename or move", "Window");
        await w.wait(/^Better\.iso, /, "ListItem");
        const at = (path) => existsSync(path) && digest(readFileSync(path)) === digest(content("wrong name.iso", 3 * MB));
        await until("the file at its place", () => at(join(goal, "Better.iso")));
        check(!existsSync(join(place.files, "wrong name.iso")) && !readdirSync(place.files).some((f) => f.includes("wrong")), "something is left at the first place");
        await rowSays("Better.iso", /, 3\.00 MB, \d\d:\d\d/);
        await fromMenu("Better.iso", "Rename or move…");
        await until("the name", async () => (await w.find("Name", "Edit"))?.value === "Better.iso");
        await w.type("Final");
        await fill("Save to", "not a folder");
        await w.key("Enter");
        await w.wait(/absolute/);
        await fill("Save to", place.files);
        await w.key("Enter");
        await until("the finished file to move", () => at(join(place.files, "Final.iso")));
        check(!existsSync(join(goal, "Better.iso")), "it is there twice");
      },
      async "removing deletes the parts, and leaves finished files alone"() {
        await download(web.url("half.bin", { size: 8 * MB, rate: 50_000 }));
        const work = await until("a part", () => job("half.bin")?.done > 0 && job("half.bin").work);
        await until("its files", () => existsSync(work) && readdirSync(work).length);
        await choose("half.bin");
        await w.key("Delete");
        await w.wait("Remove half.bin?", "Window");
        await w.wait(/downloaded data will be deleted/);
        await picture("remove");
        await w.key("Enter");
        await until("half.bin to be removed", () => !job("half.bin"));
        await until("its parts to go", () => !existsSync(work) || !readdirSync(work).some((f) => f.includes("half")));
        await download(web.url("one.zip"));
        await inState("one.zip", "done");
        await choose("one.zip");
        await w.key("Delete");
        await w.wait("Also delete from the disk", "CheckBox");
        await picture("remove");
        await w.key("Enter");
        await until("one.zip to be removed", () => !job("one.zip"));
        check(has("one.zip"), "the file is gone");
      },
      async "a finished file can go to the Recycle Bin"() {
        const name = `recycled-${process.pid}.zip`;
        await download(web.url(name));
        await inState(name, "done");
        await fromMenu(name, "Delete file");
        await w.wait(`Delete ${name}?`, "Window");
        await w.key("Enter");
        await until("the file to go", () => !existsSync(join(place.files, name)));
        const second = `recycled-${process.pid}-b.zip`;
        await download(web.url(second));
        await inState(second, "done");
        await fromMenu(second, "Remove from list");
        await w.click("Also delete from the disk", { role: "CheckBox" });
        await w.click("Remove", { role: "Button" });
        await until("the second file to go", () => !existsSync(join(place.files, second)) && !job(second));
        const script = `$b = (New-Object -ComObject Shell.Application).NameSpace(10).Items() | ? { $_.Name -like 'recycled-${process.pid}*' }; @($b).Count; $b | % { Remove-Item -Recurse -Force -LiteralPath $_.Path }`;
        same(spawnSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8" }).stdout.trim(), "2");
      },
      async "a file that was moved away is shown so"() {
        await download(web.url("two.zip"));
        await inState("two.zip", "done");
        await w.wait(/^two\.zip, 97\.7 KB, \d\d:\d\d/, "ListItem");
        await choose("two.zip");
        rmSync(join(place.files, "two.zip"));
        await w.key("Enter");
        await w.wait("two.zip was moved or deleted.");
        await rowSays("two.zip", /[Mm]oved or deleted/);
        await until("the menu to know", async () => {
          await w.click(/^two\.zip, /, { role: "ListItem", right: true });
          await sleep(200);
          const all = (await until("the menu", async () => (await w.read()).filter((e) => e.role === "MenuItem").map((e) => e.name))) ?? [];
          await w.key("Escape");
          return all.includes("Download again") && !all.includes("Open");
        });
      },
    },

    video: {
      async "a part that is missing is named, and a list of videos is chosen from"() {
        await give(web.url("talk", { page: "" }));
        await w.click(/^Find videos on/);
        await w.wait("No video found", "Window");
        await w.wait(/yt-dlp\) is missing; reinstall/);
        await w.key("Escape");
        place.playHelpers();
        const entry = (n) => ({ _type: "url", url: web.url("talk"), title: `Lesson ${n}`, duration: 60 * n });
        web.pages.set("course", { _type: "playlist", title: "The course", entries: [1, 2, 3].map(entry) });
        const before = place.list().length;
        same(await start(place, "--video", web.url("course")).ended, 0);
        const v = await opened("Video");
        await v.wait("The course", "Window");
        await v.wait("Download 3 videos", "Button");
        await v.click("2. Lesson 2", { role: "CheckBox" });
        await v.wait("Download 2 videos", "Button");
        await picture("video-list", v);
        await v.click("Folder for the playlist", { role: "CheckBox" });
        await v.click("Number the files", { role: "CheckBox" });
        await v.click("Download later", { role: "Button" });
        await until("two more", () => place.list().length === before + 2);
        same(place.list().filter((d) => d.state === "paused").map((d) => d.title).sort(), ["Lesson 1", "Lesson 3"]);
        await closed("Video");
        await w.wait(/^The course, 0 of 2 completed, Paused/, "ListItem");
      },
      async "a series is chosen by season, and saved in its folders"() {
        const formats = [{ format_id: "1", url: web.url("ordinary.bin"), ext: "mp4", protocol: "http", height: 720, vcodec: "avc1", acodec: "mp4a" }];
        const all = Array.from({ length: 14 }, (_, i) => ({ season_number: i < 8 ? 1 : 2, episode_number: i < 8 ? i + 1 : i - 7 }));
        const name = ({ season_number: s, episode_number: e }) => `The light of part ${s}.${e}`;
        for (const e of all) web.pages.set(`e${e.season_number}${e.episode_number}`, { title: name(e), duration: 900, formats, ...e, original_url: web.url(`e${e.season_number}${e.episode_number}`) });
        const entries = all.map((e, i) => ({ _type: "url", url: web.url(`e${e.season_number}${e.episode_number}`), duration: 900, ...(i > 1 && { title: name(e), ...e }) }));
        web.pages.set("series", { _type: "playlist", title: "Lighthouses", entries });
        same(await start(place, "--video", web.url("series")).ended, 0);
        const v = await opened("Video");
        await v.wait("Download 14 videos", "Button");
        // The site does not name the first two in its list.
        await v.wait("1. The light of part 1.1", "CheckBox");
        await v.wait(/^14 of 14 selected/);
        await picture("video-series", v);
        await v.click("Season 1", { role: "CheckBox" });
        await v.wait("Download 6 videos", "Button");
        await v.click("Search", { role: "Edit" });
        await v.type("part 1.2");
        await v.gone("1. The light of part 1.1", "CheckBox");
        await v.click("2. The light of part 1.2", { role: "CheckBox" });
        await v.wait("Download 7 videos", "Button");
        await v.click("Numbers", { role: "Edit" });
        await v.type("2-3, 9");
        await v.wait("Download 3 videos", "Button");
        await v.wait("Example: Lighthouses\\Season 01\\S01E02 - The light of part 1.2");
        await v.click(/^Subtitles: /, { role: "Button" });
        await v.click("Deutsch", { role: "MenuItem" });
        await v.click("Download later", { role: "Button" });
        await closed("Video");
        const mine = () => place.list().filter((d) => d.list?.title === "Lighthouses");
        await until("three more", () => mine().length === 3);
        same(mine().map((d) => [d.dir.slice(place.files.length), d.video.subtitles]).sort(), [["\\Lighthouses\\Season 01", ["de"]], ["\\Lighthouses\\Season 01", ["de"]], ["\\Lighthouses\\Season 02", ["de"]]]);
      },
      async "a playlist is one row, with all its videos"() {
        await w.wait(/^Lighthouses, 0 of 3 completed, Paused/, "ListItem");
        same(await w.find(/The light of part 1\.2/, "ListItem"), null);
        await w.click(/^Lighthouses, 0 of 3/, { role: "ListItem", times: 2 });
        await w.wait(/The light of part 1\.2.*Paused/, "ListItem");
        await picture("playlist-open");
        await w.click("Hide videos", { role: "Button" });
        await w.gone(/The light of part 1\.2/, "ListItem");
        await w.click(/^Lighthouses, 0 of 3/, { role: "ListItem", right: true });
        await w.click("Resume", { role: "MenuItem" });
        const mine = () => place.list().filter((d) => d.list?.title === "Lighthouses");
        await until("all three", () => mine().every((d) => d.state === "done"));
        await w.wait(/^Lighthouses, 3 of 3 completed/, "ListItem");
        same(await w.find(/The light of part 1\.2/, "ListItem"), null);
        await w.click(/^Lighthouses, 3 of 3/, { role: "ListItem", times: 2 });
        await w.wait("Season 2");
        await w.wait(/The light of part 2\.1/, "ListItem");
        await picture("playlist-completed");
        await w.click("Show as table", { role: "Button" });
        await w.wait(/^Lighthouses, 3 of 3 completed/, "ListItem");
        await w.wait(/The light of part 1\.2/, "ListItem");
        await picture("playlist-table");
        await w.click("Hide videos", { role: "Button" });
        await w.gone(/The light of part 1\.2/, "ListItem");
        // A search opens it, and shows what matches.
        await w.click("Search the downloads", { role: "Edit" });
        await w.type("part 2.1");
        await w.wait(/The light of part 2\.1/, "ListItem");
        same(await w.find(/The light of part 1\.2/, "ListItem"), null);
        await picture("playlist-search");
        await w.click("Search the downloads", { role: "Edit" });
        await w.type("");
        await w.click("Show as list", { role: "Button" });
        await go("Completed");
        await w.wait(/^Lighthouses, 3 of 3 completed/, "ListItem");
        await picture("playlist-library");
        await w.click("Show videos", { role: "Button" });
        await w.wait(/The light of part 1\.2/, "ListItem");
        await picture("playlist-library-open");
        await w.click("Hide videos", { role: "Button" });
        await go("Downloads");
        same(mine().map((d) => d.file.slice(place.files.length)).sort(), [
          "\\Lighthouses\\Season 01\\S01E02 - The light of part 1.2.mp4",
          "\\Lighthouses\\Season 01\\S01E03 - The light of part 1.3.mp4",
          "\\Lighthouses\\Season 02\\S02E01 - The light of part 2.1.mp4",
        ]);
      },
      async "the page for other devices shows a playlist as one row"() {
        const [, path] = installed().find(([name]) => name !== "firefox");
        const dir = join(place.dir, "browser");
        mkdirSync(dir);
        const port = 20_000 + (process.pid % 20_000);
        place.qldm("queue", "settings", "remote_port", String(port));
        place.qldm("queue", "settings", "remote", "true");
        const browser = await chromium(path, { dir, env: place.env });
        try {
          const at = `http://127.0.0.1:${port}/`;
          await until("the page", () => fetch(at).then((r) => r.ok, () => false));
          const page = await browser.open(at);
          const rows = () => page.run(`[...document.querySelectorAll("#list li")].map((li) => [...li.querySelectorAll(".name, .about")].map((n) => n.textContent.replace(/[\\u2066\\u2069]/g, "")).join(", "))`);
          const show = async (name) => flag("pictures") && writeFileSync(join(PICTURES, `${name}.png`), await page.picture());
          await until("the button", () => page.run(`!document.querySelector("#connect").hidden && document.querySelector("#pin").hidden`));
          await page.run(`document.querySelector("#connect").requestSubmit()`);
          const v = await opened("Connect a device");
          const pin = (await v.wait(/^PIN: \d{6}$/)).name.slice(5);
          await until("the field", () => page.run(`!document.querySelector("#pin").hidden`));
          await page.run(`document.querySelector("#pin").value = "${pin}"; document.querySelector("#connect").requestSubmit()`);
          await closed("Connect a device");
          await until("the unfinished one", async () => (await rows()).some((r) => r.startsWith("The course, 0 of 2 completed")));
          check(!(await rows()).some((r) => r.includes("Lesson")), (await rows()).join("\n"));
          await page.click("#list .playlist [aria-expanded]");
          await until("its videos", async () => (await rows()).filter((r) => /^Lesson [13].*, Paused/.test(r)).length === 2);
          await show("control-playlist");
          await page.click("#done");
          await until("the completed one", async () => (await rows()).some((r) => r.startsWith("Lighthouses, 3 of 3 completed")));
          await page.run(`[...document.querySelectorAll("#list .playlist")].find((li) => li.textContent.includes("Lighthouses")).querySelector("[aria-expanded]").click()`);
          const names = ["S01E02", "S01E03", "S02E01"];
          await until("its videos in order", async () => (await rows()).filter((r) => /^S\d/.test(r)).map((r) => r.slice(0, 6)).join() === names.join());
          await show("control-playlist-completed");
          const phone = await browser.openOnAndroid(at);
          const seen = await until("the link to the app", () => phone.run(`(document.querySelector("#app a")?.offsetHeight && document.body.innerText) || ""`));
          check(/^QLDM\s+Open in the QLDM app\s+Download the app$/.test(seen.trim()), seen);
          same(await phone.run(`document.querySelector("#app a").href`), `qldm://127.0.0.1:${port}`);
          await phone.close();
        } finally {
          await browser.close();
          place.qldm("queue", "settings", "remote", "false");
        }
      },
      async "a video of a playlist that is paused halfway stays in view"() {
        const slow = { format_id: "1", url: web.url("slow.mp4", { size: 20 * MB, rate: 400_000, hold: 1 }), ext: "mp4", protocol: "http", height: 720, vcodec: "avc1", acodec: "mp4a" };
        for (const n of [1, 2]) web.pages.set(`knot${n}`, { title: `Knot ${n}`, duration: 60, formats: [slow], original_url: web.url(`knot${n}`) });
        web.pages.set("knots", { _type: "playlist", title: "Knots", entries: [1, 2].map((n) => ({ _type: "url", url: web.url(`knot${n}`), title: `Knot ${n}`, duration: 60 })) });
        place.qldm("queue", "settings", "max_active", "1");
        same(await start(place, "--video", web.url("knots")).ended, 0);
        await (await opened("Video")).click("Download 2 videos", { role: "Button" });
        await closed("Video");
        await w.wait(/^01 - Knot 1\.mp4, .+\/s/, "ListItem");
        await until("some progress", () => job("01 - Knot 1.mp4")?.done > 500_000);
        place.qldm("queue", "pause", String(job("01 - Knot 1.mp4").id));
        await w.wait(/^01 - Knot 1\.mp4, Paused, \d+ %/, "ListItem");
        await w.wait(/^Knots, 0 of 2 completed/, "ListItem");
        await sleep(700);
        check(/, Paused, \d+ %/.test(await row("01 - Knot 1.mp4")), await row("01 - Knot 1.mp4"));
        await picture("playlist-paused");
        await w.click(/^01 - Knot 1\.mp4/, { role: "ListItem" });
        for (const d of place.list().filter((d) => d.list?.title === "Knots")) place.qldm("queue", "remove", String(d.id));
        place.qldm("queue", "settings", "max_active", "5");
      },
      async "a video is saved in the folder for videos unless another is chosen"() {
        const title = "A conversation about long titles that need more than two lines in the window, part one | The first speaker | The second speaker";
        web.pages.set("long", { title, duration: 641, formats: [{ format_id: "1", url: web.url("talk"), ext: "mp4", protocol: "http", height: 720 }] });
        const films = join(place.files, "Films");
        const settings = (value) => place.qldm("queue", "settings", "categories", JSON.stringify(value));
        settings([{ name: "Films", dir: films, extensions: ["mp4"] }]);
        same(await start(place, "--video", web.url("long")).ended, 0);
        const v = await opened("Video");
        await v.wait(/^720p, MP4/, "RadioButton");
        await until("the folder", async () => (await v.find("Save to", "Edit"))?.value === films);
        await picture("video-long-title", v);
        await v.key("Escape");
        await closed("Video");
        settings([]);
      },
      async "what has no video says so, and can still be a file"() {
        web.pages.set("empty.zip", "ERROR: Unsupported URL: x");
        await give(web.url("empty.zip"));
        await w.click(/^Find videos on/);
        await w.wait("No video found", "Window");
        await w.wait(/^No video found on this page/);
        await picture("video-none");
        web.pages.delete("empty.zip");
        await w.click("Download as a file");
        await inState("empty.zip", "done");
      },
      async "the settings name the programs of others"() {
        await go("Settings");
        await w.click("About", { role: "TabItem" });
        await w.wait(/yt-dlp 2026\.1\.1/);
        await picture("about");
      },
    },

    list: {
      async "names from a server are only text"() {
        const nasty = `<b>x</b> مستند عربي 日本語 ${"long ".repeat(30)}.pdf`;
        await download(web.url(nasty, { status: 404 }));
        await w.wait(/^<b>x<\/b> .*مستند عربي.* 日本語 long/, "ListItem");
        await picture("names");
      },
      async "two thousand downloads: searching and moving stay quick"() {
        place.fill(2000);
        await w.wait(/^file-0\.zip, /, "ListItem");
        const count = (await w.read()).filter((e) => e.role === "ListItem").length;
        check(count < 60, `${count} rows are drawn`);
        const began = performance.now();
        await fill(LINE, "file-199 mp4");
        await w.wait(/^file-1999\.mp4/);
        console.log(`  a search in 2001 downloads, with typing it: ${Math.round(performance.now() - began)} ms`);
        const all = await w.read();
        const found = all.slice(all.findIndex((e) => e.name === "Suggestions")).filter((e) => e.role === "ListItem").map((e) => e.name.split(/[ ,]/)[0]);
        for (const n of ["file-199.mp4", "file-1990.mp4", "file-1993.mp4", "file-1996.mp4", "file-1999.mp4"]) check(found.includes(n), `${n} is not among ${found}`);
        await picture("search");
        await w.key("Escape");
        await picture("many");
      },
      async "compact rows are smaller, and glass can be turned on and off"() {
        const prefs = () => JSON.parse(readFileSync(prefsFile, "utf8"));
        const height = async () => (await w.wait(/^file-0\.zip, /, "ListItem")).height;
        const turn = async (name) => {
          await go("Settings");
          await w.click("Appearance", { role: "TabItem" });
          await w.click(name, { role: "Button" });
          await sleep(300);
          await picture(`${name.split(" ")[0].toLowerCase()}-${prefs().glass}`);
          await go("Downloads");
          await sleep(400);
        };
        const small = await height();
        await turn("Compact rows");
        const large = await height();
        same([prefs().compact, Math.round((large / small) * 30)], [false, 38]);
        await turn("Compact rows");
        same([prefs().compact, await height()], [true, small]);
        await turn("Glass effect");
        same([prefs().glass, await height()], [false, small]);
        await turn("Glass effect");
        same([prefs().glass, await height()], [true, small]);
      },
      async "the transparency of the glass can be changed with the mouse and the keyboard"() {
        const prefs = () => JSON.parse(readFileSync(prefsFile, "utf8"));
        const now = async () => [prefs().transparency, Number((await w.wait("Transparency", "Slider")).value)];
        const becomes = (percent) => until(`${percent} %`, async () => (await now()).every((n) => n === percent));
        await go("Settings");
        await w.click("Appearance", { role: "TabItem" });
        same(await now(), [50, 50]);
        await w.click("Glass effect", { role: "Button" });
        await w.gone("Transparency", "Slider");
        await w.click("Glass effect", { role: "Button" });
        same(await now(), [50, 50]);
        await w.key("Tab");
        for (const [key, percent] of [["End", 100], ["ArrowLeft", 95], ["Home", 0], ["ArrowRight", 5]]) {
          await w.key(key);
          await becomes(percent);
          await picture(`transparency-${percent}`);
        }
        await w.click("Transparency", { role: "Slider" });
        await becomes(50);
        await go("Downloads");
      },
      async "the keyboard alone is enough"() {
        const picked = async () => (await w.read()).filter((e) => e.role === "ListItem" && e.selected).map((e) => e.name.split(",")[0]);
        await choose("file-0.zip");
        await w.key("ArrowDown");
        await w.key("ArrowDown", { shift: true });
        await w.key("ArrowDown", { shift: true });
        await until("three", async () => (await picked()).length === 3);
        same(await picked(), ["file-1.mp4", "file-2.pdf", "file-3.zip"]);
        await w.key("a", { ctrl: true });
        await until("all", async () => (await picked()).length > 5);
        await w.key("Delete");
        await w.wait("Remove 2,001 downloads?", "Window");
        await w.key("Enter");
        await w.gone("Remove 2,001 downloads?", "Window");
        await until("the list to be empty", () => place.list().length === 0);
        await w.wait(/^No active downloads\. /);
      },
      async "an open menu follows its download"() {
        await download(web.url("menu.iso", { size: 3 * MB, rate: 400_000, hold: 1 }));
        await inState("menu.iso", "running");
        await w.click(/^menu\.iso[.,] /, { role: "ListItem", right: true });
        await w.wait("Pause", "MenuItem");
        check(!(await w.find("Open", "MenuItem")), "it can be opened already");
        web.release("menu.iso");
        await inState("menu.iso", "done");
        await w.wait("Open", "MenuItem");
        check(!(await w.find("Pause", "MenuItem")), "it can still be paused");
        await fromOpenMenu("Details");
        const details = await opened("menu.iso");
        await details.wait(/^Size: /);
        await details.close();
        await closed("menu.iso");
        await w.key("d", { ctrl: true });
        await w.wait("Close details", "Button");
        await w.key("d", { ctrl: true });
        await w.gone("Close details", "Button");
      },
      async "the menu has what fits"() {
        await download(web.url("menu.zip"));
        await rowSays("menu.zip", /, 97\.7 KB, \d\d:\d\d/);
        await w.click(/^menu\.zip, /, { role: "ListItem", right: true });
        await w.wait("Open", "MenuItem");
        const items = (await w.read()).filter((e) => e.role === "MenuItem").map((e) => e.name);
        same(items, ["Open", "Show in folder", "Download again", "Rename or move…", "Copy link", "Details", "Remove from list", "Delete file"]);
        await picture("menu");
        await w.key("Escape");
        await w.gone("Open", "MenuItem");
      },
      async "the library has the finished files, by kind"() {
        await go("Completed");
        await w.wait(/^menu\.zip, /, "ListItem");
        await picture("library");
        await w.click("Videos", { role: "RadioButton" });
        await w.wait("No files of this type.");
        await w.click("Archives", { role: "RadioButton" });
        await w.wait(/^menu\.zip, /, "ListItem");
        await w.click("All", { role: "RadioButton" });
        await go("Downloads");
      },
      async "the details show the pieces and the facts"() {
        await download(web.url("pieces.iso", { size: 20 * MB, rate: 100_000 }));
        await choose("pieces.iso");
        await w.key("d", { ctrl: true });
        await w.wait("Details", undefined);
        await w.wait(/ connections?, /);
        await w.wait(/^Source: 127\.0\.0\.1/);
        await w.wait(/^Resumable: Yes/);
        await sleep(1000);
        await picture("details");
        await w.click("Connections", { role: "TabItem" });
        await w.wait(/^\d+ connections? to 127\.0\.0\.1/);
        await picture("details-connections");
        await w.click("History", { role: "TabItem" });
        await w.wait(/^Started/);
        await fromMenu("pieces.iso", "Speed limit…");
        await fill("MB/s", "0,2");
        await w.key("Enter");
        await until("the limit", () => job("pieces.iso").rate_limit === 209715);
        await w.click("Close details");
      },
      async "small windows keep everything in reach"() {
        for (const [width, height] of [[720, 480], [860, 560], [1200, 760]]) {
          await w.size(width, height);
          await sleep(400);
          await picture(`size-${width}`);
          const me = (await windows(help, await windowPid())).find((x) => x.id === w.window);
          const outside = (await w.read()).filter((e) => /Button|Edit|TabItem/.test(e.role) && e.depth > 1 && e.width && (e.x + e.width > me.x + me.width + 1 || e.x < me.x)).map((e) => e.name);
          same([width, outside], [width, []]);
        }
      },
    },

    table: {
      async "the downloads are in a table that can be sorted and filtered"() {
        await download(web.url("beta.zip", { size: 300_000 }));
        await inState("beta.zip", "done");
        await download(web.url("alpha.mp4", { size: 200_000 }));
        await inState("alpha.mp4", "done");
        await download(web.url("long.iso", { size: 40 * MB, rate: 60_000 }));
        await rowSays("long.iso", /, 40\.0 MB, \d+ %, .+\/s, .+, Downloading$/);
        const rows = async () => (await w.read()).filter((e) => e.role === "ListItem" && /^(alpha|beta|long)\./.test(e.name)).map((e) => e.name.split(",")[0]);
        const order = (want) => until(`the order ${want}`, async () => JSON.stringify(await rows()) === JSON.stringify(want));
        const title = (text) => w.click(new RegExp(`^${text}(, (a|de)scending)?$`));
        await title("Name");
        await order(["alpha.mp4", "beta.zip", "long.iso"]);
        await title("Name");
        await order(["long.iso", "beta.zip", "alpha.mp4"]);
        await title("Size");
        await title("Size");
        await until("the order to be kept", () => JSON.parse(readFileSync(prefsFile)).sort);
        await picture("table");
        await w.click("Completed 2", { role: "RadioButton" });
        await until("only the completed ones", async () => (await rows()).length === 2);
        await w.click("All", { role: "RadioButton" });
        await fill("Search the downloads", "alph");
        await order(["alpha.mp4"]);
        await w.key("a", { ctrl: true });
        await w.key("Delete");
        await until("all of them", async () => (await rows()).length === 3);
      },
      async "check boxes select downloads, and two buttons are for all"() {
        await download(web.url("other.iso", { size: 40 * MB, rate: 60_000 }));
        await rowSays("other.iso", /, 40\.0 MB, \d+ %, .+\/s, .+, Downloading$/);
        await until("the sum of the times", async () => {
          const line = (await w.find(/^[\d.]+ [KM]B\/s, 2 downloads, about .* left in total$/, "StatusBar"))?.name;
          const minutes = async (name) => Number(/, (\d+) min, Downloading$/.exec(await row(name))?.[1]);
          return line && Number(/about (\d+) min/.exec(line)?.[1]) === (await minutes("long.iso")) + (await minutes("other.iso"));
        });
        const box = (name) => w.click(name, { role: "CheckBox" });
        const chosen = async () => (await w.read()).filter((e) => e.role === "CheckBox" && e.on && e.name !== "Select all").map((e) => e.name).sort();
        const select = (want) => until(`the selection ${want}`, async () => JSON.stringify(await chosen()) === JSON.stringify(want));
        await w.key("Escape");
        await select([]);
        await box("long.iso");
        await box("beta.zip");
        await select(["beta.zip", "long.iso"]);
        await picture("table-boxes");
        await w.click("Pause", { role: "Button" });
        await inState("long.iso", "paused");
        same(job("other.iso").state, "running");
        await box("beta.zip");
        await select(["long.iso"]);
        await box("Select all");
        await select(["alpha.mp4", "beta.zip", "long.iso", "other.iso"]);
        // Downloads that a filter hides are not selected any more.
        await w.click("Completed 2", { role: "RadioButton" });
        await w.click("All", { role: "RadioButton" });
        await select(["alpha.mp4", "beta.zip"]);
        await box("Select all");
        await box("Select all");
        await select([]);
        await w.click("Pause all", { role: "Button" });
        await inState("other.iso", "paused");
        await w.click("Resume all", { role: "Button" });
        await inState("long.iso", "running");
        await inState("other.iso", "running");
        await w.click(/^other\.iso, /, { role: "ListItem" });
        await w.key("Delete");
        await w.click("Remove", { role: "Button" });
        await w.gone(/^other\.iso, /, "ListItem");
      },
      async "columns can be added, and the list is one click away"() {
        // The window of the test before may still be closing and take the click.
        await w.gone("Remove", "Button");
        await w.click("Columns", { role: "Button" });
        await until("the menu", () => w.find("Folder", "MenuItem"), 3000).catch(() => w.click("Columns", { role: "Button" }));
        await w.click("Folder", { role: "MenuItem" });
        await until("the column", () => JSON.parse(readFileSync(prefsFile)).columns.some((c) => c.column === "folder"));
        await w.key("Escape");
        await w.click("Show as list", { role: "Button" });
        await w.click("Show as table", { role: "Button" });
        await w.wait("Show as list", "Button");
      },
      async "column edges follow the pointer"() {
        const title = (name) => w.find(new RegExp(`^${name}(, (a|de)scending)?$`));
        const scale = (await windows(help, await windowPid())).find((x) => x.id === w.window).dpi / 96;
        const sort = JSON.stringify(JSON.parse(readFileSync(prefsFile)).sort);
        const saved = (column) => JSON.parse(readFileSync(prefsFile)).columns.find((c) => c.column === column)?.width;
        for (const [name, column, by] of [["Size", "size", 90], ["Size", "size", -60], ["Name", "name", -80], ["Status", "status", 70]]) {
          // The last pixels of the drag before may still follow.
          let before;
          await until("the columns to rest", async () => {
            const last = before;
            await sleep(120);
            before = await title(name);
            return last?.x === before.x && last.width === before.width;
          });
          const [x, y] = [before.x + before.width - 4, before.y + (before.height >> 1)];
          await help.ask("drag", { window: w.window, x, y, toX: x + by, toY: y });
          let now;
          await until(`${name} to change by ${by}`, async () => {
            now = await title(name);
            return now.x === before.x && Math.abs(now.width - before.width - by) <= 3;
          }).catch((e) => {
            throw new Error(`${e.message}, ${[before.x, before.width]} became ${[now.x, now.width]}`);
          });
          const width = (await title(name)).width / scale;
          await until("the width to be kept", () => Math.abs(saved(column) - width) <= 2);
        }
        await picture("table-widths");
        const size = await title("Size");
        await help.ask("click", { window: w.window, x: size.x + size.width - 4, y: size.y + (size.height >> 1), held: 0, times: 2 });
        await until("the usual width", () => saved("size") === 84);
        same(JSON.stringify(JSON.parse(readFileSync(prefsFile)).sort), sort);
      },
      async "the wheel moves the rows or the columns, never both"() {
        await w.size(760, 520);
        try {
          await sleep(400);
          const size = /^Size(, (a|de)scending)?$/;
          const left = async () => (await w.find(size)).x;
          const before = await left();
          await w.scroll(/^long\.iso, /, 3);
          same(await left(), before);
          // Title and rows leave the table when it scrolls, so the pointer stays where it was.
          const row = await w.find(/^long\.iso, /);
          await w.scroll(row, 30, true);
          await until("the columns to move", async () => (await left()) < before);
          await picture("table-across");
          await w.scroll(row, -60, true);
          await until("the columns to move back", async () => (await left()) === before);
        } finally {
          await w.size(1200, 760);
        }
      },
      async "a double click opens the window of a download"() {
        await w.click(/^long\.iso, /, { role: "ListItem", times: 2 });
        const pid = await windowPid();
        const mine = async () => (await windows(help, pid)).find((x) => /^\d+ % long\.iso$/.test(x.title));
        const v = over(help, (await until("the window of the download", mine)).id);
        await v.wait(/^Downloaded: .+ of 40\.0 MB/);
        for (const [tab, what] of [["Connections", /^Connection 1, /], ["Speed", /^Highest: /], ["Server", "Encryption: None, HTTP"], ["History", /^Started/], ["Limits", undefined], ["Overview", /^Resumable: Yes/]]) {
          await v.click(tab, { role: "TabItem" });
          if (what) await v.wait(what);
          await picture(`one-${tab.toLowerCase()}`, v);
        }
        await pick("When completed", "Open the file", v);
        await until("the wish", () => job("long.iso").then === "open");
        await pick("When completed", "Do nothing", v);
        await until("no wish", () => (job("long.iso").then ?? "nothing") === "nothing");
        await v.click("Limits", { role: "TabItem" });
        await v.click("512 KB/s");
        await until("the limit", () => job("long.iso").rate_limit === MB / 2);
        await v.click("Pause", { role: "Button" });
        await inState("long.iso", "paused");
        await v.click("Hide details", { role: "Button" });
        await v.wait("Show details", "Button");
        await v.close();
        await until("it to close", async () => !(await mine()));
      },
      async "queues and the schedule"() {
        await go("Queues");
        await w.click("New queue", { role: "Button" });
        await fill("Name of the queue", "Night");
        await w.key("Enter");
        await until("the queue", () => setting("queues").some((q) => q.name === "Night"));
        await picture("queues");
        await go("Downloads");
        await w.click(/^long\.iso, /, { role: "ListItem", right: true });
        await sleep(500);
        await w.click("Move to queue", { role: "MenuItem" });
        await w.click("Night", { role: "MenuItem" });
        const night = setting("queues").find((q) => q.name === "Night").id;
        await until("the queue of the download", () => job("long.iso").queue === night);
        await go("Schedule");
        await w.click("Run a queue", { role: "Button" });
        await pick("Queue", "Night");
        await until("the rule", () => JSON.stringify(setting("schedule")[0]?.does) === JSON.stringify({ run: night }));
        await picture("schedule");
        await w.click("Remove rule", { role: "Button" });
        await until("no rule", () => !setting("schedule").length);
        await go("Statistics");
        await w.wait("Files: 2");
        await picture("statistics");
        await go("Downloads");
      },
      async "the links on a page"() {
        web.html.set("coast.html", `<!doctype html><title>Coast</title><a href="map.zip">Map of the coast</a> <a href="/tides.pdf">Tides</a> <a href="photo.jpg?size=5000"><img src="photo-small.jpg"></a> <a href="about">About</a>`);
        await take(web.url("coast.html"), () => w.click(/^List the links on this page/));
        await w.wait("map.zip", "CheckBox");
        check(!(await w.find("about", "CheckBox")), "pages are shown with the files");
        await fill("Filter", "map");
        await until("one link", async () => !(await w.find("tides.pdf", "CheckBox")));
        // The first one is that of the table behind the dialog.
        await w.click("Select all", { role: "CheckBox", top: true });
        await picture("links");
        await w.click("Download 1 file");
        await inState("map.zip", "done");
        check(has("map.zip"), "the file is wrong");
      },
      async "numbered links"() {
        const link = web.url("part-NN.bin", { size: 3000 }).replace("NN", "[08-10]");
        const offered = await give(link);
        check(/^Download 3 files/.test(offered[0]), offered[0]);
        await w.key("Enter");
        await w.wait("3 links", "Window");
        await w.click("Download 3 files");
        for (const n of ["08", "09", "10"]) await inState(`part-${n}.bin`, "done");
        check(has("part-09.bin", 3000), "the file is wrong");
      },
      async "a proxy and a rule for a site"() {
        await go("Settings");
        await w.click("Network", { role: "TabItem" });
        await pick("Proxy", "HTTP proxy");
        await fill("Proxy address", "http://127.0.0.1:9/");
        await w.click("Save", { role: "Button" });
        await until("the proxy", () => setting("proxy") === "http" && setting("proxy_address") === "127.0.0.1:9");
        await pick("Proxy", "No proxy");
        await until("no proxy", () => setting("proxy") === "none");
        await w.click("Add site");
        await fill("Site", "http://127.0.0.1/files");
        await pick("Queue", "Night");
        await w.scroll("Site", 20);
        await w.click("Save", { role: "Button" });
        await until("the rule", () => setting("sites")[0]?.site === "127.0.0.1" && setting("sites")[0].queue > 0);
        await picture("sites");
        await go("Downloads");
        await download(web.url("by-rule.zip"));
        await until("the queue of the rule", () => job("by-rule.zip")?.queue === setting("sites")[0].queue);
        await go("Settings");
        await w.click("Remove site", { role: "Button" });
        await until("no rule", () => !setting("sites").length);
        await go("Downloads");
      },
    },

    torrents: {
      async "a magnet link: its files are listed, and only the chosen ones come"() {
        const [atlas] = givers;
        const offered = await give(`${atlas.link}&dn=Coast+atlas`);
        same(offered.length, 1);
        check(/^Download torrent .*Coast atlas/.test(offered[0]), offered[0]);
        await w.key("Enter");
        await w.wait(TORRENT, "Window");
        same((await w.wait("All 3 files", "CheckBox")).on, true);
        await w.wait(/^Coast atlas: Folder, 6\.00 MB/);
        await w.click(/Part 01\.bin$/, { role: "CheckBox" });
        await w.wait(/^Coast atlas: Folder, 5\.00 MB/);
        same((await w.wait("2 of 3 files", "CheckBox")).on, false);
        same(existsSync(join(place.files, "Coast atlas")), false);
        await picture("torrent-question");
        await w.key("Enter");
        await w.gone(TORRENT, "Window");
        await rowSays("Coast atlas", / of 5\.00 MB, .*\/s/);
        await choose("Coast atlas");
        await w.key("d", { ctrl: true });
        await w.wait(/^Source: Torrent/);
        await w.click("Files", { role: "TabItem" });
        await w.wait(/Part 01\.bin, skipped$/, "ListItem");
        await w.wait(/Part 03\.bin, \d+ % of 3\.00 MB$/, "ListItem");
        await picture("torrent-files");
        await w.click("Peers", { role: "TabItem" });
        await w.wait("Seeders: 1 connected");
        await w.wait("No trackers. Peers are found through DHT.");
        await w.wait(/^127\.0\.0\.1:\d+, .+\. Received .+\/s, up /);
        await picture("torrent-peers");
        await w.click("Files", { role: "TabItem" });
        await inState("Coast atlas", "done");
        await w.wait(/Part 03\.bin, 3\.00 MB$/, "ListItem");
        await w.click("Close details");
        const there = join(place.files, "Coast atlas");
        same(readdirSync(join(there, "Data")), ["Part 02.bin", "Part 03.bin"]);
        check(atlas.same(there, "Part 02.bin") && atlas.same(there, "Part 03.bin"), "a file is wrong");
      },
      async "a finished one is shared until the user ends that"() {
        await w.wait("Seeding", undefined);
        await rowSays("Coast atlas", / of 5\.00 MB uploaded/);
        await picture("sharing");
        await fromMenu("Coast atlas", "Pause");
        await rowSays("Coast atlas", /paused/);
        await fromMenu("Coast atlas", "Resume");
        await rowSays("Coast atlas", / of 5\.00 MB uploaded/);
        await fromMenu("Coast atlas", "Stop seeding");
        await rowSays("Coast atlas", /, 5\.00 MB, \d\d:\d\d/);
        await fromMenu("Coast atlas", "Start seeding");
        await rowSays("Coast atlas", /, 0 B uploaded/);
      },
      async "a .torrent file that is opened asks in front of everything"() {
        const [, tables] = givers;
        await w.click("Close", { role: "Button", frame: true });
        await closed();
        same(await start(place, tables.file).ended, 0);
        const q = await opened(TORRENT);
        await q.wait(/^Tide tables: Folder, 2\.00 MB/);
        await q.wait("All 2 files", "CheckBox");
        await picture("torrent-window", q);
        await q.key("Enter");
        await closed(TORRENT);
        await inState("Tide tables", "done");
        check(tables.same(join(place.files, "Tide tables"), "Part 01.bin"), "the file is wrong");
        same(await start(place, tables.file).ended, 0);
        const known = await opened("Tide tables");
        await known.wait(/^Info hash: /);
        await known.close();
        await closed("Tide tables");
        same(place.list().length, 2);
        same(await start(place).ended, 0);
        await attach();
      },
      async "the settings for sharing"() {
        await go("Settings");
        await w.click("Torrents", { role: "TabItem" });
        await pick("Seed ratio limit", "2.0");
        await until("the ratio", () => setting("share_ratio") === 2);
        await pick("Upload limit", "1 MB/s");
        await until("the limit", () => setting("upload_limit") === MB);
        same(setting("let_in"), false);
        await w.click("Seed completed torrents");
        await until("no sharing", () => setting("share") === false);
        await go("Downloads");
        await until("the other one to stop", () => !job("Tide tables").torrent.sharing);
        same(job("Coast atlas").torrent.sharing, "until_stopped");
      },
      async "a network adapter and a proxy for torrents"() {
        await go("Settings");
        await w.click("Torrents", { role: "TabItem" });
        await w.click(/^Network adapter: Any$/, { role: "Button" });
        const adapter = await w.wait(/^.+ \([\d.:a-f]+\)$/, "MenuItem");
        await w.click(adapter.name, { role: "MenuItem" });
        await w.wait(`Network adapter: ${adapter.name}`, "Button");
        await until("the adapter", () => adapter.name.startsWith(`${setting("torrent_adapter")} (`));
        await pick("Network adapter", "Any");
        await until("any adapter", () => setting("torrent_adapter") === null);
        await w.click("Only with VPN");
        await until("only with a VPN", () => setting("torrent_vpn") === true);
        await w.wait("VPN adapter: Detected automatically", "Button");
        await w.click("Only with VPN");
        await until("without a VPN", () => setting("torrent_vpn") === false);

        await w.click("Set up…");
        await fill("Proxy address", "nonsense");
        await w.scroll("Proxy address", 5);
        await w.click("Save", { role: "Button" });
        await w.wait(/^Enter the proxy as host and port/);
        same(setting("torrent_proxy"), null);
        await fill("Proxy address", "socks5://127.0.0.1:9");
        await fill("User name", "me");
        await w.click("Password", { role: "Edit" });
        await w.type("s3cret");
        await sleep(300);
        check(!(await w.find("Password", "Edit"))?.value?.includes("s3cret"), "the password can be read");
        await picture("torrent-settings");
        await w.scroll("Proxy address", 5);
        await w.click("Save", { role: "Button" });
        await w.wait(/127\.0\.0\.1:9 is used for all torrents/);
        same(setting("torrent_proxy"), "127.0.0.1:9");
        same(setting("torrent_proxy_password"), "********");
        await w.click("Change…");
        await w.click("Remove", { role: "Button" });
        await until("no proxy", () => setting("torrent_proxy") === null && setting("torrent_proxy_password") === "");
        same(job("Coast atlas").torrent.sharing, "until_stopped");
      },
    },

    sources: {
      async "a file comes from two servers"() {
        const size = 24 * MB;
        const [slow, fast] = [web.url("twin.iso", { size, rate: 60_000 }), web.url("twin.iso", { size, rate: 600_000 })];
        await download(slow);
        await until("some progress", () => job("twin.iso")?.done > 100_000);
        await w.click(/^twin\.iso, /, { role: "ListItem", times: 2 });
        const pid = await windowPid();
        const mine = async () => (await windows(help, pid)).find((x) => /twin\.iso$/.test(x.title));
        const v = over(help, (await until("the window of the download", mine)).id);
        await v.click("Server", { role: "TabItem" });
        await v.click("Mirror", { role: "Edit" });
        await v.type("no address");
        await v.click("Add", { role: "Button" });
        await v.wait("Enter a new link to a file.");
        await fill("Mirror", fast, v);
        await v.click("Add", { role: "Button" });
        await v.wait(/^127\.0\.0\.1:\d+, \d+ connections?$/);
        await picture("mirror", v);
        await inState("twin.iso", "done");
        check(has("twin.iso", size), "the file is wrong");
        await v.close();
      },
      async "single files of an archive"() {
        const [notes, tides] = [Buffer.from("Notes. ".repeat(4000)), content("tides", 60_000)];
        web.files.set("survey.zip", zip({ "docs/notes.txt": notes, "docs/tides.csv": tides, "map.bin": content("map", 90_000) }));
        await options(web.url("survey.zip"));
        await w.click("Download later", { role: "Button" });
        await inState("survey.zip", "paused");
        await fromMenu("survey.zip", "Show contents…");
        const v = await opened("Contents");
        await v.click("notes.txt", { role: "CheckBox" });
        await v.click("tides.csv", { role: "CheckBox" });
        await picture("archive", v);
        await v.click("Download 2 files", { role: "Button" });
        for (const [name, body] of [["notes.txt", notes], ["tides.csv", tides]]) {
          const d = await until(name, () => place.list().find((d) => d.file && basename(d.file) === name && d.state === "done"));
          same(digest(readFileSync(d.file)), digest(body));
        }
        same(job("survey.zip").state, "paused");
      },
      async "the images on a page, in their largest size"() {
        web.html.set("gallery.html", `<!doctype html><title>Gallery</title><a href="cliff.jpg?size=5000"><img src="cliff-small.jpg"></a> <img src="pier-1.jpg" srcset="pier-1.jpg 400w, pier-2.jpg?size=6000 1600w"> <a href="report.pdf">Report</a>`);
        same(await start(place, "--images", web.url("gallery.html")).ended, 0);
        const v = await opened("Images");
        await v.wait("pier-2.jpg", "CheckBox");
        check(!(await v.find("report.pdf", "CheckBox")), "other files are shown");
        await picture("images", v);
        await v.click("Download 2 files", { role: "Button" });
        await inState("cliff.jpg", "done");
        await inState("pier-2.jpg", "done");
        check(has("cliff.jpg", 5000) && has("pier-2.jpg", 6000), "the files are wrong");
      },
      async "a feed: one item by hand, new ones automatically"() {
        const item = (n) => `<item><title>Episode ${n}</title><enclosure url="${web.url(`episode-${n}.mp3`, { size: 4000 }).replaceAll("&", "&amp;")}" length="4000" type="audio/mpeg"/></item>`;
        const feed = (...items) => Buffer.from(`<?xml version="1.0"?><rss version="2.0"><channel><title>Harbor radio</title>${items.map(item).join("")}</channel></rss>`);
        web.files.set("feed.xml", feed(2, 1));
        await go("Feeds");
        await w.click("Add feed", { role: "Button" });
        await fill("Address", web.url("feed.xml"));
        await w.click("Save", { role: "Button" });
        await w.wait(/^Harbor radio\. /, "Button");
        if (!(await w.find(/^Episode 1/))) await w.click(/^Harbor radio\. /, { role: "Button" });
        await w.wait(/^Episode 1/);
        await picture("feed");
        await w.click(/^Download.*Episode 1/, { role: "Button" });
        const file = (n) => until(`episode ${n}`, () => place.list().find((d) => d.url.includes(`episode-${n}.mp3`) && d.state === "done"));
        same(digest(readFileSync((await file(1)).file)), digest(content("episode-1.mp3", 4000)));
        web.files.set("feed.xml", feed(3, 2, 1));
        await w.click(/^Update.*Harbor radio/, { role: "Button" });
        await file(3);
        check(!place.list().some((d) => d.url.includes("episode-2")), "an old item was downloaded");
        await w.click(/^Remove.*Harbor radio/, { role: "Button" });
        await until("no feed", () => !setting("feeds").length);
        await go("Downloads");
      },
      async "part of a video"() {
        place.playHelpers();
        const formats = [{ format_id: "1", url: web.url("talk.bin"), ext: "mp4", protocol: "http", height: 720, vcodec: "avc1", acodec: "mp4a" }];
        web.pages.set("lecture", { title: "Lecture", duration: 600, formats, original_url: web.url("lecture"), chapters: [{ title: "Start", start_time: 0, end_time: 200 }, { title: "Harbors", start_time: 200, end_time: 600 }] });
        const look = async () => {
          same(await start(place, "--video", web.url("lecture")).ended, 0);
          const v = await opened("Video");
          await v.wait("Lecture", "Window");
          return v;
        };
        let v = await look();
        await pick("Part", "Selected time", v);
        await v.click("From", { role: "Edit" });
        await v.type("99:00");
        await v.click("Download later", { role: "Button" });
        await v.wait(/^Enter times such as/);
        await fill("From", "1:20", v);
        await fill("To", "3:45", v);
        await picture("video-part", v);
        await v.click("Download later", { role: "Button" });
        await closed("Video");
        await until("the part", () => place.list().some((d) => JSON.stringify(d.video?.part) === "[80,225]"));
        v = await look();
        await pick("Part", "Each chapter as a file", v);
        await v.click("Download later", { role: "Button" });
        await closed("Video");
        await until("both chapters", () => place.list().filter((d) => ["[0,200]", "[200,600]"].includes(JSON.stringify(d.video?.part))).length === 2);
      },
      async "the look, and the mini window"() {
        const prefs = () => JSON.parse(readFileSync(prefsFile));
        await go("Settings");
        await w.click("Appearance", { role: "TabItem" });
        await w.click("Midnight", { role: "RadioButton" });
        await w.click("Teal", { role: "RadioButton" });
        await until("both to be kept", () => /midnight/i.test(prefs().theme) && /teal/i.test(prefs().accent));
        await picture("midnight");
        await w.scroll("Theme", 20);
        await w.click("Mini window", { role: "Button" });
        const small = await opened("Mini window");
        await small.wait(/No downloads|Drop links here/);
        await small.click("Close the mini window", { role: "Button" });
        await closed("Mini window");
        await until("it to stay closed", () => !prefs().mini);
        await go("Downloads");
      },
      async "another device connects with a PIN"() {
        const settings = async () => {
          await go("Settings");
          await w.click("Other devices", { role: "TabItem" });
        };
        await settings();
        await w.click("Control from other devices");
        const shown = (await w.wait(/^http:\/\/[\d.]+:\d+$/)).name;
        await picture("devices");
        const at = `http://127.0.0.1:${new URL(shown).port}/api`;
        const send = async (what, order) => {
          const headers = { "user-agent": "Mozilla/5.0 (iPhone) Safari/604.1" };
          const answer = await fetch(`${at}/${what}`, { method: "POST", body: JSON.stringify(order), headers });
          return { status: answer.status, ...(await answer.json()) };
        };
        const list = async (key) => (await fetch(`${at}/list`, { headers: { authorization: `Bearer ${key}` } })).status;
        same(await list(""), 401);
        // The PIN is shown without the main window, too.
        await w.close();
        await closed();
        const { request } = await send("ask", {});
        let v = await opened("Connect a device");
        await v.wait("iPhone, Safari (127.0.0.1)");
        const pin = (await v.wait(/^PIN: \d{6}$/)).name.slice(5);
        await picture("visitor", v);
        same((await send("connect", { request, pin: pin === "123456" ? "654321" : "123456" })).status, 403);
        same((await send("connect", { request: "", pin })).status, 410);
        const { key } = await send("connect", { request, pin });
        same([await list(key), (await send("connect", { request, pin })).status], [200, 410]);
        await closed("Connect a device");
        same(await start(place).ended, 0);
        await attach();
        await settings();
        await w.click(/^Rename.*iPhone, Safari/, { role: "Button" });
        await until("the name", async () => (await w.find("Name", "Edit"))?.value === "iPhone, Safari");
        await w.type("My phone");
        await picture("device-name");
        await w.key("Enter");
        await w.click(/^Remove.*My phone/, { role: "Button" });
        await w.wait("No devices are connected.");
        same(await list(key), 401);
        same((await send("ask", {})).status, 200);
        v = await opened("Connect a device");
        await v.click("Reject", { role: "Button" });
        await closed("Connect a device");
        same((await send("ask", {})).status, 429);
        await w.click("Control from other devices");
        await w.gone(shown);
        await go("Downloads");
      },
    },
    together: {
      async "another device joins with a link, and is invited from the list the next time"() {
        const other = { ...place.env, QLDM_DATA: join(place.dir, "other") };
        mkdirSync(other.QLDM_DATA);
        const there = (...args) => {
          const { status, stdout, stderr } = spawnSync(join(place.programs, "qldm.exe"), args, { env: other, encoding: "utf8" });
          if (status) throw new Error(stderr);
          return stdout.trim();
        };
        const SIZE = 48 * MB;
        const begin = async (name, rate = 300_000) => {
          await download(web.url(name, { size: SIZE, rate }));
          await until("some progress", () => job(name)?.done > 300_000);
        };
        const fromDevices = async (name, entry) => {
          await w.click(new RegExp(`^${literal(name)}[.,] `), { role: "ListItem", right: true });
          await sleep(500);
          await w.click("Cooperative download", { role: "MenuItem" });
          await w.wait(entry, "MenuItem");
          await picture("cooperative-menu");
          await w.click(entry, { role: "MenuItem" });
        };
        // Both services run on this computer.
        const device = new RegExp(`^${literal(hostname().toUpperCase())}`, "i");
        try {
          const port = 20_000 + (process.pid % 20_000);
          qldm("queue", "settings", "remote_port", String(port));
          await begin("first.iso");
          await fromMenu("first.iso", "Pause");
          await inState("first.iso", "paused");
          await fromMenu("first.iso", "Cooperative download…");
          await picture("cooperative-paused");
          await w.click("Resume", { role: "Button", top: true });
          await w.click("Turn on", { role: "Button" });
          await w.wait("No other device has joined yet.");
          same(await w.find("Known devices"), null);
          await picture("cooperative-code");
          const { id } = job("first.iso");
          const link = qldm("cooperate", "start", String(id)).trim().split("\n")[0];
          check(link.startsWith("qldm://") && link.includes(`:${port}/help/`), link);
          there("cooperate", "join", link.trim().replace(/\/\/[^/]+/, `//127.0.0.1:${port}`));
          await w.wait(new RegExp(`${device.source}, \\d+ %, .+/s$`, "i"), "ListItem");
          await until("a part from the other device", () => /active +[1-9]/.test(there("cooperate", "status")));
          await picture("cooperative");
          await w.click("Done", { role: "Button" });
          await inState("first.iso", "done");
          check(has("first.iso", SIZE), "the file is wrong");

          await begin("second.iso", 200_000);
          await fromDevices("second.iso", "Add new device…");
          await w.wait(new RegExp(`${device.source}, Connected$`, "i"), "ListItem");
          await picture("cooperative-known");
          await w.click(/^Invite: /, { role: "Button" });
          await w.wait(new RegExp(`${device.source}, Invited$`, "i"), "ListItem");
          await until("the invitation", () => /asks for help with second\.iso/.test(there("cooperate", "status")));
          there("cooperate", "join");
          await until("its help", () => /active +[1-9].* second\.iso/.test(there("cooperate", "status")));
          // The dialog grows with the list of the devices.
          await w.wait(new RegExp(`${device.source}, \\d+ %, `, "i"), "ListItem");
          await sleep(300);
          await w.click("End cooperative download", { role: "Button" });
          await until("the end of the help", () => !/active .*second/.test(there("cooperate", "status")));
          await until("the file without its help", () => job("second.iso").state === "done", 40_000);
          check(has("second.iso", SIZE), "the file is wrong");

          await begin("third.iso");
          await fromMenu("third.iso", "Pause");
          await inState("third.iso", "paused");
          await fromDevices("third.iso", device);
          await w.wait("Invitation sent. Open QLDM on the other device and accept it.");
          await until("the invitation", () => /asks for help with third\.iso/.test(there("cooperate", "status")));
          there("cooperate", "join");
          await inState("third.iso", "done");
          check(has("third.iso", SIZE), "the file is wrong");
          same(there("cooperate", "devices").trim().split("\n").length, 1);

          // A device that is removed stops helping. With the next link, it is the same one again.
          await begin("fourth.iso", 200_000);
          await fromDevices("fourth.iso", "Add new device…");
          await w.click("Add new device", { role: "Button" });
          await picture("cooperative-add");
          const fourth = qldm("cooperate", "start", String(job("fourth.iso").id)).trim().split("\n")[0].trim();
          const join = () => there("cooperate", "join", fourth.replace(/\/\/[^/]+/, `//127.0.0.1:${port}`));
          const row = new RegExp(`${device.source}, \\d+ %, .+/s$`, "i");
          join();
          await w.wait(row, "ListItem");
          await sleep(300);
          await picture("cooperative-helps");
          await w.click(/^Remove: /, { role: "Button" });
          await until("the end of its help", () => !/active .*fourth/.test(there("cooperate", "status")) && there("cooperate", "devices").trim() === "");
          await w.gone(row);
          join();
          await w.wait(row, "ListItem");
          await w.click("Done", { role: "Button" });
          await inState("fourth.iso", "done");
          check(has("fourth.iso", SIZE), "the file is wrong");

          // The settings have all known devices. Both devices forget each other.
          await go("Settings");
          await w.click("Other devices", { role: "TabItem" });
          await w.wait(/\. Cooperative download, Connected$/);
          await picture("known-devices");
          await w.click(/^Remove: /, { role: "Button" });
          await w.wait("No devices are connected.");
          await until("the other device to forget", () => there("cooperate", "devices").trim() === "");
          await go("Downloads");
        } finally {
          there("daemon", "stop");
          qldm("queue", "settings", "remote", "false");
        }
      },
    },
    trouble: {
      async "the daemon is killed: it comes back, and the download with it"() {
        await download(web.url("survivor.iso", { size: 10 * MB, rate: 150_000 }));
        await until("some progress", () => place.list()[0]?.done > MB);
        const old = daemonPid();
        check(old, "no daemon");
        process.kill(old);
        await until("another daemon", () => !alive(old) && daemonPid());
        await inState("survivor.iso", "done");
        check(has("survivor.iso", 10 * MB), "the file is wrong");
        await rowSays("survivor.iso", /10\.0 MB/);
      },
      async "the daemon is stopped on purpose: it stays so until the user wants it back"() {
        qldm("daemon", "stop");
        await w.wait(/^Stopped\. /);
        await sleep(2000);
        check(daemonStatus().includes("not running"), "it was started again");
        await picture("stopped");
        await w.click("Start");
        await w.wait(/^No active downloads\. /);
        check(daemonPid(), "it does not run");
      },
      async "the window is killed: the download goes on, and the next one shows it"() {
        await download(web.url("alone.iso", { size: 4 * MB, rate: 50_000 }));
        await until("some progress", () => job("alone.iso")?.done > 100_000);
        process.kill(await windowPid());
        await until("the file", () => has("alone.iso", 4 * MB));
        check(alive(app.pid), "the icon went with it");
        same(await start(place).ended, 0);
        await attach();
        await w.wait(/^alone\.iso, 4\.00 MB/, "ListItem");
      },
      async "the icon's program is killed: the window goes on, and the next start brings it back"() {
        app.child.kill();
        await app.ended;
        await download(web.url("without.zip"));
        await inState("without.zip", "done");
        app = start(place);
        await sleep(1000);
        check(alive(app.pid), "it did not stay");
        same((await windows(help, await windowPid())).filter((x) => x.title === "QLDM").length, 1);
      },
      async "a folder that cannot be written to is explained"() {
        await options(web.url("nowhere.bin"), { "Save to": "Q:\\not\\there" });
        await w.click("Download", { role: "Button" });
        const said = await until("an explanation", async () => {
          const alert = (await w.read()).find((e) => /folder|drive|path/i.test(e.name) && !/^(Folder|Open:)/.test(e.name) && e.role !== "Edit" && e.role !== "Button");
          return alert?.name;
        });
        check(/folder|drive|path/i.test(said), said);
        await picture("no-folder");
        await w.key("Escape");
      },
    },

    window: {
      async "closing leaves the downloads running and gives the memory back"() {
        await download(web.url("goes-on.iso", { size: 6 * MB, rate: 60_000 }));
        await inState("goes-on.iso", "running");
        await w.size(900, 560);
        await sleep(300);
        const where = await open("QLDM");
        const pid = await windowPid();
        await w.close();
        await closed();
        check(alive(app.pid), "the icon went with it");
        await until("the file", () => has("goes-on.iso", 6 * MB));
        await until("the program with the windows to end", () => !alive(pid), 30_000);
        same(await start(place).ended, 0);
        await attach();
        const now = await open("QLDM");
        same([now.x, now.y, now.width, now.height], [where.x, where.y, where.width, where.height]);
        await w.wait(/^goes-on\.iso, 6\.00 MB/, "ListItem");
      },
      async "a start with an address puts it into the window that is there"() {
        same(await start(place, web.url("handed.zip")).ended, 0);
        await w.wait(/^Download http.*handed\.zip/);
        await w.key("Enter");
        await inState("handed.zip", "done");
      },
      async "a link that is dropped on it is filled in"() {
        const url = web.url("dropped.zip");
        await until("the drop", () => help.ask("drop", { window: w.window, text: url }));
        await w.wait(/^Download http.*dropped\.zip/);
        check(!(await w.text()).includes("Drop link to download"), "the notice stays");
        await w.key("Enter");
        await inState("dropped.zip", "done");
      },
      async "the buttons of the title bar work, also behind a dialog"() {
        const state = (wanted) => until(`the window to be ${wanted}`, async () => (await help.ask("state", { window: w.window })) === wanted);
        const buttons = async () => {
          await w.click("Maximize", { role: "Button", frame: true });
          await state("maximised");
          await w.click("Restore", { role: "Button", frame: true });
          await state("normal");
          await w.click("Minimize", { role: "Button", frame: true });
          await state("minimised");
          await help.ask("show", { window: w.window, how: 9 });
          await state("normal");
        };
        await buttons();
        await fromMenu("dropped.zip", "Rename or move…");
        await w.wait("Rename or move", "Window");
        await picture("dialog");
        await buttons();
        await w.click("Close", { role: "Button", frame: true });
        await closed();
        same(await start(place).ended, 0);
        await attach();
      },
      async "minimised and restored, it is up to date"() {
        await w.click("Minimize", { role: "Button", frame: true });
        await sleep(500);
        qldm("queue", "add", web.url("meanwhile.zip"));
        await until("the file", () => has("meanwhile.zip"));
        await help.ask("show", { window: w.window, how: 9 });
        await w.wait(/^meanwhile\.zip, /, "ListItem");
      },
      async "--quit ends everything, and the next start goes on"() {
        await download(web.url("later.iso", { size: 6 * MB, rate: 80_000 }));
        await until("some progress", () => job("later.iso")?.done > MB);
        const [daemon, pid] = [daemonPid(), await windowPid()];
        same(await start(place, "--quit").ended, 0);
        check(!alive(app.pid) && !alive(daemon) && !alive(pid), "something still runs");
        web.asked.length = 0;
        app = start(place);
        await attach();
        await inState("later.iso", "done");
        check(web.asked.some((a) => a.range && !a.range.startsWith("bytes=0-")), "it began again");
        check(has("later.iso", 6 * MB), "the file is wrong");
      },
      async "closing ends it all if the user wants that"() {
        await go("Settings");
        await w.click("Keep running when the window is closed");
        await until("the choice", () => JSON.parse(readFileSync(prefsFile)).close_to_tray === false);
        const daemon = daemonPid();
        await w.close();
        await app.ended;
        check(!alive(daemon), "the daemon still runs");
      },
    },

    ask: {
      async "a download from the browser is asked about in a window of its own"() {
        check((await hand(web.url("asked.zip", { size: 2 * MB, rate: 200_000 }))).id, "it was not taken");
        const q = await opened(QUESTION);
        check(!(await open("QLDM")), "the main window came along");
        await until("the name", async () => (await q.find("Name", "Edit"))?.value === "asked.zip");
        await q.wait(/^asked\.zip: ZIP archive, 2\.00 MB, from 127\.0\.0\.1/);
        await q.wait(/ownloaded in the background/);
        check(!existsSync(join(place.files, "asked.zip")), "it is in the folder before the answer");
        await picture("question", q);
        await q.type("Answered");
        await q.key("Enter");
        await until("the file", () => has("asked.zip", 2 * MB, "Answered.zip"));
        await closed(QUESTION);
        const c = await opened("Downloads");
        await c.wait(/^Answered\.zip, 2\.00 MB/);
        await c.wait("Open", "Button");
        await picture("capsule", c);
      },
      async "cancelled, it is gone, and can be had back for a while"() {
        await hand(web.url("unwanted.zip", { size: 8 * MB, rate: 100_000 }));
        const q = await opened(QUESTION);
        await until("the name", async () => (await q.find("Name", "Edit"))?.value === "unwanted.zip");
        await q.key("Escape");
        await closed(QUESTION);
        await until("it to leave the list", () => !job("unwanted.zip"));
        const c = await opened("Downloads");
        await c.wait("unwanted.zip canceled.");
        await picture("capsule-undo", c);
        await c.click("Undo");
        const again = await opened(QUESTION);
        await again.click("Download later", { role: "Button" });
        await closed(QUESTION);
        await inState("unwanted.zip", "paused");
        check(!existsSync(join(place.files, "unwanted.zip")), "it was saved");
      },
      async "the progress window can be closed, and the download goes on"() {
        await hand(web.url("hidden.iso", { size: 3 * MB, rate: 500_000, hold: 1 }));
        const q = await opened(QUESTION);
        await until("the name", async () => (await q.find("Name", "Edit"))?.value === "hidden.iso");
        await q.key("Enter");
        await closed(QUESTION);
        const c = await opened("Downloads");
        await c.wait(/^hidden\.iso, \d+ %/);
        await picture("capsule-progress", c);
        await c.click("Hide window", { role: "Button" });
        await closed("Downloads");
        same(job("hidden.iso").state, "running");
        // It stays hidden until the download is completed, which is then reported.
        await sleep(1500);
        check(!(await open("Downloads")), "it came back");
        same(job("hidden.iso").state, "running");
        web.release("hidden.iso");
        await inState("hidden.iso", "done");
        const report = await opened("Downloads");
        await report.wait(/^hidden\.iso, 3\.00 MB/);
        await report.click("Hide window", { role: "Button" });
        await closed("Downloads");
      },
      async "a playlist is one entry of the progress window"() {
        place.playHelpers();
        const film = (n) => ({ format_id: "1", url: web.url(`knot${n}.mp4`, { size: 8 * MB, rate: 400_000, hold: 1 }), ext: "mp4", protocol: "http", height: 720, vcodec: "avc1", acodec: "mp4a" });
        for (const n of [1, 2]) web.pages.set(`knot${n}`, { title: `Knot ${n}`, duration: 60, formats: [film(n)], original_url: web.url(`knot${n}`) });
        web.pages.set("knots", { _type: "playlist", title: "Knots", entries: [1, 2].map((n) => ({ _type: "url", url: web.url(`knot${n}`), title: `Knot ${n}`, duration: 60 })) });
        same(await start(place, "--video", web.url("knots")).ended, 0);
        await (await opened("Video")).click("Download 2 videos", { role: "Button" });
        await closed("Video");
        const c = await opened("Downloads");
        await c.wait(/^Knots, 0 of 2 completed, .+\/s$/);
        await picture("capsule-playlist", c);
        await c.click("Pause", { role: "Button" });
        await c.wait(/^Knots, Paused, 0 of 2 completed$/);
        for (const n of [1, 2]) web.release(`knot${n}.mp4`);
        await c.click("Resume", { role: "Button" });
        await c.wait("Knots, 2 videos completed");
        await picture("capsule-playlist-done", c);
        await c.click("Hide window", { role: "Button" });
        await closed("Downloads");
      },
      async "several questions come one after the other, or are answered together"() {
        for (const n of ["a", "b", "c"]) await hand(web.url(`many-${n}.zip`));
        let q = await opened(QUESTION);
        const tick = await q.wait(/^Apply to 2 more pending downloads/, "CheckBox");
        await picture("question-several", q);
        await q.click(tick.name);
        const folder = join(place.files, "Together");
        await fill("Save to", folder, q);
        await q.key("Enter");
        await until("all three", () => ["a", "b", "c"].every((n) => existsSync(join(folder, `many-${n}.zip`))));
        await closed(QUESTION);
      },
      async "“don't ask again” is kept, for this kind from this site"() {
        await hand(web.url("first.pdf"));
        const q = await opened(QUESTION);
        await until("the name", async () => (await q.find("Name", "Edit"))?.value === "first.pdf");
        await q.click("Don't ask again for", { role: "CheckBox" });
        await q.click("Download", { role: "Button" });
        await inState("first.pdf", "done");
        await closed(QUESTION);
        await hand(web.url("second.pdf"));
        await inState("second.pdf", "done");
        check(!(await open(QUESTION)), "it asked again");
        await hand(web.url("other.exe"));
        const other = await opened(QUESTION);
        await other.key("Escape");
        await closed(QUESTION);
        qldm("queue", "settings", "ask", '"never"');
      },
    },

    update: {
      async "a newer version shows in the title bar, and what is new in the settings"() {
        await go("Settings");
        await w.click("About", { role: "TabItem" });
        check(!(await w.find(/^Update to/, "Button")), "it is there before anybody has looked");
        await w.click("Check for updates");
        await w.wait("Update to 99.0.0", "Button");
        await go("Downloads");
        await w.click("Update to 99.0.0");
        await w.wait(/^Version 99\.0\.0 is available\. 29\.6 MB/);
        await w.wait("Downloads can be planned for the night.");
        await picture("update");
      },
      async "one click installs it"() {
        const pid = daemonPid();
        await w.click(/^Update$/, { role: "Button" });
        const note = join(place.dir, "data", "setup.txt");
        await until("the installer to be started", () => existsSync(note) && readFileSync(note, "utf8").length);
        same(readFileSync(note, "utf8"), `/S /UPDATE /D=${place.programs}`);
        await until("the daemon to end", () => !alive(pid));
      },
    },

    system: {
      async "started for the notification area, it has no window and tells about downloads"() {
        await until("the program", daemonPid);
        await sleep(1500);
        check(!(await windowPid()), "there is a window");
        await start(place, "--quit").ended;
        writeFileSync(prefsFile, JSON.stringify({ welcomed: true, offer_browsers: false, language: "en", told_about_tray: true, finished_card: false, quiet_in_full_screen: false, sound: false }));
        app = start(place, "--tray");
        await sleep(1500);
        qldm("queue", "add", web.url("told.zip"));
        qldm("queue", "add", web.url("failed.zip", { status: 404 }));
        const said = await until("two notifications", () => {
          const said = history("$_.Content.GetXml()");
          return /completed.*told\.zip/.test(said) && /failed.*failed\.zip/i.test(said) && said;
        });
        history("$h.Remove($_.Tag, $_.Group, 'QLDM.Desktop')");
        check(!(await windowPid()), "a notification brought a window");
      },
      async "a second click on the icon closes the panel"() {
        native(app.pid, "icon");
        await opened("Active downloads");
        const window = await processOf(help, place.programs);
        await sleep(500);
        native(app.pid, "icon");
        await closed("Active downloads");
        same(await processOf(help, place.programs), window);
      },
      async "a click on the icon opens the panel, and that the window"() {
        native(app.pid, "icon");
        const panel = await opened("Active downloads");
        await panel.wait(/^told\.zip, /, "Button");
        await picture("panel", panel);
        await panel.click("Open", { role: "Button" });
        await attach();
        await w.wait(/^told\.zip, /, "ListItem");
        await closed("Active downloads");
      },
      async "starting with Windows is written down, and taken back"() {
        const value = () => /REG_SZ\s+(.*\S)/.exec(spawnSync("reg", ["query", "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run", "/v", "QLDM"], { encoding: "utf8" }).stdout)?.[1];
        if (value()) return console.log("  (left out: the user's own copy starts with Windows)");
        await go("Settings");
        await w.click("Start with Windows");
        same(await until("the entry", value), `"${join(place.programs, "qldm-desktop.exe")}" --tray`);
        await w.click("Start with Windows");
        await until("the entry to go", () => !value());
      },
      async "a download from a browser brings the icon, not a window"() {
        await start(place, "--quit").ended;
        const said = await hand(web.url("from-browser.zip"), { held: undefined, at_once: true });
        check(said.id, JSON.stringify(said));
        await until("the file", () => has("from-browser.zip"));
        const icon = await until("the icon's program", () => processOf(help, place.programs, "qldm-desktop"));
        check(!(await windowPid()), "there is a window");
        await until("its notification", () => history("$_.Content.GetXml()"));
        history("$h.Remove($_.Tag, $_.Group, 'QLDM.Desktop')");
        app = { pid: icon };
      },
      async "the icon's menu ends it all"() {
        const pids = [app.pid, daemonPid()];
        native(app.pid, "icon-menu");
        await until("both to end", () => !pids.some(alive));
      },
    },
  };

  let failed = 0;
  const reports = [];
  for (const [name, body] of Object.entries(TESTS[group])) {
    if (flag("only") && !new RegExp(flag("only")).test(name)) continue;
    const began = Date.now();
    const mistakes = place.mistakes().length;
    try {
      await body();
      check(place.mistakes().length <= mistakes, `the window's log: ${place.mistakes().slice(mistakes)}`);
      console.log(`${group}: ok      ${name} (${((Date.now() - began) / 1000).toFixed(1)} s)`);
    } catch (e) {
      failed++;
      console.log(`${group}: FAILED  ${name}: ${e.message}`);
      let shown = "";
      try {
        const all = await windows(help, await windowPid());
        for (const [i, x] of all.entries()) await help.ask("picture", { window: x.id, file: join(PICTURES, `failed-${group}-${failed}-${i}.png`) });
        shown = (await Promise.all(all.map((x) => over(help, x.id).text()))).join("\n\n");
        writeFileSync(join(PICTURES, `failed-${group}-${failed}.txt`), shown);
        await w?.key("Escape");
      } catch {
      }
      reports.push(`${name}\n${e.stack}\n\n${shown}`.slice(0, 2500));
    }
  }
  if (failed) report(`${group}: ${failed} failed`, reports.join("\n\n----\n"));
  await Promise.all(givers.map((g) => g.end()));
  await place.cleanUp();
  help.close();
  web.close();
  newer?.close();
  return failed;
}

const PICTURES = join(fileURLToPath(new URL("../..", import.meta.url)), "target", "desktop-pictures");
mkdirSync(PICTURES, { recursive: true });
if (flag("group")) {
  const failed = await run(flag("group")).catch((e) => {
    report(flag("group"), e.stack);
    throw e;
  });
  process.exit(failed ? 1 : 0);
}

const putBack = keepRegistration();
const only = flag("only") ? [`--only=${flag("only")}`] : [];
const groups = (wanted.length ? wanted : Object.keys(GROUPS)).filter((g) => !GROUPS[g].skip);
const one = (g) => {
  const child = spawn(process.execPath, [fileURLToPath(import.meta.url), `--group=${g}`, ...only, ...(flag("pictures") ? ["--pictures"] : [])], { stdio: "inherit" });
  return new Promise((done) => child.once("exit", (code) => done([g, code])));
};
// Their reports are not shown while a window of another group is in front.
const alone = ["ask", "system"];
const waiting = groups.filter((g) => !alone.includes(g));
const results = [];
const inTurn = async () => {
  while (waiting.length) results.push(await one(waiting.shift()));
};
await Promise.all(Array.from({ length: Math.max(2, availableParallelism() >> 1) }, inTurn));
for (const g of alone.filter((g) => groups.includes(g))) results.push(await one(g));
// A window of another group that comes to the front closes menus and ends input. What fails then has to pass alone.
const failed = [];
for (const [g] of results.filter(([, code]) => code)) {
  if (!alone.includes(g) && groups.length > 1) {
    console.log(`${g}: again, without other windows`);
    if (!(await one(g))[1]) continue;
  }
  failed.push(g);
}
putBack();
console.log(failed.length ? `failed: ${failed.join(", ")}` : `all passed (${basename(PICTURES)} in target has the pictures)`);
process.exit(failed.length ? 1 : 0);
