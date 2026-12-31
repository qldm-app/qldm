// Tests of the macOS application.
//
//   node tests/desktop/mac.mjs /Applications/QLDM.app [--pictures FOLDER]
//
// The application is started as by a user, so it uses the home folder and the real registration. For this reason the
// tests only run on a computer of the continuous integration (CI is set), or with --here.

import { execFileSync, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { homedir, tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { report, sleep, until } from "../extension/browsers.mjs";

const [app, ...flags] = process.argv.slice(2);
if (!app) throw new Error("mac.mjs APPLICATION [--pictures FOLDER]");
if (!process.env.CI && !flags.includes("--here")) throw new Error("this would change the QLDM of this user, see mac.mjs");
const pictures = flags.includes("--pictures") && resolve(flags[flags.indexOf("--pictures") + 1]);
if (pictures) mkdirSync(pictures, { recursive: true });

const scratch = mkdtempSync(join(tmpdir(), "qldm-test-"));
const saved = join(scratch, "saved");
mkdirSync(saved);
const data = join(homedir(), "Library/Application Support/QLDM");
const programs = join(app, "Contents/MacOS");
const run = (file, args, more = {}) => spawnSync(file, args, { encoding: "utf8", timeout: 60_000, ...more });
const helper = join(scratch, "mac");
execFileSync("swiftc", ["-O", "-o", helper, fileURLToPath(new URL("mac.swift", import.meta.url))], { stdio: "inherit" });

const cli = (...args) => run(join(programs, "qldm"), args);
const list = () => JSON.parse(cli("queue", "list", "--json").stdout);
const pids = (name) => run("pgrep", ["-x", name]).stdout.split("\n").filter(Boolean).map(Number);
const names = ["qldm-desktop", "qldm-window", "qldmd"];
const running = () => names.flatMap((name) => pids(name).map((pid) => [name, pid]));
const everything = () => JSON.parse(run(helper, ["windows", "QLDM"]).stdout || "[]");
const windows = () => everything().filter((w) => w.level === 0);
const main = () => windows().find((w) => w.width >= 700);
const picture = (name) => pictures && run("screencapture", ["-x", "-t", "png", join(pictures, `${name}.png`)]);
const start = (...args) => {
  const done = run("open", args.length ? args : [app]);
  if (done.status) throw new Error(`open: ${done.stderr}`);
};
const canType = run(helper, ["trusted"]).stdout.trim() === "true";
console.log(`macOS ${run("sw_vers", ["-productVersion"]).stdout.trim()} on ${process.arch}, keys and clicks ${canType ? "allowed" : "not allowed"}`);

const file = randomBytes(5_000_000);
const digest = (bytes) => createHash("sha256").update(bytes).digest("hex");
const site = createServer((req, res) => res.writeHead(200, { "content-length": file.length, "content-type": "application/zip" }).end(file));
await new Promise((done) => site.listen(0, "127.0.0.1", done));
const address = (name) => `http://127.0.0.1:${site.address().port}/${name}`;

const tests = {
  async "the bundle is complete and signed"() {
    const checked = run("codesign", ["--verify", "--deep", "--strict", "--verbose=2", app]);
    if (checked.status) throw new Error(checked.stderr);
    for (const name of [...names, "qldm", "qldm-host"]) {
      const kinds = run("lipo", ["-archs", join(programs, name)]).stdout.trim().split(" ").sort().join(" ");
      if (kinds !== "arm64 x86_64") throw new Error(`${name}: ${kinds}`);
    }
  },
  async "the window opens"() {
    mkdirSync(data, { recursive: true, mode: 0o700 });
    writeFileSync(join(data, "desktop.json"), '{ "welcomed": true, "offer_browsers": false }');
    start();
    await until("the window", main, 40_000);
    await until("the service", () => pids("qldmd").length);
    await sleep(2500);
    picture("window");
  },
  async "the window shows its texts"() {
    const file = join(scratch, "window.png");
    run("screencapture", ["-x", "-o", "-l", String(main().id), file]);
    const { stdout, stderr } = run(helper, ["read", file]);
    const missing = ["Downloads", "Completed", "Queues", "Settings", "Paste a link"].filter((text) => !stdout.includes(text));
    if (missing.length) throw new Error(`not found: ${missing.join(", ")}\n${stdout}${stderr}`);
  },
  async "there is an icon in the menu bar"() {
    if (!canType) return "skipped";
    const [icon] = await until("the icon", () => {
      const all = JSON.parse(run(helper, ["icons", String(pids("qldm-desktop")[0])]).stdout || "[]");
      return all.length && all[0].width > 0 && all;
    });
    const middle = [icon.x + icon.width / 2, icon.y + icon.height / 2].map(String);
    const before = everything().length;
    run(helper, ["click", ...middle]);
    await until("the small window", () => everything().length > before);
    await sleep(1200);
    picture("panel");
    run(helper, ["key", "53"]); // Escape
    await until("the small window to close", () => everything().length === before);
    run(helper, ["click", ...middle, "right"]);
    await sleep(1200);
    picture("menu");
    run(helper, ["key", "53"]);
  },
  async "only the user can read the data"() {
    for (const [path, mode] of [[data, 0o700], [join(data, "qldmd.sock"), 0o600], [join(data, "secrets.key"), 0o600]]) {
      if ((statSync(path).mode & 0o777) !== mode) throw new Error(`${path}: ${(statSync(path).mode & 0o777).toString(8)}`);
    }
  },
  async "a download is saved and marked for Gatekeeper"() {
    const answer = cli("queue", "add", address("one.zip"), "--dir", saved);
    if (answer.status) throw new Error(answer.stderr);
    const one = join(saved, "one.zip");
    await until("the file", () => existsSync(one));
    if (digest(readFileSync(one)) !== digest(file)) throw new Error("the file is different");
    const mark = run("xattr", ["-p", "com.apple.quarantine", one]).stdout;
    if (!/^0081;[0-9a-f]{8};QLDM;/.test(mark)) throw new Error(`com.apple.quarantine: ${mark}`);
    await sleep(1200);
    picture("finished");
  },
  async "links are handed over by macOS"() {
    const before = pids("qldm-desktop").join();
    start("-a", app, "magnet:?xt=urn:btih:00000000000000000000000000000000000000ff&dn=Charts");
    await sleep(3000);
    picture("magnet");
    if (pids("qldm-desktop").join() !== before) throw new Error("it was started twice");
    const log = join(data, "windows.log");
    if (existsSync(log) && /panick/.test(readFileSync(log, "utf8"))) throw new Error(readFileSync(log, "utf8"));
  },
  async "it can become the application for magnet links"() {
    // The commands `offer` and `make default` of the settings page
    const done = cli("torrent", "offer");
    if (done.status) throw new Error(done.stderr);
    await until("the registration", () => run(helper, ["handler", "magnet:?xt=urn:btih:00"]).stdout.trim() === app);
  },
  async "yt-dlp and QuickJS run"() {
    for (const p of ["yt-dlp/yt-dlp", "qjs"]) {
      const { status, stdout, stderr } = run(join(app, "Contents/Resources/video", p), ["--version"]);
      if (status || !/^v?\d/.test(stdout)) throw new Error(`${p}: ${status} ${stdout} ${stderr}`);
    }
  },
  async "a browser reaches the service"() {
    const folder = join(homedir(), "Library/Application Support/Google/Chrome/NativeMessagingHosts");
    const manifest = JSON.parse(readFileSync(join(folder, "qldm.host.json"), "utf8"));
    if (manifest.path !== join(programs, "qldm-host")) throw new Error(manifest.path);
    const message = Buffer.from(JSON.stringify({ type: "hello" }));
    const length = Buffer.alloc(4);
    length.writeUInt32LE(message.length);
    const { stdout } = run(manifest.path, [manifest.allowed_origins[0]], { input: Buffer.concat([length, message]), encoding: "buffer" });
    const reply = JSON.parse(stdout.subarray(4));
    if (!reply.ok || !reply.running) throw new Error(JSON.stringify(reply));
  },
  async "it can start at login"() {
    const entry = join(homedir(), "Library/LaunchAgents/io.github.qldm-app.qldm.plist");
    if (existsSync(entry) && run("plutil", ["-lint", entry]).status) throw new Error("the entry is not valid");
  },
  async "closing the window keeps it running"() {
    if (!canType) return "skipped";
    run("osascript", ["-e", `tell application "${app}" to activate`]);
    await sleep(500);
    run(helper, ["key", "13", "cmd"]);
    await until("the window to close", () => !main());
    await sleep(1000);
    if (!pids("qldm-desktop").length || !pids("qldmd").length) throw new Error("it ended");
    picture("closed");
  },
  async "opening it again shows the window"() {
    start();
    await until("the window", main);
  },
  async "after a crash it starts again"() {
    for (const [, pid] of running()) process.kill(pid, "SIGKILL");
    await until("the end", () => !running().length);
    start();
    await until("the window", main);
    if (!list().length) throw new Error("the list is empty");
  },
  async "after an update the new version takes over"() {
    const before = running().map(([, pid]) => pid);
    spawnSync("sh", ["-c", `'${join(programs, "qldm-desktop")}' --restart > /dev/null 2>&1 &`]);
    await until("the restart", () => main() && running().every(([, pid]) => !before.includes(pid)));
    await until("the service", () => pids("qldmd").length);
  },
  async "it ends completely"() {
    const { status } = run(join(programs, "qldm-desktop"), ["--quit"]);
    if (status) throw new Error(`exit code ${status}`);
    await until("the end", () => !running().length);
  },
};

let failed = 0;
for (const [name, body] of Object.entries(tests)) {
  const began = Date.now();
  try {
    const how = (await body()) ?? "ok";
    console.log(`${how.padEnd(7)} ${name} (${((Date.now() - began) / 1000).toFixed(1)} s)`);
  } catch (e) {
    failed++;
    const logs = ["qldmd.log", "windows.log"].map((f) => join(data, f)).filter(existsSync);
    const more = [
      `running: ${running().join(" ")}`,
      `windows: ${run(helper, ["windows", "QLDM"]).stdout.trim()}`,
      ...logs.map((f) => readFileSync(f, "utf8").split("\n").slice(-8).join("\n")),
    ].join("\n");
    console.log(`FAILED  ${name}: ${e.message}\n${more}`);
    picture(`failed-${failed}`);
    report(name, `${e.stack}\n${more}`);
  }
}
for (const [, pid] of running()) process.kill(pid);
site.close();
site.closeAllConnections();
rmSync(scratch, { recursive: true, force: true });
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
