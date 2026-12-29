// Manages the bundled third-party programs (yt-dlp, QuickJS) listed in installer/components.json.
//
//   node tools/components.mjs fetch <folder>     downloads the programs to the folder
//   node tools/components.mjs sources <folder>   downloads the source code of yt-dlp, see docs/RELEASING.md
//   node tools/components.mjs update             updates components.json to the latest versions
//
// For development builds: node tools/components.mjs fetch target/debug/video

import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isSigned } from "./openpgp.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const LIST = join(root, "installer", "components.json");
/// Download cache, by hash.
const CACHE = join(root, "target", "components");
/// Minimum age of QuickJS releases in days, since they are not signed.
const DAYS = 7;

const list = JSON.parse(readFileSync(LIST, "utf8"));
const part = (name) => list.find((c) => c.name === name);
const sha256 = (data) => createHash("sha256").update(data).digest("hex");

async function get(url, headers = {}) {
  for (let left = 3; ; left--) {
    try {
      const answer = await fetch(url, { headers: { "user-agent": "qldm-build", ...headers }, signal: AbortSignal.timeout(300_000) });
      if (!answer.ok) throw new Error(`HTTP ${answer.status}`);
      return Buffer.from(await answer.arrayBuffer());
    } catch (e) {
      if (!left) throw new Error(`${url}: ${e.message}`);
      await new Promise((r) => setTimeout(r, 3000));
    }
  }
}

/// Downloads a file and verifies its hash.
async function checked(url, hashes) {
  const known = hashes.map((h) => join(CACHE, h)).find(existsSync);
  const data = known ? readFileSync(known) : await get(url);
  const hash = sha256(data);
  if (!hashes.includes(hash)) throw new Error(`${url}: unexpected SHA-256 hash ${hash}`);
  if (!known) {
    mkdirSync(CACHE, { recursive: true });
    writeFileSync(join(CACHE, `${hash}.part`), data);
    renameSync(join(CACHE, `${hash}.part`), join(CACHE, hash));
  }
  return data;
}

/// Uses GITHUB_TOKEN, if set, for a higher rate limit.
async function release(repository, which = "latest") {
  const key = process.env.GITHUB_TOKEN;
  const url = `https://api.github.com/repos/${repository}/releases/${which}`;
  return JSON.parse(await get(url, key ? { authorization: `Bearer ${key}` } : {}));
}

const run = (program, ...args) => execFileSync(program, args, { encoding: "utf8", timeout: 120_000 });

async function fetchAll(to) {
  const [video, scripts] = [part("yt-dlp"), part("QuickJS")];
  const [archive, program] = await Promise.all([checked(video.url, [video.sha256]), checked(scripts.url, [scripts.sha256])]);
  rmSync(to, { recursive: true, force: true });
  const folder = join(to, "yt-dlp");
  mkdirSync(folder, { recursive: true });
  const zip = join(to, "yt-dlp.zip");
  writeFileSync(zip, archive);
  run(join(process.env.SystemRoot, "System32", "tar.exe"), "-xf", zip, "-C", folder);
  rmSync(zip);
  writeFileSync(join(to, "qjs.exe"), program);
  cpSync(LIST, join(to, "components.json"));
  // verify the version
  const says = [run(join(folder, "yt-dlp.exe"), "--version"), run(join(to, "qjs.exe"), "--version")].map((s) => s.trim().replace(/^v/, ""));
  for (const [i, c] of [video, scripts].entries()) {
    if (says[i] !== c.version) throw new Error(`${c.name} reports version ${says[i]}, expected ${c.version}`);
    console.log(`${c.name} ${c.version}`);
  }
}

/// The packages pinned in `requirements` that apply to Windows.
function packages(requirements) {
  const entries = requirements.replaceAll("\\\n", " ").split("\n").filter((l) => /^[a-z0-9]/i.test(l));
  return entries.flatMap((line) => {
    const [, name, version, marker] = /^([\w.-]+)==([\w.]+)\s*(?:;(.*?))?(?:\s--hash|$)/.exec(line) ?? [];
    if (!name) return [];
    const other = /implementation_name != 'cpython'|sys_platform == '(?!win32)/.test(marker ?? "");
    return other ? [] : [{ name, version, hashes: [...line.matchAll(/sha256:([0-9a-f]{64})/g)].map((m) => m[1]) }];
  });
}

async function sources(to) {
  const { version, sourceSha256 } = part("yt-dlp");
  mkdirSync(to, { recursive: true });
  const write = (name, data) => {
    writeFileSync(join(to, name), data);
    console.log(name);
  };
  write(`yt-dlp-${version}.tar.gz`, await checked(`https://github.com/yt-dlp/yt-dlp/releases/download/${version}/yt-dlp.tar.gz`, [sourceSha256]));
  // build scripts and requirements
  const repository = await get(`https://github.com/yt-dlp/yt-dlp/archive/refs/tags/${version}.tar.gz`);
  write(`yt-dlp-${version}-repository.tar.gz`, repository);
  const read = (name) =>
    execFileSync("tar", ["-xzO", "-f", "-", `yt-dlp-${version}/bundle/requirements/${name}`], { input: repository, encoding: "utf8", maxBuffer: 1 << 26 });
  const build = read("win-x64-pyinstaller.txt");
  const wanted = packages(read("curl-cffi.txt"));
  if (!wanted.some((p) => p.name === "mutagen")) throw new Error("unknown format of the requirements");
  // its bootloader is part of the executable
  const installer = /pyinstaller-([\d.]+)-py3/.exec(build)?.[1];
  wanted.push({ name: "pyinstaller", version: installer });
  await Promise.all(
    wanted.map(async ({ name, version, hashes }) => {
      const about = JSON.parse(await get(`https://pypi.org/pypi/${name}/${version}/json`));
      const source = about.urls.find((u) => u.packagetype === "sdist");
      if (!source) throw new Error(`${name} ${version} has no source package`);
      const hash = source.digests.sha256;
      if (hashes && !hashes.includes(hash)) throw new Error(`${name} ${version}: the hash of the source package is not listed by yt-dlp`);
      write(source.filename, await checked(source.url, [hash]));
    }),
  );
  const program = join(to, "..", `components-${process.pid}`);
  await fetchAll(program);
  // exits with an error after printing the versions
  const { stderr } = spawnSync(join(program, "yt-dlp", "yt-dlp.exe"), ["-v", "--ignore-config"], { encoding: "utf8", timeout: 120_000 });
  const python = /Python (\d+\.\d+\.\d+)/.exec(stderr)?.[1];
  rmSync(program, { recursive: true, force: true });
  write(`Python-${python}.tar.xz`, await get(`https://www.python.org/ftp/python/${python}/Python-${python}.tar.xz`));
}

const numbers = (version) => version.split(".").map(Number);
const isNewer = (a, b) => {
  const [x, y] = [numbers(a), numbers(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0);
  return false;
};

/// Prints the updated components, one per line.
async function update() {
  const [video, scripts] = [part("yt-dlp"), part("QuickJS")];
  const [newest, other] = await Promise.all([release("yt-dlp/yt-dlp"), release("quickjs-ng/quickjs")]);
  const found = newest.tag_name;
  if (isNewer(found, video.version)) {
    const from = `https://github.com/yt-dlp/yt-dlp/releases/download/${found}`;
    const [sums, signature] = await Promise.all([get(`${from}/SHA2-256SUMS`), get(`${from}/SHA2-256SUMS.sig`)]);
    if (!isSigned(sums, signature)) throw new Error(`yt-dlp ${found}: invalid signature`);
    const hash = (file) => {
      const line = sums.toString().split("\n").find((l) => l.trim().endsWith(`  ${file}`));
      if (!line) throw new Error(`yt-dlp ${found}: ${file} not found`);
      return line.slice(0, 64);
    };
    Object.assign(video, { version: found, url: `${from}/yt-dlp_win.zip`, sha256: hash("yt-dlp_win.zip"), sourceSha256: hash("yt-dlp.tar.gz") });
    console.log(`yt-dlp ${found}`);
  }
  const version = other.tag_name.replace(/^v/, "");
  const days = (Date.now() - Date.parse(other.published_at)) / 86_400_000;
  if (isNewer(version, scripts.version) && days >= DAYS) {
    const file = other.assets.find((a) => a.name === "qjs-windows-x86_64.exe");
    const hash = /^sha256:([0-9a-f]{64})$/.exec(file?.digest)?.[1];
    if (!hash) throw new Error(`QuickJS ${version}: executable or hash not found`);
    Object.assign(scripts, { version, url: file.browser_download_url, sha256: hash });
    console.log(`QuickJS ${version}`);
  }
  writeFileSync(LIST, `${JSON.stringify(list, null, 2)}\n`);
}

const [what, folder] = process.argv.slice(2);
if (what === "fetch" && folder) await fetchAll(resolve(folder));
else if (what === "sources" && folder) await sources(resolve(folder));
else if (what === "update") await update();
else {
  console.error("components.mjs fetch <folder> | sources <folder> | update");
  process.exit(2);
}
