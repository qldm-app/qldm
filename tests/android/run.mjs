// Tests the Android app on the connected emulator, with a local server.
//   node tests/android/run.mjs FILE.apk [--only=PATTERN]
// Requires adb in ANDROID_HOME. Refuses to run on a real phone, because it removes the app and its list.

import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { hostname } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { giver } from "../desktop/give.mjs";
import { content, digest, film, site, zip } from "../desktop/site.mjs";
import { report, sleep, until } from "../extension/browsers.mjs";

const MB = 1 << 20;
const APP = "app.qldm";
const TARGET = fileURLToPath(new URL("../../target", import.meta.url));
const PICTURES = join(TARGET, "android-pictures");
const apk = process.argv[2];
const only = process.argv.find((a) => a.startsWith("--only="))?.slice(7) ?? "";

const adb = (...args) => execFileSync(join(process.env.ANDROID_HOME, "platform-tools", "adb"), args, { maxBuffer: 64 * MB, stdio: ["ignore", "pipe", "pipe"] });
const shell = (command) => adb("shell", command).toString().replaceAll("\r", "").trim();
if (!shell("getprop ro.kernel.qemu || true").includes("1") && !shell("getprop ro.boot.qemu || true").includes("1")) throw new Error("this is not an emulator");

// An empty folder on the computer, also if an earlier run was stopped
function folder(name) {
  const dir = join(TARGET, "android-files", name);
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  return dir;
}

const plain = (text) => text.replace(/&#(\d+);/g, (_, n) => String.fromCodePoint(n)).replaceAll("&quot;", '"').replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&amp;", "&").replace(/[\u200e\u2066-\u2069]/g, "");
// Elements with text. The system reports nothing while the content is moving.
function read() {
  let xml = "";
  try {
    xml = adb("exec-out", "uiautomator dump /dev/tty 2>/dev/null").toString();
  } catch {}
  const shown = [...xml.matchAll(/<node [^>]*>/g)].flatMap(([node]) => {
    const value = (name) => plain(new RegExp(` ${name}="([^"]*)"`).exec(node)?.[1] ?? "");
    const [left, top, right, bottom] = value("bounds").match(/\d+/g)?.map(Number) ?? [];
    const text = value("text") || value("content-desc");
    return text && bottom > top ? [{ text, x: (left + right) >> 1, y: (top + bottom) >> 1 }] : [];
  });
  // On a slow computer, the system itself can be late. The same message about QLDM stays and fails the test.
  const button = shown.some((e) => /^(?!QLDM).* isn['’]t responding$/.test(e.text)) && shown.find((e) => e.text === "Wait");
  if (!button) return shown;
  shell(`input tap ${button.x} ${button.y}`);
  return [];
}
const fits = (e, text) => (text instanceof RegExp ? text.test(e.text) : e.text === text);
const wait = (text, ms) => until(text, () => read().findLast((e) => fits(e, text)), ms);
const tap = async (text) => {
  const { x, y } = await wait(text);
  shell(`input tap ${x} ${y}`);
  await sleep(500);
};
/** Moves a finger between two heights of the screen. */
const swipe = (from, to, ms = 200) => {
  const [width, height] = shell("wm size").match(/\d+/g).slice(-2).map(Number);
  const at = (part) => `${width >> 1} ${Math.round(height * part)}`;
  shell(`input swipe ${at(from)} ${at(to)} ${ms}`);
};
/** Scrolls down to a text and taps it. */
const find = async (text) => {
  for (let i = 0; i < 25 && !read().some((e) => fits(e, text)); i++) {
    swipe(0.58, 0.38, 400);
    await sleep(700);
  }
  await tap(text);
};
/** Types a text in short parts, because Android drops the keys of a command after 10 seconds. A slow device can show them late. */
const type = async (field, text) => {
  const isThere = () => read().some((e) => e.text === text || /^•+$/.test(e.text));
  for (let i = 0; i < 3; i++) {
    await tap(field);
    shell(text.match(/.{1,8}/g).map((part) => `input text '${part}'`).join("; "));
    try {
      return await until("the text", isThere, 15_000);
    } catch {
      clear(text.length);
    }
  }
  throw new Error(`"${text}" cannot be typed`);
};
/** Clears both sides of the cursor. */
const clear = (length = 40) => shell(`input keyevent ${"DEL ".repeat(length + 20)}${"FORWARD_DEL ".repeat(length + 20)}`);
/** Types a text in place of the one in the field. */
const replace = async (field, text) => {
  await tap(field);
  clear();
  await type(field, text);
};
/** Runs steps on a page of the settings, and returns to the downloads. */
const settings = async (page, steps) => {
  await tap("Settings");
  await tap(page);
  await steps();
  await tap("Back");
  await tap("Downloads");
  await wait("Add download");
};
const picture = (name) => writeFileSync(join(PICTURES, `${name}.png`), adb("exec-out", "screencap -p"));
const open = () => shell(`am start -n ${APP}/.MainActivity`);
const home = () => shell("input keyevent HOME");
const sum = (name) => shell(`sha256sum '/sdcard/Download/${name}' 2>/dev/null || true`).split(" ")[0];
const check = (ok, why) => {
  if (!ok) throw new Error(why);
};

const web = await site();
const port = new URL(web.url("x")).port;
const share = async (name, options) => {
  // Inner quotation marks are for the shell of the device.
  shell(`am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT '${web.url(name, options)}' -n ${APP}/.MainActivity`);
  await wait("New download");
  await wait(name);
};
const download = async (name, options) => {
  await share(name, options);
  await tap("Download");
};
const arrives = (name, size, saved = name) => until(`${saved} to be complete`, () => sum(saved) === digest(content(name, size)), 90_000);
const requests = (name) => web.asked.filter((a) => a.name === name).length;

const tests = {
  async "a shared link is downloaded with several connections"() {
    await share("shared.bin", { size: 40 * MB, rate: 2 * MB });
    picture("confirmation");
    check(!sum("shared.bin"), "the file is there before the confirmation");
    await tap("Download");
    await wait(/^.+ of 40\.0 MB$/);
    picture("downloading");
    await arrives("shared.bin", 40 * MB);
    const ranges = web.asked.filter((a) => a.name === "shared.bin" && a.range);
    check(new Set(ranges.map((a) => a.range)).size > 1, `only one connection: ${JSON.stringify(ranges)}`);
  },
  async "a file with the same name is kept"() {
    const before = sum("shared.bin");
    await download("shared.bin", { size: 2 * MB });
    await arrives("shared.bin", 2 * MB, "shared (2).bin");
    check(sum("shared.bin") === before, "the other file has changed");
  },
  async "a completed file is opened, shared and downloaded again"() {
    await wait("Add download");
    const pid = shell(`pidof ${APP}`);
    await download("picture.jpg", { size: 2 * MB });
    // Pictures have their own folder.
    await arrives("picture.jpg", 2 * MB, "Images/picture.jpg");
    for (const button of ["Open", "Share"]) {
      await tap("picture.jpg");
      await tap(button);
      await until("another app", () => !shell("dumpsys activity activities | grep -m1 ResumedActivity").includes(`${APP}/`));
      check(shell(`pidof ${APP} || true`) === pid, `the app has crashed: ${button}`);
      shell("input keyevent BACK");
      open();
      await wait("Folder");
      shell("input keyevent BACK");
      await until("the details to close", () => !read().some((e) => e.text === "Folder"));
    }
    await tap("picture.jpg");
    await tap("Download again");
    await wait("New download");
    shell("input keyevent BACK");
    await wait("Add download");
    check(shell(`pidof ${APP} || true`) === pid, "the app has crashed");
  },
  async "the video of a web page is found and downloaded"() {
    if (shell("getprop ro.product.cpu.abilist64") === "") return;
    // Only yt-dlp understands this player.
    const address = web.url("harbor.mp4", { film: "picture", size: 3 * MB });
    web.html.set("watch", `<!doctype html><title>Harbor</title><div id="p"></div><script>jwplayer("p").setup({ file: "${address}", title: "Harbor at night" });</script>`);
    shell(`am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT '${web.url("watch")}' -n ${APP}/.MainActivity`);
    await tap("Find videos on this page");
    await wait("Quality", 60_000);
    picture("video");
    await replace("Name", "Harbor");
    shell("input keyevent BACK");
    await tap("Download");
    await until("the video", () => sum("Videos/Harbor.mp4") === digest(film("picture", "harbor.mp4", 3 * MB)), 60_000);
  },
  async "the downloads of a playlist are one row, which can be opened"() {
    if (shell("getprop ro.product.cpu.abilist64") === "") return;
    const names = ["Ebb", "Flood", "Slack"];
    const videos = names.map((name) => `<div id="${name}"></div><video src="${web.url(`${name}.mp4`, { film: "picture", size: 3 * MB, ...(name === "Slack" ? { hold: "" } : {}) })}"></video>`);
    web.html.set("coast", `<!doctype html><title>Coast lectures</title>${videos.join("")}`);
    shell(`am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT '${web.url("coast")}' -n ${APP}/.MainActivity`);
    await tap("Find videos on this page");
    await wait("Coast lectures", 60_000);
    picture("playlist");
    await tap("Download 3 videos");
    await wait(/^2 of 3 completed/, 90_000);
    const isShown = (text) => read().some((e) => fits(e, text));
    check(!isShown(/^.*Coast lectures.*\.mp4$/), "the videos are shown outside of the playlist");
    picture("group");
    await tap("Coast lectures");
    const rows = () => read().filter((e) => /^\d+ - Coast lectures/.test(e.text)).length;
    await until("three videos", () => rows() === 3);
    picture("group open");
    await tap(/^Completed/);
    await until("two videos", () => rows() === 2);
    await wait(/^2 of 3 completed/);
    await tap("Failed");
    await until("no playlist", () => !isShown("Coast lectures"));
    await tap("All");
    web.release("Slack.mp4");
    await wait(/^3 of 3 completed/, 60_000);
    await tap("Coast lectures");
    await until("the videos to be hidden", () => rows() === 0);
  },
  async "pause stops the transfer, and resume continues it"() {
    await download("pause.bin", { size: 30 * MB, rate: 300_000 });
    await wait(/^.+ of 30\.0 MB$/);
    await wait(/^[\d.]+ .B\/s$/);
    await tap("Pause");
    await wait(/^Paused, .+ of 30\.0 MB$/);
    await sleep(1000);
    const before = requests("pause.bin");
    await sleep(3000);
    check(requests("pause.bin") === before, "the server was asked while paused");
    await tap("Resume");
    await arrives("pause.bin", 30 * MB);
  },
  async "a rule for a site limits its downloads"() {
    await settings("Network", async () => {
      await find("Add site");
      await type("Site", "http://127.0.0.1/files");
      // The form moves when the keyboard closes.
      shell("input keyevent BACK");
      await sleep(700);
      await tap("No limit");
      await tap("512 KB/s");
      picture("site");
      await tap("Save");
      await wait("up to 512 KB/s");
    });
    const began = Date.now();
    await download("rule.bin", { size: 4 * MB });
    await arrives("rule.bin", 4 * MB);
    const seconds = (Date.now() - began) / 1000;
    check(seconds > 6, `4 MB took only ${seconds} s`);
    await settings("Network", async () => {
      await find("127.0.0.1");
      await tap("Remove");
      await until("the rule to be removed", () => !read().some((e) => e.text === "127.0.0.1"));
    });
  },
  async "an exception downloads without confirmation"() {
    await share("asked.bin", { size: 2 * MB });
    await tap("Don't ask again for");
    await tap("bin files from 127.0.0.1");
    await tap("Download");
    await arrives("asked.bin", 2 * MB);
    shell(`am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT '${web.url("direct.bin", { size: 2 * MB })}' -n ${APP}/.MainActivity`);
    await arrives("direct.bin", 2 * MB);
    await settings("Confirmation", async () => {
      await wait("bin files from 127.0.0.1");
      await tap("Remove");
      await wait(/^Select “Don't ask again for”/);
    });
  },
  async "downloads use the proxy"() {
    await settings("Network", async () => {
      await find("System settings");
      await tap("HTTP proxy");
      await type("Proxy address", `127.0.0.1:${port}`);
      await tap("Save");
      await wait(`127.0.0.1:${port}`);
    });
    // This name does not exist, so only the proxy can answer.
    const url = new URL(web.url("proxy.bin", { size: 2 * MB }));
    url.host = "files.invalid";
    shell(`am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT '${url}' -n ${APP}/.MainActivity`);
    await wait("New download");
    await tap("Download");
    await arrives("proxy.bin", 2 * MB);
    await settings("Network", async () => {
      await find("HTTP proxy");
      await tap("System settings");
      await until("the proxy to be off", () => !read().some((e) => e.text === "Proxy address"));
    });
  },
  async "the settings are exported and imported"() {
    shell("rm -f /sdcard/Download/QLDM*.json");
    await download("saved.bin", { size: MB });
    await arrives("saved.bin", MB);
    await settings("General", async () => {
      await find("Export…");
      await tap(/^save$/i);
      await wait(/^Settings and .+ exported\.$/);
      const saved = JSON.parse(shell("cat /sdcard/Download/QLDM*.json"));
      check(saved.settings.max_active === 5 && saved.downloads.length > 0 && !("proxy_password" in saved.settings), "the backup is not complete");
      for (let i = 0; i < 2; i++) swipe(0.38, 0.79);
      await sleep(700);
      await tap("5");
      await tap("8");
      await wait("8");
      await find("Import…");
      await tap(/^QLDM .+\.json$/);
      await wait(/^Settings and .+ imported\.$/);
      for (let i = 0; i < 2; i++) swipe(0.38, 0.79);
      await wait("5");
    });
  },
  async "downloads change their place in the queue"() {
    await settings("General", async () => {
      await tap("5");
      await tap("1");
    });
    for (const name of ["first.bin", "second.bin", "third.bin"]) {
      await share(name, { size: 4 * MB, hold: "" });
      await tap("Download later");
    }
    await tap("third.bin");
    await find("Move up");
    await wait("2 of 3");
    await tap("Move to bottom");
    await wait("3 of 3");
    await tap("Move to top");
    await wait("1 of 3");
    shell("input keyevent BACK");
    await tap("Resume all");
    web.release("third.bin");
    await arrives("third.bin", 4 * MB);
    web.release("first.bin");
    web.release("second.bin");
    check(!sum("second.bin"), "the order has no effect");
    await arrives("second.bin", 4 * MB);
    await settings("General", async () => {
      await tap("1");
      await tap("5");
    });
  },
  async "a user name and password can be entered later"() {
    await share("secret.bin", { size: 3 * MB, user: "ali:top secret" });
    await tap("Download");
    await wait("The site requires a user name and password.");
    await tap("secret.bin");
    await tap("Sign in…");
    await type("User name", "ali");
    await type("Password", "top%ssecret");
    picture("sign in");
    await tap("Sign in");
    await arrives("secret.bin", 3 * MB);
    shell("input keyevent BACK");
  },
  async "an expired link is replaced, and a mirror helps"() {
    await share("link.bin", { size: 30 * MB, rate: 400_000, link: "old" });
    await tap("Download");
    await wait(/^.+ of 30\.0 MB$/);
    await wait(/^[\d.]+ .B\/s$/);
    web.expire("old");
    await tap("Pause");
    await tap("link.bin");
    await find("Update link…");
    await type("Link", web.url("link.bin", { size: 30 * MB, rate: 400_000, link: "new" }));
    await tap(/^Resume$/);
    await until("the new link to be used", () => web.asked.some((a) => a.link === "new"));
    await find("Mirrors");
    await type("Link to the same file on another server", web.url("link.bin", { size: 30 * MB, link: "mirror" }).replace("127.0.0.1", "localhost"));
    await tap("Add");
    await wait(/connections?$|^Ready$/);
    picture("mirrors");
    await tap("Close");
    await arrives("link.bin", 30 * MB);
    check(web.asked.some((a) => a.link === "mirror"), "the mirror was not used");
    await find("Link updated");
    for (let i = 0; i < 2 && read().some((e) => e.text === "History"); i++) shell("input keyevent BACK");
  },
  async "a queue starts at the time of the schedule while the app is closed"() {
    const clock = (time) => shell(`cmd alarm set-time ${time}`);
    const began = Date.now();
    const local = new Date(Number(shell("date +%s")) * 1000);
    try {
      shell("settings put global auto_time 0");
      await tap("Queues");
      await tap("Schedule");
      await tap("Run a queue");
      await wait("23:00");
      await tap("Back");
      await wait(/Runs at the scheduled times/);
      await tap("Downloads");
      // The device can have another time zone than this computer.
      const [hour, minute, second] = shell("date +%H:%M:%S").split(":").map(Number);
      const wait23 = (22 * 3600 + 57 * 60 - (hour * 3600 + minute * 60 + second) + 86400) % 86400;
      clock(local.getTime() + Date.now() - began + wait23 * 1000);
      await download("night.bin", { size: 20 * MB, rate: 500_000 });
      await wait(/^Waiting for the scheduled time/);
      home();
      await sleep(3000);
      const before = requests("night.bin");
      shell(`am kill ${APP}`);
      await until("the app to end", () => !shell(`pidof ${APP} || true`));
      shell("dumpsys battery unplug; cmd deviceidle enable all >/dev/null; cmd deviceidle force-idle");
      await sleep(5000);
      check(requests("night.bin") === before && !shell(`pidof ${APP} || true`), "the app runs before the time");
      await until("the queue to start", () => requests("night.bin") > before, 220_000);
      await arrives("night.bin", 20 * MB);
    } finally {
      shell("cmd deviceidle unforce; dumpsys battery reset");
      clock(local.getTime() + Date.now() - began);
      shell("settings put global auto_time 1");
      // The other tests would wait for the time as well.
      open();
      await tap("Queues");
      await tap("Schedule");
      await tap("Remove rule");
      await tap("Back");
      await tap("Downloads");
    }
  },
  async "the links of a page, and several links, are selected and downloaded"() {
    const link = (name) => web.url(name, { size: 2 * MB });
    web.html.set("tides", `<!doctype html><title>Tides</title><a href="${link("north.csv")}">North coast</a> <a href="${link("south.csv")}">South coast</a> <a href="/about">About</a>`);
    shell(`am start -a android.intent.action.SEND -t text/plain --es android.intent.extra.TEXT '${web.url("tides")}' -n ${APP}/.MainActivity`);
    await tap("Links on 127.0.0.1");
    await wait("South coast");
    check(!read().some((e) => e.text === "about"), "a link to a web page is shown as a file");
    await tap("south.csv");
    picture("links of a page");
    await tap("Download 1 file");
    await arrives("south.csv", 2 * MB, "Documents/south.csv");
    check(!sum("Documents/north.csv"), "a file was downloaded that is not selected");

    await tap("Add download");
    await type("Link", `http://127.0.0.1:${port}/reef[08-10].bin`);
    shell("input keyevent BACK");
    await tap("Download 3 files");
    await wait("3 links");
    await tap("reef09.bin");
    await tap("Download 2 files");
    await arrives("reef08.bin", 100_000);
    await arrives("reef10.bin", 100_000);
    check(!sum("reef09.bin"), "a file was downloaded that is not selected");
  },
  // The emulator has no second device, so the app controls itself. A later test excludes this address for ten minutes.
  async "the app controls another device"() {
    await settings("Other devices", async () => {
      await tap("Control from other devices");
      await wait(/^http:\/\/[\d.]+:\d+$/);
    });
    try {
      // The link of the page that the other device shows in the browser
      shell(`am start -a android.intent.action.VIEW -d qldm://127.0.0.1:8130 ${APP}`);
      await wait("127.0.0.1:8130");
      await tap("Connect");
      const pin = (await wait(/^\d{3} \d{3}$/)).text.replace(" ", "");
      shell("input keyevent BACK");
      await type("PIN", pin === "123456" ? "654321" : "123456");
      await tap("Connect");
      await wait("The PIN is wrong.");
      await type("PIN", pin);
      picture("remote-pin");
      await tap("Connect");
      await wait("No active downloads");
      await tap("Add download");
      await type("Link", web.url("remote.bin", { size: 40 * MB, rate: MB }));
      shell("input keyevent BACK");
      await tap("Download");
      await wait(/^.+ of 40\.0 MB$/);
      picture("remote");
      await tap("Pause");
      await wait(/^Paused, /);
      await tap("Resume");
      await tap("Completed");
      await wait("remote.bin", 90_000);
      await tap("remote.bin");
      await tap("Save to this device");
      await arrives("remote.bin", 40 * MB, "remote (2).bin");
      check((await wait("Back")) && sum("remote.bin") === sum("remote (2).bin"), "the saved file is wrong");
      await tap("Back");
      await tap("Settings");
      shell(`am start -a android.intent.action.VIEW -d qldm://127.0.0.1:8130 ${APP}`);
      await wait("Completed");
      await tap("Back");
      await tap("Other devices");
      picture("remote-menu");
      shell("input keyevent BACK");
    } finally {
      await settings("Other devices", async () => {
        await tap("Rename");
        await replace("Name", "Laptop");
        picture("remote-name");
        await tap("Save");
        await wait("Laptop");
        await wait(/^127\.0\.0\.1:8130, Controlled from this device/);
        await tap("Remove");
        await find("Remove");
        await find("No devices are connected.");
        swipe(0.38, 0.79);
        await sleep(700);
        await tap("Control from other devices");
      });
    }
  },
  async "the device helps a computer with a download"() {
    const data = folder("computer");
    const env = { ...process.env, QLDM_DATA: data, QLDM_REMOTE_ADDRESS: "127.0.0.1" };
    const qldm = (...args) => execFileSync(fileURLToPath(new URL("../../target/debug/qldm", import.meta.url)), args, { env }).toString().trim();
    const door = 20_000 + (process.pid % 20_000);
    /** Starts a download, and returns its ID and the link for other devices. */
    const start = async (name) => {
      const id = qldm("queue", "add", web.url(name, { size: 60 * MB, rate: 200_000 }), "--dir", data);
      const link = await until("the link", () => {
        try {
          return qldm("cooperate", "start", id).split("\n")[0];
        } catch {
          return null;
        }
      });
      return { id, link: link.trim().replace(/\/\/[^/]+/, `//127.0.0.1:${door}`) };
    };
    const finish = async ({ id }, name) => {
      const done = () => JSON.parse(qldm("queue", "list", "--json")).find((d) => String(d.id) === id);
      const { file } = await until("the file", () => done().state === "done" && done(), 120_000);
      check(digest(readFileSync(file)) === digest(content(name, 60 * MB)), "the file is wrong");
    };
    adb("reverse", `tcp:${door}`, `tcp:${door}`);
    try {
      qldm("queue", "settings", "remote_port", String(door));
      qldm("queue", "settings", "remote", "true");
      const first = await start("together.bin");
      shell(`am start -a android.intent.action.VIEW -d '${first.link}' ${APP}`);
      await wait("Help with a download?");
      picture("help");
      await tap("Start");
      await wait(/^[1-9].* loaded for 127\.0\.0\.1/);
      await finish(first, "together.bin");
      await wait(/^Completed\. [1-9].* loaded\.$/);
      await tap("Remove");

      const device = await until("the known device", () => /^ *(\d+) +connected /m.exec(qldm("cooperate", "devices"))?.[1]);
      const second = await start("again.bin");
      qldm("cooperate", "invite", second.id, device);
      await wait("Help with a download?");
      await wait("again.bin");
      picture("help-known");
      await tap("Start");
      await wait(/^[1-9].* loaded for 127\.0\.0\.1/);
      await tap("Stop");
      await finish(second, "again.bin");
      check(!sum("together.bin") && !sum("again.bin"), "the device saved a file");

      // The known computer helps the device.
      adb("forward", "tcp:8130", "tcp:8130");
      await download("back.bin", { size: 60 * MB, rate: 200_000 });
      await tap("back.bin");
      await find("Cooperative download…");
      await tap("Turn on");
      await wait("This device");
      const name = qldm("cooperate", "devices").split(/ connected +/)[1]?.trim();
      check(name, "the computer does not know the device");
      await wait(new RegExp(`^${hostname()}$`, "i"));
      await wait("Connected");
      await tap("Invite");
      picture("help-from");
      await until("the invitation", () => /asks for help with back\.bin/.test(qldm("cooperate", "status")));
      qldm("cooperate", "join");
      await until("parts from the computer", () => /active +[1-9]/.test(qldm("cooperate", "status")));
      await sleep(2000);
      picture("help-list");
      await tap("Close");
      shell("input keyevent BACK");
      await tap("back.bin");
      await sleep(3000);
      picture("help-bar");
      shell("input keyevent BACK");
      await arrives("back.bin", 60 * MB);

      await settings("Other devices", async () => {
        await tap("Control from other devices");
        await wait(/^Cooperative download, /);
        picture("help-devices");
        await tap("Remove");
        await until("the computer to forget", () => qldm("cooperate", "devices").trim() === "");
      });
    } finally {
      qldm("daemon", "stop");
      adb("reverse", "--remove", `tcp:${door}`);
      try {
        adb("forward", "--remove", "tcp:8130");
      } catch {
        // It was not reached.
      }
      rmSync(data, { recursive: true, force: true });
    }
  },
  async "single files of an archive are downloaded"() {
    const notes = Buffer.from("Notes. ".repeat(4000));
    web.files.set("survey.zip", zip({ "docs/notes.bin": notes, "docs/tides.bin": content("tides", 60_000), "map.bin": content("map", 90_000) }));
    await share("survey.zip");
    await tap("Download later");
    await tap("survey.zip");
    await find("Contents of the archive");
    await tap("notes.bin");
    await tap("map.bin");
    picture("archive");
    await tap("Download 2 files");
    // Unfinished files are in a working folder.
    const inside = (name) => shell(`find /sdcard/Download -name ${name} -type f -not -path '*/.qldm-work/*'`);
    await until("both files", () => inside("notes.bin") && inside("map.bin"));
    await until("the contents", () => shell(`sha256sum '${inside("notes.bin")}'`).startsWith(digest(notes)) && shell(`sha256sum '${inside("map.bin")}'`).startsWith(digest(content("map", 90_000))));
    check(!inside("tides.bin"), "a file was downloaded that is not selected");
    shell("input keyevent BACK");
    await wait("survey");
    await wait(/^2 of 2 completed/);
  },
  async "the new items of a feed are downloaded, also while the app is closed"() {
    const item = (n) => `<item><title>Episode ${n}</title><enclosure url="${web.url(`episode-${n}.bin`, { size: 4000 }).replaceAll("&", "&amp;")}" length="4000" type="audio/mpeg"/></item>`;
    const publish = (...items) => web.files.set("feed.xml", Buffer.from(`<?xml version="1.0"?><rss version="2.0"><channel><title>Harbor radio</title>${items.map(item).join("")}</channel></rss>`));
    publish(2, 1);
    await tap("Queues");
    await find("Feeds");
    await tap("Add feed");
    await type("Address", web.url("feed.xml"));
    await tap("Save");
    await tap("Harbor radio");
    await wait("Episode 1");
    picture("feed");
    const { y } = await wait("Episode 1");
    const button = read().filter((e) => e.text === "Download").sort((a, b) => Math.abs(a.y - y) - Math.abs(b.y - y))[0];
    shell(`input tap ${button.x} ${button.y}`);
    const file = (n) => until(`episode ${n}`, () => sum(`Episode ${n}.bin`) === digest(content(`episode-${n}.bin`, 4000)), 60_000);
    await file(1);
    home();
    await sleep(3000);
    shell(`am kill ${APP}`);
    await until("the app to end", () => !shell(`pidof ${APP} || true`));
    publish(3, 2, 1);
    shell(`cmd jobscheduler run -f ${APP} 2`);
    await file(3);
    check(!sum("Episode 2.bin"), "an old item was downloaded");
    // The system shows what was open when the app ended.
    open();
    await wait("Episode 3");
    shell("input keyevent BACK");
    await tap("Edit");
    await tap("Remove");
    await wait(/^No feeds\./);
    await tap("Back");
    await tap("Downloads");
  },
  async "another device connects with a PIN"() {
    await settings("Other devices", async () => {
      await tap("Control from other devices");
      const shown = (await wait(/^http:\/\/[\d.]+:\d+$/)).text;
      picture("devices");
      const at = Number(adb("forward", "tcp:0", `tcp:${new URL(shown).port}`).toString());
      const send = async (what, order) => {
        const answer = await fetch(`http://127.0.0.1:${at}/api/${what}`, { method: "POST", body: JSON.stringify(order), headers: { "user-agent": "Mozilla/5.0 (iPhone) Safari/604.1" } });
        return { status: answer.status, ...(await answer.json()) };
      };
      const list = async (key) => (await fetch(`http://127.0.0.1:${at}/api/list`, { headers: { authorization: `Bearer ${key}` } })).status;
      try {
        check((await list("")) === 401, "the list is open to everyone");
        shell(`am force-stop ${APP}`);
        open();
        await tap("Settings");
        await tap("Other devices");
        await until("the page after a restart", () => list("").then((status) => status === 401, () => false));
        const { request } = await send("ask", {});
        await wait("A device wants to connect");
        const pin = (await wait(/^\d{3} \d{3}$/)).text.replace(" ", "");
        picture("visitor");
        check((await send("connect", { request, pin: pin === "123456" ? "654321" : "123456" })).status === 403, "a wrong PIN is accepted");
        const { key } = await send("connect", { request, pin });
        check((await list(key)) === 200, "the device is not connected");
        await until("the PIN to go", () => !read().some((e) => e.text === "A device wants to connect"));
        await find("Rename");
        await replace("Name", "Tablet");
        await tap("Save");
        await wait("Tablet");
        await find("Remove");
        await find("No devices are connected.");
        check((await list(key)) === 401, "the device is still connected");
        await send("ask", {});
        await tap("Reject");
        check((await send("ask", {})).status === 429, "a rejected device can ask again at once");
        swipe(0.38, 0.79);
        await sleep(700);
        await tap("Control from other devices");
        await until("the page to be off", () => list("").then(() => false, () => true));
      } finally {
        adb("forward", "--remove", `tcp:${at}`);
      }
    });
  },
  async "torrents of a magnet link and a file are downloaded and seeded"() {
    const dir = folder("torrents");
    const givers = await Promise.all([giver(dir, "Coast atlas", [1, 2, 3], MB), giver(dir, "Tide tables", [1, 1], 0)]);
    // The app gets the addresses of the peers from its environment, and then contacts no others.
    const restart = async (environment) => {
      shell(`am force-stop ${APP}; setprop wrap.${APP} '${environment}'`);
      open();
      await wait("Add download", 60_000);
    };
    const same = (name, part) => sum(`Torrents/${name}/Data/${part}`) === digest(readFileSync(join(dir, name, "Data", part)));
    try {
      for (const { address } of givers) adb("reverse", `tcp:${address.split(":")[1]}`, `tcp:${address.split(":")[1]}`);
      await restart(`env QLDM_TORRENT_PEERS=${givers.map((g) => g.address).join()}`);
      shell(`am start -a android.intent.action.VIEW -d '${givers[0].link}'`);
      await wait("Download torrent");
      await wait("All 3 files");
      picture("torrent");
      await tap("Data/Part 02.bin");
      await wait("2 of 3 files");
      await tap("Download");
      await until("the torrent", () => same("Coast atlas", "Part 03.bin") && same("Coast atlas", "Part 01.bin"), 60_000);
      check(!sum("Torrents/Coast atlas/Data/Part 02.bin"), "a file was downloaded that is not selected");

      adb("push", givers[1].file, "/sdcard/Download/Tide tables.torrent");
      await tap("Add download");
      await tap("Open torrent");
      await sleep(2000);
      await find("Tide tables.torrent");
      await wait("All 2 files");
      await tap("Download");
      await until("the other torrent", () => same("Tide tables", "Part 02.bin"), 60_000);

      await tap("Coast atlas");
      await tap("Start seeding");
      await wait("Stop seeding");
      await tap("Peers");
      await wait("Connected peers");
      picture("peers");
      await tap("Close");
      await tap("Files");
      await wait(/^Not selected/);
      picture("torrent files");
      shell("input keyevent BACK");
      await wait(/^Seeding/);
      home();
      await until("the notification", () => shell("dumpsys notification --noredact").includes("Seeding"));
      open();
    } finally {
      await restart("");
      await Promise.all(givers.map((g) => g.end()));
      rmSync(dir, { recursive: true, force: true });
    }
  },
  async "downloads continue in the background, and after the app has crashed"() {
    await download("crash.bin", { size: 40 * MB, rate: 200_000 });
    await wait(/^.+ of 40\.0 MB$/);
    await wait(/^[\d.]+ .B\/s$/);
    home();
    await sleep(3000);
    check(shell("dumpsys notification --noredact").includes("crash.bin"), "there is no notification");
    const before = requests("crash.bin");
    shell(`am crash ${APP}`);
    await until("the crash", () => !shell(`pidof ${APP} || true`));
    // The system starts the job again at a time of its choice.
    await sleep(2000);
    shell(`cmd jobscheduler run -s ${APP} 1 || true`);
    await until("the download to go on", () => requests("crash.bin") > before, 60_000);
    await arrives("crash.bin", 40 * MB);
    open();
  },
  async "downloads continue after an update of the app"() {
    await download("update.bin", { size: 40 * MB, rate: 200_000 });
    await wait(/^.+ of 40\.0 MB$/);
    await wait(/^[\d.]+ .B\/s$/);
    home();
    const before = requests("update.bin");
    adb("install", "-r", apk);
    await until("the download to go on", () => requests("update.bin") > before, 60_000);
    await arrives("update.bin", 40 * MB);
    open();
  },
  async "downloads wait for a network"() {
    await download("network.bin", { size: 40 * MB, rate: 150_000 });
    await wait(/^.+ of 40\.0 MB$/);
    await wait(/^[\d.]+ .B\/s$/);
    shell("svc wifi disable; svc data disable");
    try {
      await wait("Waiting for a network", 30_000);
    } finally {
      shell("svc wifi enable; svc data enable");
    }
    await arrives("network.bin", 40 * MB);
  },
};

mkdirSync(PICTURES, { recursive: true });
// Only root can set the environment of an app.
adb("root");
await sleep(2000);
adb("wait-for-device");
// The shared storage is not ready right after the start of the device.
await until("the storage", () => shell("touch /sdcard/Download/ready.bin && echo ready || true") === "ready", 60_000);
adb("reverse", `tcp:${port}`, `tcp:${port}`);
try {
  adb("uninstall", APP);
} catch {}
shell("rm -f /sdcard/Download/*.bin /sdcard/Download/*.json /sdcard/Download/Images/picture*.jpg /sdcard/Download/Documents/*th*.csv /sdcard/Download/Videos/Harbor*; rm -rf /sdcard/Download/Videos/Coast*/ /sdcard/Download/Torrents /sdcard/Download/survey /sdcard/Download/*.torrent");
// Otherwise the system regards the names of the deleted files as taken.
shell("content call --method scan_volume --uri content://media --arg external_primary");
adb("install", apk);
for (const what of ["window_animation", "transition_animation", "animator_duration"]) shell(`settings put global ${what}_scale 0`);
const version = Number(shell("getprop ro.build.version.sdk"));
if (version >= 33) shell(`pm grant ${APP} android.permission.POST_NOTIFICATIONS`);
if (version < 30) for (const p of ["READ", "WRITE"]) shell(`pm grant ${APP} android.permission.${p}_EXTERNAL_STORAGE`);
// The system is busy for a while after its first start.
for (let i = 0; i < 40 && Number(shell("cat /proc/loadavg").split(" ")[0]) > 4; i++) await sleep(5000);
open();

const failed = [];
for (const [name, test] of Object.entries(tests)) {
  if (!new RegExp(only).test(name)) continue;
  const began = Date.now();
  try {
    await test();
    console.log(`ok      ${name} (${((Date.now() - began) / 1000).toFixed(1)} s)`);
  } catch (e) {
    failed.push(name);
    const shown = read().map((x) => x.text).join("\n");
    console.log(`FAILED  ${name}: ${e.message}\n${shown}`);
    report(name, `${e.message}\n${shown}`);
    picture(`failed ${failed.length}`);
    // Closes the keyboard and the sheets, so that the next test begins with the list.
    for (let i = 0; i < 4; i++) shell("input keyevent BACK");
    open();
    await sleep(1000);
  }
}
web.close();
adb("reverse", "--remove", `tcp:${port}`);
console.log(failed.length ? `failed: ${failed.join(", ")}` : "all passed");
process.exit(failed.length ? 1 : 0);
