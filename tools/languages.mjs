// Updates the translations in the folder languages from the texts in the source code.
//
//   node tools/languages.mjs            removes texts that are no longer used, sorts the files, lists what is missing
//   node tools/languages.mjs --check    changes nothing; fails if something is missing or wrong
//   node tools/languages.mjs --missing CODE    prints the missing texts of a language as JSON
//
// The texts of the browser extension are copied to extension/texts, because it works without the application, too, and
// those of the control page for other devices to crates/daemon/src/web/texts.json.
//
// The key of a text is the English text. Texts with a number have a list with all plural forms of the language, in the
// order of `examples` in crates/language/src/plural.rs.

import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(join(root, path), "utf8").replaceAll("\r\n", "\n");

const TEXT = String.raw`"((?:[^"\\]|\\[^])*)"`;
const unescaped = (text) => text.replace(/\\\n\s*/g, "").replaceAll("\\n", "\n").replace(/\\(["\\'])/g, "$1");

function sources() {
  const rust = ["window", "desktop"].flatMap((name) => {
    const folder = `crates/${name}/src`;
    return readdirSync(join(root, folder), { recursive: true }).map((f) => `${folder}/${f.replaceAll("\\", "/")}`);
  });
  return rust.filter((f) => f.endsWith(".rs")).sort();
}

/** The English texts in the order of the source code, with the singular for texts with a number */
export function texts() {
  const found = new Map();
  const add = (key, one) => {
    if (found.has(key) && found.get(key) !== one) throw new Error(`"${key}" has two singulars or is used with and without a number`);
    found.set(key, one);
  };
  for (const file of sources()) {
    const code = read(file).split(/\n#\[(?:cfg\(test\)|test)\]\n/)[0];
    const calls = new RegExp(String.raw`(?<![\w])(?:t!\(\s*${TEXT}|n!\(((?:[^"]|\n)*?),\s*${TEXT},\s*${TEXT})`, "g");
    for (const [, single, , one, many] of code.matchAll(calls)) single === undefined ? add(unescaped(many), unescaped(one)) : add(unescaped(single), null);
  }
  for (const [key, one] of ofApp()) add(key, one);
  for (const key of [...ofExtension(), ...ofPage()]) if (!found.has(key)) add(key, null);
  return found;
}

/** The texts of the Android app, which reads the files in the folder languages */
function ofApp() {
  const folder = "android/app/src/main/java/app/qldm";
  const calls = new RegExp(String.raw`(?<![\w.])(?:t\(\s*${TEXT}|n\((?:[^"]|\n)*?,\s*${TEXT},\s*${TEXT})`, "g");
  return readdirSync(join(root, folder)).flatMap((f) =>
    [...read(`${folder}/${f}`).matchAll(calls)].map(([, single, one, many]) => (single === undefined ? [unescaped(many), unescaped(one)] : [unescaped(single), null])),
  );
}

function ofExtension() {
  const folder = "extension";
  const scripts = readdirSync(join(root, folder)).filter((f) => f.endsWith(".js"));
  const calls = scripts.flatMap((f) => [...read(`${folder}/${f}`).matchAll(new RegExp(String.raw`(?<![\w.])t\(${TEXT}`, "g"))].map((m) => unescaped(m[1])));
  const page = read(`${folder}/popup.html`);
  const marked = [...page.matchAll(/ data-t>(?:<input[^>]*>)?\s*([^<]+)</g)].map((m) => m[1].trim());
  const labels = [...page.matchAll(/ data-label="([^"]+)"/g)].map((m) => m[1]);
  return [...new Set([...marked, ...labels, ...calls])];
}

/** The texts of the control page for other devices */
const ofPage = () => [...new Set([...read("crates/daemon/src/web/app.js").matchAll(new RegExp(String.raw`(?<![\w.])t\(${TEXT}`, "g"))].map((m) => unescaped(m[1])))];

/** The languages with their number of plural forms */
export function languages() {
  const plural = read("crates/language/src/plural.rs");
  const examples = plural.slice(plural.indexOf("fn examples"), plural.indexOf("fn form"));
  const forms = {};
  for (const [, names, list] of examples.matchAll(/^\s+([\w| ]+) => &\[([\d, ]+)\]/gm)) for (const name of names.split("|")) forms[name.trim()] = list.split(",").length;
  const list = read("crates/language/src/list.rs");
  return [...list.matchAll(/language\(\s*"([\w-]+)",\s*"([^"]+)",\s*"([^"]+)",\s*Plural::(\w+)/g)].map(([, code, name, english, rule]) => ({ code, name, english, forms: forms[rule] }));
}

/** The placeholders of a text, numbered where they have no name */
export function places(text) {
  let position = 0;
  return [...text.matchAll(/\{([^}]*)\}/g)].map(([, hole]) => hole.split(":")[0] || String(position++)).sort();
}

// Except in scripts without spaces between words
const LETTER = /^(?![\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}\p{Script=Lao}\p{Script=Khmer}\p{Script=Myanmar}])\p{L}/u;

/** What is wrong with a translation, or nothing */
export function wrong(key, one, value, forms) {
  const all = one === null ? [value] : value;
  if (one === null ? typeof value !== "string" : !Array.isArray(value) || value.length !== forms) return one === null ? "must be a text" : `needs ${forms} forms`;
  const wanted = [...new Set(places(key))].join();
  for (const text of all) {
    if (typeof text !== "string" || !text.trim()) return "is empty";
    const has = [...new Set(places(text))];
    // The number itself can be missing, for example in "one file".
    const same = has.join() === wanted || (one !== null && [...new Set([...has, "n"])].sort().join() === wanted);
    if (!same) return `has other placeholders: ${text}`;
    if (/^\s/.test(text) && !/^[\s,]/.test(key)) return "starts with a space";
    if (/^\s/.test(key) && LETTER.test(text)) return "needs a space at the start";
  }
}

export function load(code) {
  const path = join(root, "languages", `${code}.json`);
  return existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : {};
}

function main([order, which]) {
  const known = texts();
  const extension = ofExtension();
  const page = [ofPage(), {}];
  let bad = 0;
  const put = (path, content) => {
    const text = `${JSON.stringify(content, null, 1)}\n`;
    if (existsSync(join(root, path)) && read(path) === text) return;
    if (order === "--check") console.log(`${path} is not up to date: node tools/languages.mjs`), bad++;
    else if (Object.keys(content).length) mkdirSync(dirname(join(root, path)), { recursive: true }), writeFileSync(join(root, path), text);
  };
  for (const { code, english, forms } of languages()) {
    if (code === "en" || (which && which !== code)) continue;
    const isStarted = existsSync(join(root, "languages", `${code}.json`));
    if (!isStarted && order !== "--missing") continue;
    const has = load(code);
    const missing = [...known].filter(([key]) => !(key in has));
    if (order === "--missing") {
      console.log(JSON.stringify(Object.fromEntries(missing), null, 1));
      continue;
    }
    const kept = {};
    for (const [key, one] of known) {
      if (!(key in has)) continue;
      const why = wrong(key, one, has[key], forms);
      if (why) console.log(`${code}: "${key}" ${why}`), bad++;
      kept[key] = has[key];
    }
    if (missing.length) console.log(`${code} (${english}): ${missing.length} of ${known.size} missing`), bad++;
    put(`languages/${code}.json`, kept);
    const only = (keys) => Object.fromEntries(keys.filter((key) => key in kept).map((key) => [key, kept[key]]));
    put(`extension/texts/${code}.json`, only(extension));
    page[1][code] = only(page[0]);
  }
  if (!order || order === "--check") put("crates/daemon/src/web/texts.json", page[1]);
  if (order === "--check" && bad) process.exitCode = 1;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main(process.argv.slice(2));
