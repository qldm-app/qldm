// Sets up a separate copy of the application for each test.

import { execFileSync, spawn, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { sleep } from "../extension/browsers.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = dirname(dirname(here));
export const PROGRAMS = ["qldm", "qldmd", "qldm-host", "qldm-desktop", "qldm-window"];

export function setUp(name, profile = process.env.PROFILE ?? "debug") {
  const dir = join(root, "target", "test-files", "desktop", `${name}-${process.pid}`);
  const programs = join(dir, "programs");
  mkdirSync(programs, { recursive: true });
  for (const p of PROGRAMS) copyFileSync(join(root, "target", profile, `${p}.exe`), join(programs, `${p}.exe`));
  mkdirSync(join(dir, "files"));
  const env = { ...process.env, QLDM_DATA: join(dir, "data"), QLDM_COMPONENTS: join(dir, "components"), QLDM_REMOTE_ADDRESS: "127.0.0.1" };
  const log = join(dir, "data", "windows.log");
  const qldm = (...args) => execFileSync(join(programs, "qldm.exe"), args, { env, encoding: "utf8" });
  return {
    dir,
    programs,
    env,
    files: join(dir, "files"),
    qldm,
    playHelpers: () => {
      const program = [profile, "debug"].map((p) => join(root, "target", p, "stand-in.exe")).find(existsSync);
      if (!program) throw new Error("stand-in.exe is missing: cargo build");
      execFileSync(program, ["install", env.QLDM_COMPONENTS]);
    },
    fill: (count) => execFileSync([profile, "debug"].map((p) => join(root, "target", p, "stand-in.exe")).find(existsSync), ["fill", String(count)], { env, stdio: "pipe" }),
    checkFilm: (file) => execFileSync([profile, "debug"].map((p) => join(root, "target", p, "stand-in.exe")).find(existsSync), ["check-film", file], { stdio: "pipe" }),
    list: () => JSON.parse(execFileSync(join(programs, "qldm.exe"), ["queue", "list", "--json"], { env, encoding: "utf8", maxBuffer: 1 << 28 })),
    mistakes: () => (existsSync(log) ? readFileSync(log, "utf8").trim() : ""),
    async cleanUp() {
      spawnSync(join(programs, "qldm-desktop.exe"), ["--quit"], { env });
      try {
        qldm("browser", "uninstall");
      } catch {
      }
      for (let i = 0; i < 40 && existsSync(dir); i++) {
        try {
          rmSync(dir, { recursive: true, force: true });
        } catch {
          await sleep(250);
        }
      }
    },
  };
}

// Runs a function of native.ps1.
export function native(pid, what, more = {}) {
  const words = Object.entries(more).flatMap(([k, v]) => [`-${k}`, String(v)]);
  const r = spawnSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(here, "native.ps1"), "-Process", pid, "-Do", what, ...words], { encoding: "utf8" });
  if (r.status) throw new Error(`${what}: ${r.stderr.trim().split("\n")[0]}`);
  return r.stdout.trim();
}

export function start(place, ...args) {
  const began = performance.now();
  const child = spawn(join(place.programs, "qldm-desktop.exe"), args, { env: place.env, stdio: ["ignore", "ignore", "inherit"] });
  return { child, pid: child.pid, began, ended: new Promise((done) => child.once("exit", done)) };
}
