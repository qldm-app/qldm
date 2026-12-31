// Manages the bundled third-party programs (yt-dlp, QuickJS) listed in installer/components.json.
//
//   node tools/components.mjs fetch <folder>     downloads the programs to the folder
//   node tools/components.mjs sources <folder>   downloads the source code of yt-dlp, see docs/RELEASING.md
//   node tools/components.mjs update             updates components.json to the latest versions
//
// For development builds: node tools/components.mjs fetch target/debug/video

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, cpSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isSigned } from "./openpgp.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const LIST = join(root, "installer", "components.json");
/// Download cache, by hash.
const CACHE = join(root, "target", "components");
const READLINE = "79a696070a058c233c72dd6ac697021cc64abd5ed51e59db867d66d196a89381";
const WINDOWS = process.platform === "win32";
const SYSTEMS = {
  windows: { video: "yt-dlp_win.zip", program: "yt-dlp.exe", scripts: "qjs-windows-x86_64.exe", python: /^python3\d+\.dll$/ },
  linux: { video: "yt-dlp_linux.zip", program: "yt-dlp_linux", scripts: "qjs-linux-x86_64", python: /^libpython3\.\d+\.so/ },
  macos: { video: "yt-dlp_macos.zip", program: "yt-dlp_macos", scripts: "qjs-darwin-arm64", intel: "qjs-darwin-x86_64", python: /^Python$/ },
};
const SYSTEM = { win32: "windows", darwin: "macos" }[process.platform] ?? "linux";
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

/// Unpacks yt-dlp for a system to a new folder.
async function unpack(system, folder) {
  const { url, sha256 } = part("yt-dlp")[system];
  mkdirSync(folder, { recursive: true });
  const zip = `${folder}.zip`;
  writeFileSync(zip, await checked(url, [sha256]));
  if (WINDOWS) run(join(process.env.SystemRoot, "System32", "tar.exe"), "-xf", zip, "-C", folder);
  else run("unzip", "-q", zip, "-d", folder);
  rmSync(zip);
}

/// The archive contains copies instead of the symbolic links of a framework.
function linkPython(folder) {
  const framework = join(folder, "Python.framework");
  const version = readdirSync(join(framework, "Versions")).find((v) => v !== "Current");
  const link = (path, to) => {
    rmSync(path, { recursive: true, force: true });
    symlinkSync(to, path);
  };
  link(join(framework, "Versions", "Current"), version);
  for (const name of readdirSync(framework)) if (name !== "Versions") link(join(framework, name), join("Versions", "Current", name));
  link(join(folder, "Python"), join("Python.framework", "Versions", version, "Python"));
}

async function fetchAll(to) {
  const [video, scripts] = [part("yt-dlp"), part("QuickJS")];
  rmSync(to, { recursive: true, force: true });
  const suffix = WINDOWS ? ".exe" : "";
  const programs = [join(to, "yt-dlp", `yt-dlp${suffix}`), join(to, `qjs${suffix}`)];
  await unpack(SYSTEM, dirname(programs[0]));
  renameSync(join(to, "yt-dlp", SYSTEMS[SYSTEM].program), programs[0]);
  const script = ({ url, sha256 }) => checked(url, [sha256]);
  writeFileSync(programs[1], await script(scripts[SYSTEM]));
  if (SYSTEM === "macos") {
    linkPython(join(to, "yt-dlp", "_internal"));
    // one program for both processors
    writeFileSync(`${programs[1]}-intel`, await script(scripts.macos.intel));
    run("lipo", "-create", programs[1], `${programs[1]}-intel`, "-output", `${programs[1]}-both`);
    rmSync(`${programs[1]}-intel`);
    renameSync(`${programs[1]}-both`, programs[1]);
  }
  cpSync(LIST, join(to, "components.json"));
  // verify the version
  for (const [i, c] of [video, scripts].entries()) {
    chmodSync(programs[i], 0o755);
    const says = run(programs[i], "--version").trim().replace(/^v/, "");
    if (says !== c.version) throw new Error(`${c.name} reports version ${says}, expected ${c.version}`);
    console.log(`${c.name} ${c.version}`);
  }
}

/// The version of the Python library in a build of yt-dlp.
async function pythonOf(system, folder) {
  await unpack(system, folder);
  const files = join(folder, "_internal");
  const name = readdirSync(files).find((f) => SYSTEMS[system].python.test(f));
  const version = /\0(3\.\d+\.\d+)\0/.exec(readFileSync(join(files, name)).toString("latin1"))?.[1];
  if (!version) throw new Error(`the Python version of yt-dlp for ${system} is unknown`);
  return version;
}

/// The packages pinned in `requirements` that apply to Windows, Linux or macOS.
function packages(requirements) {
  const entries = requirements.replaceAll("\\\n", " ").split("\n").filter((l) => /^[a-z0-9]/i.test(l));
  return entries.flatMap((line) => {
    const [, name, version, marker] = /^([\w.-]+)==([\w.]+)\s*(?:;(.*?))?(?:\s--hash|$)/.exec(line) ?? [];
    if (!name) return [];
    const other = /implementation_name != 'cpython'|sys_platform == '(?!win32|linux|darwin)/.test(marker ?? "");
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
  const wanted = ["curl-cffi.txt", "linux.txt", "macos-curl_cffi.txt", "macos.txt"].flatMap((f) => packages(read(f)));
  if (!wanted.some((p) => p.name === "mutagen")) throw new Error("unknown format of the requirements");
  // its bootloader is part of the executable
  const installer = /pyinstaller-([\d.]+)-py3/.exec(build)?.[1];
  wanted.push({ name: "pyinstaller", version: installer });
  const linux = /^pyinstaller==([\d.]+)/m.exec(read("pyinstaller.txt"))?.[1];
  wanted.push({ name: "pyinstaller", version: linux });
  const each = new Map(wanted.map((p) => [`${p.name} ${p.version}`, p]));
  await Promise.all(
    [...each.values()].map(async ({ name, version, hashes }) => {
      const about = JSON.parse(await get(`https://pypi.org/pypi/${name}/${version}/json`));
      const source = about.urls.find((u) => u.packagetype === "sdist");
      if (!source) throw new Error(`${name} ${version} has no source package`);
      const hash = source.digests.sha256;
      if (hashes && !hashes.includes(hash)) throw new Error(`${name} ${version}: the hash of the source package is not listed by yt-dlp`);
      write(source.filename, await checked(source.url, [hash]));
    }),
  );
  const scratch = join(to, "..", `components-${process.pid}`);
  const pythons = new Set(await Promise.all(Object.keys(SYSTEMS).map((system) => pythonOf(system, join(scratch, system)))));
  rmSync(scratch, { recursive: true, force: true });
  for (const python of pythons) {
    write(`Python-${python}.tar.xz`, await get(`https://www.python.org/ftp/python/${python}/Python-${python}.tar.xz`));
  }
  // The Linux build contains the library of CentOS 7, which its build image is based on.
  write("readline-6.2.tar.gz", await checked("https://ftp.gnu.org/gnu/readline/readline-6.2.tar.gz", [READLINE]));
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
    Object.assign(video, { version: found, sourceSha256: hash("yt-dlp.tar.gz") });
    for (const [system, { video: file }] of Object.entries(SYSTEMS)) video[system] = { url: `${from}/${file}`, sha256: hash(file) };
    console.log(`yt-dlp ${found}`);
  }
  const version = other.tag_name.replace(/^v/, "");
  const days = (Date.now() - Date.parse(other.published_at)) / 86_400_000;
  if (isNewer(version, scripts.version) && days >= DAYS) {
    const found = (name) => {
      const file = other.assets.find((a) => a.name === name);
      const hash = /^sha256:([0-9a-f]{64})$/.exec(file?.digest)?.[1];
      if (!hash) throw new Error(`QuickJS ${version}: executable or hash not found`);
      return { url: file.browser_download_url, sha256: hash };
    };
    for (const [system, { scripts: name, intel }] of Object.entries(SYSTEMS)) {
      scripts[system] = intel ? { ...found(name), intel: found(intel) } : found(name);
    }
    scripts.version = version;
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
