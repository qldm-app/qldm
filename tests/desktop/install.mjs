// Tests the installer. Does not run if the application is installed.
//
//   powershell -ExecutionPolicy Bypass -File installer\package.ps1 && node tests/desktop/install.mjs

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { alive, keepRegistration, report, sleep, until } from "../extension/browsers.mjs";
import { content, digest, site } from "./site.mjs";
import { helper, processOf, view } from "./ui.mjs";

const root = fileURLToPath(new URL("../..", import.meta.url));
const packages = join(root, "target", "package");
const setup = join(packages, readdirSync(packages).find((f) => f.endsWith("-setup.exe")));
const reg = (...args) => spawnSync("reg", args, { encoding: "utf8" });
const UNINSTALL = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\QLDM";
const APP_ID = "HKCU\\Software\\Classes\\AppUserModelId\\QLDM.Desktop";
const MAGNET = "HKCU\\Software\\Classes\\QLDM.Magnet";
const CAPABILITIES = "HKCU\\Software\\QLDM\\Capabilities";
const OFFERS = "HKCU\\Software\\RegisteredApplications";
const RUN = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const EDGE = "HKCU\\Software\\Microsoft\\Edge\\NativeMessagingHosts\\qldm.host";
if (reg("query", UNINSTALL).status === 0) throw new Error("QLDM is installed here. This test would remove it.");

const dir = join(root, "target", "test-files", "install");
rmSync(dir, { recursive: true, force: true });
const [to, data, files] = ["Program folder", "data", "files"].map((d) => join(dir, d));
mkdirSync(files, { recursive: true });
mkdirSync(data);
writeFileSync(join(data, "desktop.json"), JSON.stringify({ welcomed: true, offer_browsers: false, language: "en", told_about_tray: true, told_about_asking: true, after: "nothing", notify_finished: false, notify_started: false }));
const env = { ...process.env, QLDM_DATA: data };
const shortcut = join(process.env.APPDATA, "Microsoft", "Windows", "Start Menu", "Programs", "QLDM.lnk");
const run = (exe, args, more = {}) => spawnSync(exe, args, { env, encoding: "utf8", ...more });
const install = (...more) => {
  const began = Date.now();
  const r = run(setup, ["/S", ...more, `/D=${to}`], { windowsVerbatimArguments: true });
  if (r.status) throw new Error(`the installer ended with ${r.status}`);
  return Date.now() - began;
};
const uninstall = async (...more) => {
  run(join(to, "Uninstall.exe"), ["/S", ...more]);
  await until("the program folder to go", () => !existsSync(to), 30_000);
};
const qldm = (...args) => run(join(to, "qldm.exe"), args).stdout;
const daemonPid = () => Number(/process (\d+)/.exec(qldm("daemon", "status"))?.[1]) || null;
const check = (ok, what) => {
  if (!ok) throw new Error(what);
  console.log(`ok      ${what}`);
};

const putBack = keepRegistration();
const web = await site();
const help = helper();
const url = web.url("long.iso", { size: 12e6, rate: 400_000 });
try {
  console.log(`installed in ${install()} ms`);
  for (const p of ["qldm-window.exe", "qldm-desktop.exe", "qldmd.exe", "qldm-host.exe", "qldm.exe", "licenses.txt", "licenses-rust.html", "extension\\manifest.json", "extension\\LICENSE.txt", "video\\yt-dlp\\yt-dlp.exe", "video\\qjs.exe", "video\\components.json", "Uninstall.exe"]) if (!existsSync(join(to, p))) throw new Error(`${p} is missing`);
  check(true, "all files are there");
  const link = spawnSync("powershell", ["-NoProfile", "-Command", `$f = (New-Object -ComObject Shell.Application).NameSpace('${dirname(shortcut)}'); $i = $f.ParseName('QLDM.lnk'); $i.ExtendedProperty('System.AppUserModel.ID'); $i.GetLink.Path`], { encoding: "utf8" }).stdout.trim().split(/\r?\n/);
  check(link[0] === "QLDM.Desktop" && link[1] === join(to, "qldm-desktop.exe"), `the Start menu has it (${link.join(", ")})`);
  const entry = reg("query", UNINSTALL).stdout;
  check(["DisplayName", "DisplayVersion", "UninstallString", "EstimatedSize"].every((v) => entry.includes(v)), "Windows lists it among the installed programs");
  check(reg("query", EDGE, "/ve").stdout.includes(join(data, "browsers")), "the browsers know it");

  const opener = reg("query", `${MAGNET}\\shell\\open\\command`, "/ve").stdout;
  check(opener.includes(`"${join(to, "qldm-desktop.exe")}" "%1"`) && reg("query", OFFERS, "/v", "QLDM").status === 0, "Windows can offer it for magnet links and .torrent files");

  let app = spawn(join(to, "qldm-desktop.exe"), { env, stdio: "ignore" });
  const windowPid = await until("the window's program", () => processOf(help, to));
  const w = await view(help, windowPid);
  await w.wait(/^No active downloads\. /);
  check(true, "it starts");
  await w.click("Settings", { role: "TabItem" });
  await w.click("Browsers", { role: "TabItem" });
  await w.click(/^Set up: /, { role: "Button" });
  const extension = join(to, "extension");
  await until("the steps for a browser", async () => (await w.text()).includes(extension));
  check(existsSync(join(extension, "manifest.json")), `it shows where the extension is (${extension})`);
  qldm("queue", "settings", "download_dir", files);
  qldm("queue", "add", url);
  await until("some progress", () => JSON.parse(qldm("queue", "list", "--json"))[0]?.done > 2e6);

  const old = [app.pid, windowPid, daemonPid()];
  const before = statSync(join(to, "qldmd.exe")).ctimeMs;
  console.log(`updated while it runs in ${install("/UPDATE")} ms`);
  check(!old.some(alive), "the update ended the running program");
  check(statSync(join(to, "qldmd.exe")).ctimeMs !== before, "and replaced its files");
  await until("the window's program", () => processOf(help, to));
  app = { pid: await processOf(help, to, "qldm-desktop") };
  check(true, "and it is there again by itself");
  const kept = JSON.parse(qldm("queue", "list", "--json"))[0];
  check(kept.done > 2e6, `the download has kept ${kept.done} bytes`);
  const file = join(files, "Archives", "long.iso");
  await until("the file", () => existsSync(file), 30_000);
  check(digest(readFileSync(file)) === digest(content("long.iso", 12e6)), "it went on by itself to a good file");
  reg("add", RUN, "/v", "QLDM", "/d", `"${join(to, "qldm-desktop.exe")}" --tray`, "/f");

  const last = [app.pid, daemonPid()];
  await uninstall();
  check(!last.some(alive), "uninstalling ended the running program");
  check(existsSync(join(data, "qldm.db")) && existsSync(file), "the list and the files stay");
  const gone = () => [shortcut].filter(existsSync).concat([UNINSTALL, APP_ID, EDGE, MAGNET, CAPABILITIES].filter((k) => reg("query", k).status === 0), [RUN, OFFERS].filter((k) => reg("query", k, "/v", "QLDM").status === 0));
  check(!gone().length, `nothing is left in the Start menu and the registry ${gone().join(", ")}`);
  check(!existsSync(join(data, "browsers")), "nor of what the browsers were told");

  install();
  check(JSON.parse(qldm("queue", "list", "--json")).length === 1, "installed once more, the list is there again");
  await uninstall("/PURGE");
  await until("the data folder to go", () => !existsSync(data), 5000).catch(() => 0);
  check(!existsSync(data), `with /PURGE nothing is left ${existsSync(data) ? readdirSync(data) : ""}`);
  check(existsSync(file), "except the downloaded file");
  console.log("all passed");
} catch (e) {
  console.log(`FAILED  ${e.message}`);
  report("installer", e.stack);
  process.exitCode = 1;
  if (existsSync(join(to, "Uninstall.exe"))) await uninstall("/PURGE").catch((e) => console.log(e.message));
} finally {
  putBack();
  web.close();
  help.close();
  await sleep(300);
  rmSync(dir, { recursive: true, force: true });
}
process.exit();
