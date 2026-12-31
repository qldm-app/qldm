// Controls windows through UI Automation, using ui.ps1.

import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { sleep, until } from "../extension/browsers.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const KEYS = { Enter: 13, Escape: 27, Space: 32, PageUp: 33, PageDown: 34, End: 35, Home: 36, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Delete: 46, Tab: 9, F2: 113, Menu: 93, Backspace: 8, ",": 188 };
const held = ({ shift, ctrl } = {}) => (shift ? 1 : 0) + (ctrl ? 2 : 0);

export function helper() {
  const child = spawn("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(here, "ui.ps1")], { stdio: ["pipe", "pipe", "inherit"] });
  const waiting = [];
  createInterface({ input: child.stdout }).on("line", (line) => waiting.shift()?.(JSON.parse(line)));
  let ended = false;
  child.on("exit", () => ((ended = true), waiting.splice(0).forEach((w) => w({ error: "the helper has ended" }))));
  const ask = async (what, more = {}) => {
    const answer = await new Promise((done) => {
      if (ended) return done({ error: "the helper has ended" });
      waiting.push(done);
      child.stdin.write(`${JSON.stringify({ do: what, ...more })}\n`);
    });
    if (answer.error) throw new Error(`${what}: ${answer.error}`);
    return answer.ok;
  };
  return { ask, close: () => child.stdin.end() };
}

export const processOf = (help, programs, name = "qldm-window") => help.ask("process", { name, path: join(programs, `${name}.exe`) });

export async function windows(help, pid) {
  return (await help.ask("windows", { process: pid })).map(([id, title, x, y, width, height, dpi]) => ({ id, title, x, y, width, height, dpi }));
}

export async function view(help, pid, title = "QLDM") {
  const found = await until(`the window "${title}"`, async () => (await windows(help, pid)).find((w) => w.title === title));
  return over(help, found.id);
}

export function over(help, window) {
  const read = async () => {
    let raw;
    // Reading fails while elements are being replaced.
    for (const pause of [80, 250, 500, 1000, 0]) {
      raw = await help.ask("read", { window }).catch((e) => {
        if (!pause) throw e;
      });
      if (raw) break;
      await sleep(pause);
    }
    const all = raw.map(([depth, role, name, value, toggled, selected, enabled, focus, off, x, y, width, height]) => ({ depth, role, name: name.replaceAll("\u200e", ""), value, on: toggled === null ? null : toggled === "On", selected, enabled, focus, off, x, y, width, height }));
    const bar = all.findIndex((e) => e.role === "TitleBar");
    const after = bar < 0 ? 0 : all.findIndex((e, i) => i > bar && e.depth <= all[bar].depth);
    return bar < 0 ? all : [...all.slice(0, bar), ...(after < 0 ? [] : all.slice(after))];
  };
  const fits = (e, name, role) => (!role || e.role === role) && (name instanceof RegExp ? name.test(e.name) : e.name === name);
  const find = async (name, role) => (await read()).find((e) => fits(e, name, role)) ?? null;
  const wait = (name, role) => until(`${role ?? "something"} called ${name}`, () => find(name, role));
  const click = async (name, { role, top, ...how } = {}) => {
    let last = null;
    const e = await until(`${name} to be clickable`, async () => {
      const e = (await read()).filter((e) => fits(e, name, role) && e.width > 0 && e.enabled && !e.off).at(top ? -1 : 0);
      // Rows of a list glide to a new place.
      const rests = role !== "ListItem" || last === e?.y;
      last = e?.y;
      return rests && e;
    });
    await help.ask("click", { window, x: e.x + (e.width >> 1), y: e.y + (e.height >> 1), held: held(how), right: how.right, times: how.times, frame: how.frame }).catch((why) => {
      throw new Error(`${name} at ${[e.x, e.y, e.width, e.height]}: ${why.message}`);
    });
    await sleep(e.role === "Edit" ? 150 : 60);
    return e;
  };
  return {
    window,
    read,
    find,
    wait,
    click,
    gone: (name, role) => until(`${name} to go`, async () => !(await find(name, role))),
    key: (key, how) => help.ask("key", { window, key: KEYS[key] ?? key.toUpperCase().charCodeAt(0), held: held(how) }),
    // Turns the mouse wheel down over an element, or to the right. `name` can also be an element that was read before.
    scroll: async (name, steps, across = false) => {
      const e = Number.isInteger(name.x) ? name : await wait(name);
      await help.ask("wheel", { window, x: e.x + 10, y: e.y + 10, by: (across ? 120 : -120) * steps, across });
      await sleep(400);
    },
    type: (text) => help.ask("type", { window, text }),
    picture: (file) => help.ask("picture", { window, file }),
    size: (width, height) => help.ask("size", { window, width, height }),
    close: () => help.ask("close", { window }),
    text: async () => (await read()).map((e) => `${"  ".repeat(e.depth)}${e.role} "${e.name}"${e.value != null ? ` = ${e.value}` : ""}${e.on != null ? (e.on ? " [on]" : " [off]") : ""}${e.selected ? " [selected]" : ""}${e.focus ? " [focus]" : ""}${e.enabled ? "" : " [disabled]"}`).join("\n"),
    sleep,
  };
}
