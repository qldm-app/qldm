// A peer that has a torrent, see crates/torrent/examples/give.rs.

import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { until } from "../extension/browsers.mjs";
import { digest } from "./site.mjs";

/** `sizes` are those of the files in MB, `rate` is the upload limit in bytes per second. */
export async function giver(dir, name, sizes, rate) {
  const target = join(fileURLToPath(new URL("../..", import.meta.url)), "target");
  const executable = process.platform === "win32" ? "give.exe" : "give";
  const program = [process.env.PROFILE ?? "debug", "debug"].map((p) => join(target, p, "examples", executable)).find(existsSync);
  if (!program) throw new Error(`${executable} is missing: cargo build -p qldm-torrent --example give`);
  mkdirSync(dir, { recursive: true });
  const child = spawn(program, [dir, name, ...sizes.map(String)], { env: { ...process.env, GIVE_RATE: String(rate) }, stdio: ["pipe", "pipe", "inherit"] });
  let said = "";
  child.stdout.on("data", (b) => (said += b));
  const [file, link, address] = await until(`the one who gives ${name}`, () => (said.split("\n").length > 3 && said.trim().split(/\r?\n/)));
  const same = (there, part) => digest(readFileSync(join(there, "Data", part))) === digest(readFileSync(join(dir, name, "Data", part)));
  return { file, link, address, same, end: () => new Promise((done) => (child.once("exit", done), child.stdin.end())) };
}
