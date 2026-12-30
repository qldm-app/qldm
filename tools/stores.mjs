// Creates the packages of the extension for the extension stores.
//
//   node tools/stores.mjs [folder]     default: target/stores
//
//   qldm-chrome-<version>.zip     Chrome Web Store and Microsoft Edge Add-ons
//   qldm-firefox-<version>.zip    addons.mozilla.org
//
// They differ from the extension in the installation folder: the stores set the ID, and there is no support for
// single sites, on which the video button is not shown either.

import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const OWN = ["sites.js", "site-page.js"];
const LEFT_OUT = ["*://*.youtube.com/*", "*://*.youtube-nocookie.com/*"];
const LOADS = 'if (globalThis.importScripts) importScripts("sites.js");\n';

export function manifestFor(store, manifest) {
  const { key, minimum_chrome_version, browser_specific_settings, background, content_scripts, ...rest } = manifest;
  const scripts = content_scripts.map((c) => {
    const js = c.js.filter((file) => !OWN.includes(file));
    return js.includes("video.js") ? { ...c, js, exclude_matches: LEFT_OUT } : { ...c, js };
  });
  return store === "chrome"
    ? { ...rest, minimum_chrome_version, background: { service_worker: background.service_worker }, content_scripts: scripts }
    : { ...rest, browser_specific_settings, background: { scripts: background.scripts.filter((file) => !OWN.includes(file)) }, content_scripts: scripts };
}

export function pack(to) {
  rmSync(to, { recursive: true, force: true });
  const manifest = JSON.parse(readFileSync(join(root, "extension/manifest.json"), "utf8"));
  return ["chrome", "firefox"].map((store) => {
    const folder = join(to, store);
    mkdirSync(folder, { recursive: true });
    cpSync(join(root, "extension"), folder, { recursive: true, filter: (from) => !OWN.some((file) => from.endsWith(file)) });
    const script = readFileSync(join(folder, "background.js"), "utf8").replaceAll("\r\n", "\n");
    if (script.split(LOADS).length !== 2) throw new Error("background.js does not load sites.js as expected");
    writeFileSync(join(folder, "background.js"), script.replace(LOADS, ""));
    writeFileSync(join(folder, "manifest.json"), `${JSON.stringify(manifestFor(store, manifest), null, 2)}\n`);
    const zip = join(to, `qldm-${store}-${manifest.version}.zip`);
    const files = readdirSync(folder);
    if (process.platform === "win32") execFileSync(join(process.env.SystemRoot, "System32/tar.exe"), ["-a", "-c", "-f", zip, "-C", folder, ...files]);
    else execFileSync("zip", ["-q", "-r", zip, ...files], { cwd: folder });
    return { store, folder, zip };
  });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url))
  for (const { zip } of pack(resolve(process.argv[2] ?? join(root, "target/stores")))) console.log(zip);
