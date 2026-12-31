// Release tasks, see docs/RELEASING.md.
//
//   node tools/release.mjs key <folder>            creates the signing key for updates
//   node tools/release.mjs add "<change>"          adds an entry to the "Unreleased" section of CHANGELOG.md
//   node tools/release.mjs version patch|minor     increments the version
//   node tools/release.mjs notes                   prints the release notes of the current version
//   node tools/release.mjs sign <url> <folder>     creates and signs update.json for the packages in the folder
//
// <url> is https://github.com/<owner>/<project>/releases. QLDM_SIGNING_KEY contains the private key in PEM format.

import { execFileSync } from "node:child_process";
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const at = (...path) => join(root, ...path);
const read = (path) => readFileSync(path, "utf8");
const PUBLIC = at("installer", "update.pub");
const CHANGES = at("CHANGELOG.md");
const NEXT = "\n## Unreleased\n";

const version = () => /^version = "([^"]+)"/m.exec(read(at("Cargo.toml")))[1];
/// The raw bytes of an Ed25519 public key.
const raw = (key) => createPublicKey(key).export({ type: "spki", format: "der" }).subarray(-32).toString("hex");

function makeKey(folder) {
  const file = join(folder, "update-key.pem");
  if (existsSync(file)) throw new Error(`${file} already exists. Installed versions would reject updates signed with a different key`);
  const { privateKey } = generateKeyPairSync("ed25519");
  mkdirSync(folder, { recursive: true });
  writeFileSync(file, privateKey.export({ type: "pkcs8", format: "pem" }), { flag: "wx", mode: 0o600 });
  writeFileSync(PUBLIC, `${raw(privateKey)}\n`);
  console.log(`Created ${file}. Keep a backup, and do not commit it.`);
}

const numbers = (v) => v.split(".").map(Number);
const newest = (all) => all.sort((a, b) => numbers(a).map((n, i) => n - numbers(b)[i]).find((d) => d) ?? 0).at(-1);

/// Increments the highest released version. Automatic releases exist only as tags.
function raise(part) {
  const old = version();
  const tags = execFileSync("git", ["tag", "--list", "v*"], { cwd: root, encoding: "utf8" }).split(/\s+/);
  const released = tags.map((t) => t.slice(1)).filter((v) => /^\d+\.\d+\.\d+$/.test(v));
  const [major, minor, patch] = numbers(newest([old, ...released]));
  const next = part === "minor" ? `${major}.${minor + 1}.0` : `${major}.${minor}.${patch + 1}`;
  const change = (path, from, to) => {
    const text = read(path);
    if (!text.includes(from)) throw new Error(`${path} does not contain ${from}`);
    writeFileSync(path, text.replace(from, to));
  };
  change(at("Cargo.toml"), `\nversion = "${old}"`, `\nversion = "${next}"`);
  change(at("extension", "manifest.json"), `"version": "${old}"`, `"version": "${next}"`);
  // workspace packages have no source
  const lock = read(at("Cargo.lock")).split("\n\n");
  const ours = (p) => p.includes("[[package]]") && !p.includes("\nsource = ");
  writeFileSync(at("Cargo.lock"), lock.map((p) => (ours(p) ? p.replace(`\nversion = "${old}"`, `\nversion = "${next}"`) : p)).join("\n\n"));
  change(CHANGES, NEXT, `\n## ${next}\n`);
  console.log(next);
}

/// Adds an entry to the "Unreleased" section.
function add(line) {
  const text = read(CHANGES);
  const begun = text.includes(NEXT) ? text : text.replace(/\n## /, `${NEXT}\n\n## `);
  writeFileSync(CHANGES, begun.replace(NEXT, `${NEXT}\n- ${line}`).replace(/(\n- [^\n]*)\n\n(- )/, "$1\n$2"));
}

function notes() {
  const parts = `${read(CHANGES)}\n`.split("\n## ");
  const text = parts.find((p) => p.startsWith(`${version()}\n`))?.slice(version().length).trim();
  if (!text) throw new Error(`CHANGELOG.md has no section for ${version()}`);
  return text;
}

function describe(address, folder) {
  const secret = process.env.QLDM_SIGNING_KEY;
  if (!secret) throw new Error("QLDM_SIGNING_KEY is not set");
  const key = createPrivateKey(secret);
  const expected = (process.env.QLDM_UPDATE_KEY ?? read(PUBLIC)).trim();
  if (raw(key) !== expected) throw new Error("the private key does not match installer/update.pub");
  const file = (name) => {
    const data = readFileSync(join(folder, name));
    return { url: `${address}/download/v${version()}/${name}`, size: data.length, sha256: createHash("sha256").update(data).digest("hex") };
  };
  const json = JSON.stringify(
    {
      version: version(),
      notes: notes(),
      page: `${address}/tag/v${version()}`,
      setup: file(`QLDM-${version()}-setup.exe`),
      appimage: file(`QLDM-${version()}-x86_64.AppImage`),
      dmg: file(`QLDM-${version()}.dmg`),
    },
    null,
    2,
  );
  const signature = sign(null, Buffer.from(json), key);
  if (!verify(null, Buffer.from(json), createPublicKey(key), signature)) throw new Error("signature verification failed");
  writeFileSync(join(folder, "update.json"), json);
  writeFileSync(join(folder, "update.json.sig"), signature);
  console.log(json);
}

const [what, one, two] = process.argv.slice(2);
if (what === "key" && one) makeKey(resolve(one));
else if (what === "add" && one) add(one);
else if (what === "version" && ["patch", "minor"].includes(one)) raise(one);
else if (what === "notes") console.log(notes());
else if (what === "sign" && two) describe(one.replace(/\/$/, ""), resolve(two));
else {
  console.error("release.mjs key <folder> | add <change> | version patch|minor | notes | sign <url> <folder>");
  process.exit(2);
}
