// Tests of the extension for the stores, next to the one from the installation folder.
//
//   node tests/extension/store.mjs [chrome|edge|brave] [--shown]

import { mkdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { pack } from "../../tools/stores.mjs";
import { chromium, installed, report, sleep, until } from "./browsers.mjs";

const root = fileURLToPath(new URL("../..", import.meta.url));
const [name = "edge"] = process.argv.slice(2).filter((w) => !w.startsWith("--"));
const path = Object.fromEntries(installed())[name];
if (!path) throw new Error(`${name} is not installed`);
const dir = join(root, "target", "test-files", "extension", `store-${process.pid}`);
mkdirSync(dir, { recursive: true });
const store = pack(join(dir, "stores")).find((s) => s.store === "chrome");

const film = readFileSync(join(root, "target", "test-files", "extension", "long.mp4")).toString("base64");
const page = `<!doctype html><title>Film</title><video controls muted autoplay width="640" height="360" src="data:video/mp4;base64,${film}"></video>`;
const hasButton = (tab) => tab.run(`!!document.querySelector("download-video-button")`);

// Without a data folder of its own, the browser would reach the installed application.
const env = { ...process.env, QLDM_DATA: join(dir, "data") };
const browser = await chromium(path, { dir, extension: join(root, "extension"), env, shown: process.argv.includes("--shown") });
let id;
try {
  const tests = {
    async "the settings go over, and the copy from the installation folder removes itself"() {
      await browser.inExtension(`chrome.storage.sync.set({ minMb: 7, excluded: ["example.net"] })`);
      id = await browser.load(store.folder);
      if (id === browser.id) throw new Error("both have the same ID");
      // There is no answer from an extension that removes itself.
      browser.inWorker(`void makeWay([${JSON.stringify("p".repeat(32))}, ${JSON.stringify(id)}])`).catch(() => {});
      const popup = await browser.open(`chrome-extension://${id}/popup.html`);
      await until("the settings", async () => JSON.stringify(await popup.run(`chrome.storage.sync.get(["minMb", "excluded"])`)) === `{"excluded":["example.net"],"minMb":7}`);
      await until("the other extension to go", () => popup.run(`chrome.runtime.sendMessage(${JSON.stringify(browser.id)}, {}).then(() => false, (e) => /Receiving end/.test(e.message))`));
      await popup.close();
    },
    async "the video button is there on an ordinary site"() {
      const tab = await browser.openAs("https://films.example/one", page);
      await until("the button", () => hasButton(tab));
      await tab.close();
    },
    async "neither the button nor the popup offers videos on a site that is left out"() {
      const tab = await browser.openAs("https://www.youtube.com/watch?v=abcdefghijk", page);
      await sleep(2500);
      if (await hasButton(tab)) throw new Error("there is a button");
      const popup = await browser.open(`chrome-extension://${id}/popup.html`);
      const reply = await popup.run(`chrome.runtime.sendMessage({ video: { tab: { id: 1, url: "https://www.youtube.com/watch?v=abcdefghijk" }, look: true } })`);
      if (reply !== null) throw new Error(JSON.stringify(reply));
      await popup.close();
    },
  };
  for (const [what, test] of Object.entries(tests)) {
    try {
      await test();
      console.log(`${name}: ok      ${what}`);
    } catch (e) {
      process.exitCode = 1;
      console.log(`${name}: FAILED  ${what}: ${e.message}`);
      report(what, e.message);
    }
  }
} finally {
  await browser.close();
  await sleep(300);
  rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}
