// node --test "tools/tests/*.test.mjs"

import assert from "node:assert";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { isSigned } from "../openpgp.mjs";

// Checksums and signature of yt-dlp 2026.12.12
const read = (name) => readFileSync(new URL(name, import.meta.url));
const [data, signature] = [read("SHA2-256SUMS"), read("SHA2-256SUMS.sig")];

test("a real signature", () => assert(isSigned(data, signature)));

test("nothing else passes", () => {
  const changed = (from, at, by) => {
    const other = Buffer.from(from);
    other[at] ^= by;
    return other;
  };
  assert(!isSigned(changed(data, 10, 1), signature), "one changed bit");
  assert(!isSigned(Buffer.alloc(0), signature));
  const body = signature.subarray(3);
  const hashed = 6 + body.readUInt16BE(4);
  const [from, to] = [3 + hashed + 2, 3 + hashed + 4 + body.readUInt16BE(hashed)];
  for (let at = 0; at < signature.length; at++) {
    if (isSigned(data, changed(signature, at, 0x10))) assert(at >= from && at < to, `byte ${at}`);
  }
  for (let length = 0; length < signature.length; length++) {
    assert(!isSigned(data, signature.subarray(0, length)), `cut after ${length}`);
  }
});
