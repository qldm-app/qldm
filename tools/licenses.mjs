// Creates the license files for the packages from the license files of all linked crates.
// Fails if a license text is missing.
//
//   node tools/licenses.mjs     for the system it runs on
//
// Creates target/licenses.txt, target/licenses-extension.txt and target/licenses-rust.html.

import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const at = (...path) => join(root, ...path);
const target = process.platform === "win32" ? "x86_64-pc-windows-msvc" : "x86_64-unknown-linux-gnu";
const run = (program, ...args) => execFileSync(program, args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
const read = (path) => readFileSync(path, "utf8").replaceAll("\r\n", "\n").trim();

// crates published without a license text
const missing = Object.fromEntries(
  Object.entries({
    accesskit: ["accesskit", "accesskit_atspi_common", "accesskit_consumer", "accesskit_unix", "accesskit_windows"],
    assert_cfg: ["assert_cfg"],
    governor: ["governor"],
    harfrust: ["harfrust"],
    lyon: ["lyon_geom", "lyon_path"],
    pathfinder: ["pathfinder_geometry", "pathfinder_simd"],
    qrcodegen: ["qrcodegen"],
    profiling: ["profiling", "profiling-procmacros"],
    rqbit: [
      ...["librqbit", "librqbit-bencode", "librqbit-buffers", "librqbit-clone-to-owned", "librqbit-core", "librqbit-dht"],
      ...["librqbit-lsd", "librqbit-peer-protocol", "librqbit-sha1-wrapper", "librqbit-tracker-comms", "librqbit-upnp"],
    ],
    "rust-i18n": ["rust-i18n-macro", "rust-i18n-support"],
    seahash: ["seahash"],
    taffy: ["taffy"],
    xim: ["zed-xim-ctext", "zed-xim-parser"],
    "Apache-2.0": ["mac", "spirv", "svg_fmt"],
  }).flatMap(([file, crates]) => crates.map((c) => [c, at("tools", "licenses", `${file}.txt`)])),
);

/// Crates with identical texts are grouped.
const texts = new Map();
const add = (who, text) => texts.set(text, (texts.get(text) ?? new Set()).add(who));

const notices = read(at("THIRD-PARTY-NOTICES.md"));
/// A license text from THIRD-PARTY-NOTICES.md.
function noted(after) {
  const rest = notices.slice(notices.indexOf(after)).split("\n## ")[0];
  const found = /```\n([^]+?)\n```/.exec(rest)?.[1];
  if (!notices.includes(after) || !/Copyright[^]*Permission is hereby granted/.test(found)) {
    throw new Error(`THIRD-PARTY-NOTICES.md has no license text after '${after}'`);
  }
  return found;
}

const own = read(at("LICENSE"));
const hyperdownload = noted("## HyperDownload");
add("QLDM", own);
add("HyperDownload (download engine)", hyperdownload);
add("Archivo (typeface for titles)", read(at("crates", "window", "assets", "Archivo-OFL.txt")));
add("flag-icons (flags of countries)", read(at("tools", "licenses", "flag-icons.txt")));
add("Unicode CLDR (names of countries)", read(at("tools", "licenses", "Unicode-3.0.txt")));
add("QuickJS", noted("[QuickJS-ng]"));
// yt-dlp includes its own license texts

const tree = run("cargo", "tree", "--workspace", "--locked", "-e", "normal", "--target", target, "--prefix", "none", "-f", "{p}");
const used = new Set(tree.split("\n").map((l) => l.trim().split(" ")).map(([name, version]) => `${name} ${version?.slice(1)}`));
const { packages } = JSON.parse(run("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target));
const linked = packages
  .filter((p) => (p.source || p.name === "librqbit-dualstack-sockets") && used.has(`${p.name} ${p.version}`))
  .sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : a.version < b.version ? -1 : 1));
const without = [];
for (const p of linked) {
  const folder = dirname(p.manifest_path);
  const all = readdirSync(folder, { withFileTypes: true }).filter((f) => f.isFile() && /^(licen[cs]e|copying|copyright|notice|unlicense)/i.test(f.name));
  const files = all.length ? all.map((f) => join(folder, f.name)) : missing[p.name] ? [missing[p.name]] : [];
  if (!files.length) without.push(`${p.name} ${p.version} (${p.license}, ${p.repository})`);
  for (const f of files) add(`${p.name} ${p.version} (${p.license})`, read(f));
}
if (without.length) throw new Error(`no license file:\n${without.join("\n")}`);

const line = "=".repeat(80);
mkdirSync(at("target"), { recursive: true });
writeFileSync(at("target", "licenses.txt"), [...texts].map(([text, who]) => `${line}\n${[...who].join("\n")}\n${line}\n\n${text}\n`).join("\n"));
// the extension is also distributed separately
const origin = "Parts of this extension are derived from HyperDownload (https://github.com/gelenmedya/hyperdownload):";
writeFileSync(at("target", "licenses-extension.txt"), `${own}\n\n\n${origin}\n\n${hyperdownload}\n`);
// Rust standard library
copyFileSync(join(run("rustc", "--print", "sysroot").trim(), "share", "doc", "rust", "COPYRIGHT-library.html"), at("target", "licenses-rust.html"));
console.log(`target/licenses.txt: ${linked.length} crates, ${texts.size} different texts`);
