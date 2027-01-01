// Test server. Options are set in the URL:
// With hold, the last part is sent only after release(name).
//   /name.ext?film=picture|sound&size=BYTES&rate=BYTES_PER_SECOND&hold&whole&status=404&link=NAME&user=NAME:PASSWORD&page

import { createHash, createHmac } from "node:crypto";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { crc32, deflateRawSync } from "node:zlib";
import { sleep } from "../extension/browsers.mjs";

const known = new Map();
export function content(name, size) {
  const key = `${name} ${size}`;
  if (!known.has(key)) {
    const block = Buffer.concat(Array.from({ length: 2048 }, (_, i) => createHmac("sha256", name).update(String(i)).digest()));
    known.set(key, Buffer.alloc(size, block));
  }
  return known.get(key);
}
const FILMS = { picture: "h264.mp4", sound: "aac.mp4" };
export function film(kind, name, size) {
  const real = readFileSync(new URL(`../../crates/mux/tests/files/${FILMS[kind]}`, import.meta.url));
  const head = Buffer.from("....free");
  head.writeUInt32BE(size - real.length);
  return Buffer.concat([real, head, content(name, size).subarray(real.length + 8)]);
}
export const digest = (bytes) => createHash("sha256").update(bytes).digest("hex");

// A ZIP archive with compressed files.
export function zip(files) {
  const parts = [];
  const directory = [];
  let at = 0;
  for (const [name, body] of Object.entries(files)) {
    const packed = deflateRawSync(body);
    // Flags (names in UTF-8), method, time, date, checksum, sizes, length of the name
    const facts = Buffer.alloc(24);
    facts.writeUInt16LE(0x800, 0);
    facts.writeUInt16LE(8, 2);
    facts.writeUInt16LE(0x5a21, 6);
    facts.writeUInt32LE(crc32(body), 8);
    facts.writeUInt32LE(packed.length, 12);
    facts.writeUInt32LE(body.length, 16);
    facts.writeUInt16LE(Buffer.byteLength(name), 20);
    const head = Buffer.concat([Buffer.from("PK\x03\x04\x14\0", "latin1"), facts, Buffer.from(name)]);
    const place = Buffer.alloc(14);
    place.writeUInt32LE(at, 10);
    directory.push(Buffer.from("PK\x01\x02\x14\0\x14\0", "latin1"), facts, place, Buffer.from(name));
    parts.push(head, packed);
    at += head.length + packed.length;
  }
  const list = Buffer.concat(directory);
  const end = Buffer.alloc(22);
  end.write("PK\x05\x06", "latin1");
  const count = Object.keys(files).length;
  end.writeUInt16LE(count, 8);
  end.writeUInt16LE(count, 10);
  end.writeUInt32LE(list.length, 12);
  end.writeUInt32LE(at, 16);
  return Buffer.concat([...parts, list, end]);
}

export async function site() {
  const asked = [];
  const refuse = new Set();
  const expired = new Set();
  const pages = new Map();
  const html = new Map();
  // Contents of files that are not generated
  const files = new Map();
  const released = new Set();
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, "http://localhost");
    const name = decodeURIComponent(url.pathname.slice(1));
    const q = url.searchParams;
    asked.push({ name, range: req.headers.range, link: q.get("link") });
    if (html.has(name)) return res.writeHead(200, { "content-type": "text/html" }).end(html.get(name));
    if (pages.has(name) && !req.headers["x-command-line"]) return res.writeHead(200, { "content-type": "text/html" }).end("<!doctype html>A page whose video only yt-dlp finds");
    if (pages.has(name)) {
      const page = pages.get(name);
      const body = Buffer.from(typeof page === "string" ? page : JSON.stringify(page));
      return res.writeHead(200, { connection: "close", "content-length": body.length }).end(body);
    }
    if (q.has("status") && !refuse.has(`${name} is there now`)) return res.writeHead(Number(q.get("status"))).end();
    if (expired.has(q.get("link"))) return res.writeHead(403).end();
    if (q.has("page")) return res.writeHead(200, { "content-type": "text/html" }).end("<!doctype html>Sign in");
    if (q.has("user") && req.headers.authorization !== `Basic ${Buffer.from(q.get("user")).toString("base64")}`) return res.writeHead(401).end();
    const size = Number(q.get("size") ?? 100_000);
    const body = files.has(name) ? files.get(name) : q.has("film") ? film(q.get("film"), name, size) : content(name, size);
    const range = q.has("whole") ? null : /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "");
    const from = range ? Number(range[1]) : 0;
    const to = range?.[2] ? Math.min(Number(range[2]), body.length - 1) : body.length - 1;
    res.writeHead(range ? 206 : 200, {
      "content-type": "application/octet-stream",
      "content-length": to - from + 1,
      ...(q.has("whole") ? {} : { "accept-ranges": "bytes", etag: `"${name.length}-${body.length}"` }),
      ...(range ? { "content-range": `bytes ${from}-${to}/${body.length}` } : {}),
    });
    const rate = Number(q.get("rate") ?? Infinity);
    const step = Math.min(256 * 1024, Math.max(2048, Math.floor(rate / 20)));
    for (let at = from; at <= to && !res.destroyed; at += step) {
      while (q.has("hold") && !released.has(name) && at + step > body.length - 256 * 1024 && !res.destroyed) await sleep(50);
      const more = res.write(body.subarray(at, Math.min(at + step, to + 1)));
      if (rate !== Infinity) await sleep((step / rate) * 1000);
      else if (!more) await new Promise((done) => (res.once("drain", done), res.once("close", done)));
    }
    res.end();
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return {
    asked,
    pages,
    html,
    files,
    release: (name) => released.add(name),
    expire: (link) => expired.add(link),
    bringBack: (name) => refuse.add(`${name} is there now`),
    url: (name, q = {}) => `http://127.0.0.1:${server.address().port}/${encodeURIComponent(name)}?${new URLSearchParams(q)}`,
    close: () => (server.close(), server.closeAllConnections()),
  };
}
