// Tests of the Linux packages on a virtual screen.
//
//   dbus-run-session -- xvfb-run -a -s "-screen 0 1400x900x24" node tests/desktop/linux.mjs PROGRAM [--pictures]
//
// PROGRAM is an AppImage or the qldm-desktop of an extracted or installed package. Requires openbox, xdotool and, for
// pictures, ImageMagick. The tests use a home folder of their own.

import { spawn, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { report, sleep, until } from "../extension/browsers.mjs";

const [given, ...flags] = process.argv.slice(2);
if (!given) throw new Error("linux.mjs PROGRAM [--pictures]");
const program = resolve(given);
const image = program.endsWith(".AppImage");
const installed = program.startsWith("/usr/");
const home = mkdtempSync(join(tmpdir(), "qldm-home-"));
const data = join(home, ".local/share/qldm");
const env = { ...process.env, HOME: home };
for (const v of ["QLDM_DATA", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY"]) delete env[v];
mkdirSync(join(home, ".mozilla"));
mkdirSync(join(home, "Downloads"));
mkdirSync(data, { recursive: true });
writeFileSync(join(data, "desktop.json"), '{ "welcomed": true, "offer_browsers": false }');

const run = (file, args, more = {}) => spawnSync(file, args, { env, encoding: "utf8", timeout: 40_000, ...more });
const start = (...args) => spawn(program, args, { env, stdio: "ignore", detached: true }).unref();
const cli = (...args) => (image ? run(program, ["--cli", ...args]) : run(join(dirname(program), "qldm"), args));
const list = () => JSON.parse(cli("queue", "list", "--json").stdout);
/// Programs of this test, recognized by their home folder.
const running = () =>
  readdirSync("/proc").flatMap((pid) => {
    try {
      const name = basename(readlinkSync(`/proc/${pid}/exe`));
      return name.startsWith("qldm") && readFileSync(`/proc/${pid}/environ`, "utf8").includes(`HOME=${home}\0`) ? [[name, Number(pid)]] : [];
    } catch {
      return [];
    }
  });
const isRunning = (name) => running().some(([n]) => n === name);
const windows = () => run("xdotool", ["search", "--onlyvisible", "--class", "qldm"]).stdout.split("\n").filter(Boolean);
const picture = (name) => flags.includes("--pictures") && run("import", ["-window", "root", `${process.cwd()}/target/linux-${name}.png`]);

const file = randomBytes(5_000_000);
const digest = (bytes) => createHash("sha256").update(bytes).digest("hex");
const site = createServer((req, res) => res.writeHead(200, { "content-length": file.length, "content-type": "application/zip" }).end(file));
await new Promise((done) => site.listen(0, "127.0.0.1", done));
const address = (name) => `http://127.0.0.1:${site.address().port}/${name}`;

const tests = {
  async "the window opens"() {
    start();
    await until("the window", () => windows().length);
    await until("the service", () => isRunning("qldmd"));
    await sleep(1500);
    picture("window");
  },
  async "the desktop knows the application"() {
    const entry = installed ? "/usr/share/applications/qldm.desktop" : join(home, ".local/share/applications/qldm.desktop");
    const text = readFileSync(entry, "utf8");
    const exec = /^Exec=(.*)$/m.exec(text)[1];
    const expected = installed ? "qldm-desktop %u" : `"${program}" %u`;
    if (exec !== expected) throw new Error(`Exec=${exec}`);
    const icons = installed ? "/usr/share" : join(home, ".local/share");
    if (!existsSync(join(icons, "icons/hicolor/256x256/apps/qldm.png"))) throw new Error("the icon is missing");
    if (installed && existsSync(join(home, ".local/share/applications/qldm.desktop"))) throw new Error("there is a second entry");
  },
  async "only the user can read the data"() {
    for (const [path, mode] of [[data, 0o700], [join(data, "qldmd.sock"), 0o600]]) {
      if ((statSync(path).mode & 0o777) !== mode) throw new Error(`${path}: ${(statSync(path).mode & 0o777).toString(8)}`);
    }
  },
  async "a download is saved"() {
    const answer = cli("queue", "add", address("one.zip"), "--dir", join(home, "Downloads"));
    if (answer.status) throw new Error(answer.stderr);
    const saved = join(home, "Downloads", "one.zip");
    await until("the file", () => existsSync(saved));
    if (digest(readFileSync(saved)) !== digest(file)) throw new Error("the file is different");
    await sleep(700);
    picture("finished");
  },
  async "a second start hands its link over"() {
    start(address("two.zip"));
    // The link is in the search field, where it can be changed before it is added.
    await sleep(1500);
    picture("link");
    run("xdotool", ["key", "Return"]);
    await until("the download", () => list().some((d) => d.url === address("two.zip")));
    if (running().filter(([n]) => n === "qldm-desktop").length !== 1) throw new Error("it runs twice");
  },
  async "yt-dlp and QuickJS run"() {
    const parent = running().find(([n]) => n === "qldmd")[1];
    const folder = join(dirname(readlinkSync(`/proc/${parent}/exe`)), "video");
    for (const p of ["yt-dlp/yt-dlp", "qjs"]) {
      const { status, stdout } = run(join(folder, p), ["--version"]);
      if (status || !/^v?\d/.test(stdout)) throw new Error(`${p}: ${status} ${stdout}`);
    }
  },
  async "a browser reaches the service"() {
    const manifest = JSON.parse(readFileSync(join(home, ".mozilla/native-messaging-hosts/qldm.host.json"), "utf8"));
    if (existsSync(join(home, ".config/google-chrome")) && !existsSync("/usr/bin/google-chrome")) throw new Error("there is a folder for a browser that is not installed");
    const message = Buffer.from(JSON.stringify({ type: "hello" }));
    const length = Buffer.alloc(4);
    length.writeUInt32LE(message.length);
    const { stdout } = run(manifest.path, ["qldm.host.json", manifest.allowed_extensions[0]], { input: Buffer.concat([length, message]), encoding: "buffer" });
    const reply = JSON.parse(stdout.subarray(4));
    if (!reply.ok || !reply.running) throw new Error(JSON.stringify(reply));
    if (!existsSync(join(data, "browsers/Firefox.seen"))) throw new Error("the browser is unknown");
  },
  async "closing the window keeps it running"() {
    for (const w of windows()) run("xdotool", ["windowactivate", "--sync", w, "key", "alt+F4"]);
    await until("the window to close", () => !windows().length);
    await sleep(1000);
    if (!isRunning("qldm-desktop") || !isRunning("qldmd")) throw new Error("it ended");
    start();
    await until("the window", () => windows().length);
  },
  async "after a crash it starts again"() {
    for (const [, pid] of running()) process.kill(pid, "SIGKILL");
    await until("the end", () => !running().length);
    start("--tray");
    await until("the start", () => isRunning("qldm-desktop") && isRunning("qldmd"));
    if (!list().length) throw new Error("the list is empty");
  },
  ...(image && {
    async "after an update the new version takes over"() {
      const before = running().map(([, pid]) => pid);
      start("--restart");
      await until("the restart", () => windows().length && running().every(([, pid]) => !before.includes(pid)));
      await until("the service", () => isRunning("qldmd"));
    },
  }),
  async "it ends completely"() {
    const { status } = run(program, ["--quit"]);
    if (status) throw new Error(`exit code ${status}`);
    await until("the end", () => !running().length);
    if (image) await until("the AppImage to be unmounted", () => !readFileSync("/proc/mounts", "utf8").includes(basename(program)));
  },
};

const manager = spawn("openbox", [], { env, stdio: "ignore" });
let failed = 0;
for (const [name, body] of Object.entries(tests)) {
  const began = Date.now();
  try {
    await body();
    console.log(`ok      ${name} (${((Date.now() - began) / 1000).toFixed(1)} s)`);
  } catch (e) {
    failed++;
    const logs = ["qldmd.log", "windows.log"].map((f) => join(data, f)).filter(existsSync);
    const more = [`running: ${running().join(" ")}`, ...logs.map((f) => readFileSync(f, "utf8").split("\n").slice(-8).join("\n"))].join("\n");
    console.log(`FAILED  ${name}: ${e.message}\n${more}`);
    picture("failed");
    report(name, `${e.stack}\n${more}`);
  }
}
for (const [, pid] of running()) process.kill(pid);
manager.kill();
site.close();
site.closeAllConnections();
rmSync(home, { recursive: true, force: true });
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
