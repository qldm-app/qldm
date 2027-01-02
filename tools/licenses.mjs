// Creates the license files for the packages from the license files of all linked crates.
// Fails if a license text is missing.
//
//   node tools/licenses.mjs     for the system it runs on, or the one in QLDM_TARGET
//
// Creates target/licenses.txt, target/licenses-extension.txt and target/licenses-rust.html.

import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const at = (...path) => join(root, ...path);
const targets = { win32: "x86_64-pc-windows-msvc", darwin: "aarch64-apple-darwin" };
const target = process.env.QLDM_TARGET ?? targets[process.platform] ?? "x86_64-unknown-linux-gnu";
const ANDROID = target.endsWith("-android");
const run = (program, ...args) => execFileSync(program, args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
const read = (path) => readFileSync(path, "utf8").replaceAll("\r\n", "\n").trim();

// crates published without a license text
const missing = Object.fromEntries(
  Object.entries({
    accesskit: ["accesskit", "accesskit_atspi_common", "accesskit_consumer", "accesskit_macos", "accesskit_unix", "accesskit_windows"],
    assert_cfg: ["assert_cfg"],
    governor: ["governor"],
    harfrust: ["harfrust"],
    jni: ["jni", "jni-macros"],
    "jni-sys": ["jni-sys-macros"],
    lyon: ["lyon_geom", "lyon_path"],
    objc2: [
      ...["block2", "dispatch2", "objc-sys", "objc2", "objc2-app-kit", "objc2-cloud-kit", "objc2-core-data", "objc2-core-foundation"],
      ...["objc2-core-graphics", "objc2-core-image", "objc2-core-services", "objc2-core-text", "objc2-core-video", "objc2-encode"],
      ...["objc2-foundation", "objc2-metal", "objc2-quartz-core", "objc2-security", "objc2-uniform-type-identifiers"],
      ...["objc2-user-notifications"],
    ],
    pathfinder: ["pathfinder_geometry", "pathfinder_simd"],
    qrcodegen: ["qrcodegen"],
    profiling: ["profiling", "profiling-procmacros"],
    rqbit: [
      ...["librqbit", "librqbit-bencode", "librqbit-buffers", "librqbit-clone-to-owned", "librqbit-core", "librqbit-dht"],
      ...["librqbit-lsd", "librqbit-peer-protocol", "librqbit-sha1-wrapper", "librqbit-tracker-comms", "librqbit-upnp"],
    ],
    "rust-i18n": ["rust-i18n-macro", "rust-i18n-support"],
    "rustls-platform-verifier": ["rustls-platform-verifier-android"],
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
add("Unicode CLDR (names of countries)", read(at("tools", "licenses", "Unicode-3.0.txt")));
if (ANDROID) {
  add("AndroidX, Jetpack Compose, Kotlin, kotlinx libraries, JetBrains annotations, JSpecify, Guava ListenableFuture", read(at("tools", "licenses", "Apache-2.0.txt")));
  add("OpenSSL", read(at("tools", "licenses", "Apache-2.0.txt")));
  add("yt-dlp, yt-dlp-ejs", read(at("tools", "licenses", "yt-dlp.txt")));
  add("Python, with Expat, libffi, libmpdec, mimalloc and others", read(at("tools", "licenses", "python.txt")));
  add("bzip2", read(at("tools", "licenses", "bzip2.txt")));
  add("Zstandard", read(at("tools", "licenses", "zstd.txt")));
} else {
  add("Archivo (typeface for titles)", read(at("crates", "window", "assets", "Archivo-OFL.txt")));
  add("flag-icons (flags of countries)", read(at("tools", "licenses", "flag-icons.txt")));
  // yt-dlp includes its own license texts
}
add("QuickJS", noted("[QuickJS-ng]"));

const tree = run("cargo", "tree", ...(ANDROID ? ["-p", "qldm-android"] : ["--workspace"]), "--locked", "-e", "normal", "--target", target, "--prefix", "none", "-f", "{p}");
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

// Rust standard library
const library = join(run("rustc", "--print", "sysroot").trim(), "share", "doc", "rust", "COPYRIGHT-library.html");
if (ANDROID) {
  // The app shows one text.
  const signs = { lt: "<", gt: ">", quot: '"', amp: "&" };
  const text = read(library).replace(/<(style|title)>[^]*?<\/\1>/g, "").replace(/<[^>]+>/g, "").replace(/&#(x?)([0-9a-f]+);/gi, (_, hex, n) => String.fromCodePoint(parseInt(n, hex ? 16 : 10)));
  add("Rust standard library", text.replace(/&(lt|gt|quot|amp);/g, (_, name) => signs[name]).replace(/\n\s*\n\s*\n/g, "\n\n").trim());
}

const line = "=".repeat(80);
mkdirSync(at("target"), { recursive: true });
writeFileSync(at("target", "licenses.txt"), [...texts].map(([text, who]) => `${line}\n${[...who].join("\n")}\n${line}\n\n${text}\n`).join("\n"));
// the extension is also distributed separately
const origin = "Parts of this extension are derived from HyperDownload (https://github.com/gelenmedya/hyperdownload):";
writeFileSync(at("target", "licenses-extension.txt"), `${own}\n\n\n${origin}\n\n${hyperdownload}\n`);
copyFileSync(library, at("target", "licenses-rust.html"));
console.log(`target/licenses.txt: ${linked.length} crates, ${texts.size} different texts`);
