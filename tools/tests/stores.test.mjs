import assert from "node:assert/strict";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { pack } from "../stores.mjs";

test("the packages for the stores", () => {
  const dir = mkdtempSync(join(tmpdir(), "qldm-stores-"));
  try {
    for (const { store, folder } of pack(join(dir, "out"))) {
      const files = readdirSync(folder, { recursive: true }).map((f) => f.replaceAll("\\", "/"));
      const manifest = JSON.parse(readFileSync(join(folder, "manifest.json"), "utf8"));
      const { background, content_scripts: scripts } = manifest;
      const named = [...(background.scripts ?? [background.service_worker]), ...scripts.flatMap((s) => s.js), manifest.action.default_popup, ...Object.values(manifest.icons)];
      for (const file of named) assert(files.includes(file), `${store}: ${file} is missing`);
      assert(!files.some((f) => /^site/.test(f)), store);
      for (const f of files.filter((f) => /\.(js|html|css)$/.test(f))) assert(!/youtu|sites\.js/i.test(readFileSync(join(folder, f), "utf8")), `${store}: ${f} names a site`);
      assert(scripts.find((s) => s.js.includes("video.js")).exclude_matches.length, store);
      assert.equal("key" in manifest, false);
      assert.equal("browser_specific_settings" in manifest, store === "firefox");
      assert.equal("service_worker" in background, store === "chrome");
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
