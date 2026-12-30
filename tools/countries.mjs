// Creates the data of crates/countries.
//
//   node tools/countries.mjs COUNTRIES.csv FLAGS BROWSER
//
// COUNTRIES.csv: "IP to Country Lite" of https://db-ip.com/db/download/ip-to-country-lite (CC BY 4.0), unpacked
// FLAGS: the folder flags/4x3 of https://github.com/lipis/flag-icons (MIT)
// BROWSER: the program file of a Chromium-based browser, which draws the flags
//
// The names of the countries come from the Unicode CLDR data in Node.js.

import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { deflateRawSync } from "node:zlib";
import { languages } from "./languages.mjs";

const [csv, flags, browser] = process.argv.slice(2);
if (!browser) throw new Error("usage: node tools/countries.mjs COUNTRIES.csv FLAGS BROWSER");
const target = join(dirname(fileURLToPath(import.meta.url)), "../crates/countries/data");
const save = (name, bytes) => {
  writeFileSync(join(target, name), bytes);
  console.log(`${name}: ${Math.round(bytes.length / 1024)} KB`);
};
const packed = (bytes) => deflateRawSync(bytes, { level: 9 });
const number = (n) => Buffer.from(Uint32Array.of(n).buffer);

// Ranges: the first address of each, IPv6 only with the first 48 bits. The ranges have no gaps.
const v4 = (text) => text.split(".").reduce((n, part) => n * 256 + Number(part), 0);
const v6 = (text) => {
  const [head, tail] = text.split("::").map((side) => side.split(":").filter(Boolean));
  const all = tail ? [...head, ...Array(8 - head.length - tail.length).fill("0"), ...tail] : head;
  return all.slice(0, 3).reduce((n, part) => n * 65536 + parseInt(part, 16), 0);
};
const ranges = [[], []];
for (const line of readFileSync(csv, "utf8").split("\n")) {
  const [first, , code] = line.trim().split(",");
  if (!code) continue;
  const list = ranges[first.includes(":") ? 1 : 0];
  const start = first.includes(":") ? v6(first) : v4(first);
  if (list.at(-1)?.code === code) continue;
  if (list.at(-1)?.start === start) list.pop();
  list.push({ start, code });
}
if (ranges.some((list) => list.length < 10000 || list[0].start !== 0)) throw new Error(`${csv} is not the expected list`);

const count = new Map();
for (const { code } of ranges.flat()) count.set(code, (count.get(code) ?? 0) + 1);
count.delete("ZZ");
const codes = [...count].sort((a, b) => b[1] - a[1]).map(([code]) => code);
if (codes.length > 255) throw new Error("too many countries");
const index = new Map([["ZZ", 0], ...codes.map((code, i) => [code, i + 1])]);

const parts = ranges.map((list) => {
  const lengths = [];
  let before = 0;
  for (const { start } of list) {
    let n = start - before;
    before = start;
    for (; n > 127; n = Math.floor(n / 128)) lengths.push((n % 128) | 128);
    lengths.push(n);
  }
  return packed(Buffer.concat([number(list.length), Buffer.from(list.map(({ code }) => index.get(code))), Buffer.from(lengths)]));
});
save("ranges.bin", Buffer.concat([number(parts[0].length), ...parts]));

// Names: a block per language in the order of crates/language/src/list.rs, after the end of each block
const names = [codes.join("\n")];
for (const { code } of languages()) {
  const name = new Intl.DisplayNames([code, "en"], { type: "region", style: "short" });
  names.push(codes.map((c) => name.of(c)).join("\n"));
}
const blocks = names.map((text) => packed(Buffer.from(text)));
let end = 4 * blocks.length;
save("names.bin", Buffer.concat([...blocks.map((b) => number((end += b.length))), ...blocks]));

// Flags: one picture with 16 flags of 60 x 45 pixels per row
const work = mkdtempSync(join(tmpdir(), "flags-"));
const rows = Math.ceil(codes.length / 16);
const cells = codes.map((code) => {
  const file = join(resolve(flags), `${code.toLowerCase()}.svg`);
  if (!existsSync(file)) throw new Error(`no flag for ${code}`);
  return `<img src="${pathToFileURL(file)}">`;
});
writeFileSync(join(work, "flags.html"), `<style>body{margin:0;width:960px;font-size:0}img{width:60px;height:45px}</style>${cells.join("")}`);
spawnSync(browser, ["--headless", "--disable-gpu", `--user-data-dir=${join(work, "profile")}`, "--force-device-scale-factor=1", "--default-background-color=00000000",
  `--window-size=960,${rows * 45}`, `--screenshot=${join(work, "flags.png")}`, pathToFileURL(join(work, "flags.html")).href], { stdio: "ignore" });
save("flags.png", readFileSync(join(work, "flags.png")));
rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
