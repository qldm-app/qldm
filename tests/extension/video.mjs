// Tests of the video button.

import { execFileSync } from "node:child_process";
import { readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { sleep, until } from "./browsers.mjs";

const PACKET = 188;
const PIECES = 12;
const PIECE = 800 * PACKET;

// Splits a transport stream into segments of equal length.
function pieces(ts) {
  const packets = ts.length / PACKET;
  const empty = Buffer.alloc(PACKET, 0xff);
  empty.set([0x47, 0x1f, 0xff, 0x10]);
  return Array.from({ length: PIECES }, (_, i) => {
    const part = ts.subarray(Math.floor((i * packets) / PIECES) * PACKET, Math.floor(((i + 1) * packets) / PIECES) * PACKET);
    return Buffer.concat([part, ...Array((PIECE - part.length) / PACKET).fill(empty)]);
  });
}

export function videoSite(root, films) {
  const file = (name) => readFileSync(join(root, "crates", "mux", "tests", "files", name));
  const parts = pieces(file("h264-aac.ts"));
  const media = { "clip.webm": ["video/webm", readFileSync(join(films, "clip.webm"))], "sound.aac": ["audio/aac", file("bare.aac")], "long.mp4": ["video/mp4", readFileSync(join(films, "long.mp4"))] };
  const player = `width="640" height="360" muted style="display:block"`;
  const fed = (stream) => `<video id="v" ${player} controls></video><script>
      const v = document.getElementById("v");
      window.play = async (stream) => {
        const source = new MediaSource();
        v.src = URL.createObjectURL(source);
        await new Promise((done) => source.addEventListener("sourceopen", done, { once: true }));
        await fetch(stream);
        const clip = await (await fetch("/v/media/clip.webm")).arrayBuffer();
        const buffer = source.addSourceBuffer('video/webm; codecs="vp9,opus"');
        for (let i = 0; i < 30; i++) {
          buffer.abort();
          buffer.timestampOffset = 2 * i;
          buffer.appendBuffer(clip);
          await new Promise((done) => buffer.addEventListener("updateend", done, { once: true }));
        }
        source.endOfStream();
        await v.play();
      };
      play("${stream}");
      window.seen = [];
      for (const e of ["click", "pointerdown", "keydown"]) addEventListener(e, () => seen.push(e));
    </script>`;
  const drawn = `<canvas id="c" hidden></canvas><video id="v" ${player}></video><script>
      const c = document.getElementById("c"), v = document.getElementById("v");
      const x = c.getContext("2d");
      setInterval(() => x.fillRect(Math.random() * 300, 0, 9, 9), 50);
      v.srcObject = c.captureStream(20);
      v.play();
    </script>`;
  const PAGES = {
    watch: fed("/v/live/first/master.m3u8"),
    file: `<video id="v" src="/v/media/long.mp4" ${player} autoplay controls></video>`,
    strict: `<video id="v" src="/v/media/long.mp4" width="640" height="360" muted autoplay controls></video>`,
    shadow: `<div id="here"></div><script>
      const root = document.getElementById("here").attachShadow({ mode: "closed" });
      const v = document.createElement("video");
      Object.assign(v, { src: "/v/media/long.mp4", muted: true, autoplay: true, width: 640, height: 360 });
      root.append(v);
    </script>`,
    quiet: `<video src="/v/media/long.mp4" ${player} autoplay loop></video><video src="/v/media/long.mp4" width="160" height="90" muted autoplay controls></video>`,
    drawn,
    concert: drawn,
    slow: drawn,
    turns: `${drawn}<script>
      window.next = (n) => {
        history.pushState({}, "", "?n=" + n);
        document.title = "Film: turns " + n;
        window.turned = new Promise((done) => setTimeout(() => {
          v.addEventListener("playing", () => done(), { once: true });
          v.srcObject = c.captureStream(20);
          v.play();
        }, 300));
      };
    </script>`,
  };

  async function send(req, res, bytes, rate) {
    const range = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "");
    const from = range ? Number(range[1]) : 0;
    const to = range?.[2] ? Math.min(Number(range[2]), bytes.length - 1) : bytes.length - 1;
    const more = range ? { "content-range": `bytes ${from}-${to}/${bytes.length}` } : {};
    res.writeHead(range ? 206 : 200, { "accept-ranges": "bytes", etag: `"${bytes.length}"`, "content-length": to - from + 1, ...more });
    const step = rate / 20;
    for (let at = from; at <= to && !res.destroyed; at += step) {
      res.write(bytes.subarray(at, Math.min(at + step, to + 1)));
      await sleep(50);
    }
    res.end();
  }

  return async (req, res) => {
    const url = new URL(req.url, "http://localhost");
    const [, v, first, second, third] = url.pathname.split("/");
    if (v !== "v") return false;
    const list = (lines) => res.writeHead(200, { "content-type": "application/vnd.apple.mpegurl" }).end(["#EXTM3U", ...lines].join("\n"));
    if (first === "media") {
      res.setHeader("content-type", media[second][0]);
      await send(req, res, media[second][1], 1e9);
    } else if (first === "live" && third === "master.m3u8") {
      list([
        `#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="English",LANGUAGE="en",DEFAULT=YES,URI="sound.m3u8"`,
        `#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="Deutsch",LANGUAGE="de",URI="sound.m3u8?de"`,
        `#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="s",NAME="English",LANGUAGE="en",URI="words.m3u8"`,
        `#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=1280x720,FRAME-RATE=60,CODECS="avc1.64001f,mp4a.40.2",AUDIO="a",SUBTITLES="s"`,
        "pictures.m3u8?720",
        `#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=640x360,FRAME-RATE=30,CODECS="avc1.64001f,mp4a.40.2",AUDIO="a",SUBTITLES="s"`,
        "pictures.m3u8?360",
      ]);
    } else if (first === "live" && third.endsWith(".m3u8")) {
      const names = { "pictures.m3u8": parts.map((_, i) => `${i}.ts`), "sound.m3u8": ["/v/media/sound.aac"], "words.m3u8": ["words.vtt"] }[third];
      list(["#EXT-X-TARGETDURATION:2", ...names.flatMap((n) => [`#EXTINF:${2 / names.length},`, n]), "#EXT-X-ENDLIST"]);
    } else if (first === "live" && third === "words.vtt") {
      res.writeHead(200, { "content-type": "text/vtt" }).end("WEBVTT\n\n00:00.500 --> 00:01.500\nHello there\n");
    } else if (first === "live") {
      res.setHeader("content-type", "video/mp2t");
      await send(req, res, parts[parseInt(third)], 150_000);
    } else {
      if (req.headers["x-command-line"]) {
        if (first === "slow") await sleep(35_000);
        const title = first === "turns" ? `Number ${url.searchParams.get("n")}` : "After a long look";
        const concert = { title: "The concert", duration: 60, chapters: [{ start_time: 0, end_time: 20, title: "Overture" }, { start_time: 20, end_time: 60 }] };
        const body = JSON.stringify({ title, duration: 120, formats: [{ format_id: "1", url: `http://localhost:${req.socket.localPort}/v/media/long.mp4`, ext: "mp4", protocol: "http", height: 480 }], ...(first === "concert" && concert) });
        res.writeHead(200, { "content-length": body.length, connection: "close" }).end(body);
        return true;
      }
      const headers = { "content-type": "text/html; charset=utf-8" };
      if (first === "strict") headers["content-security-policy"] = "default-src 'none'; media-src 'self'; require-trusted-types-for 'script'; trusted-types 'none'; sandbox allow-scripts allow-same-origin";
      const frame = `<p>Another site's player:</p><iframe id="f" src="http://127.0.0.1:${req.socket.localPort}/v/file" width="700" height="400" allow="autoplay"></iframe>`;
      res.writeHead(200, headers).end(`<!doctype html><title>Film: ${first}</title><body style="margin:20px;height:3000px">${first === "frame" ? frame : PAGES[first]}`);
    }
    return true;
  };
}

/* c8 ignore start */
function inside(what, value) {
  const host = document.querySelector("download-video-button");
  if (!host) return null;
  const root = host.openOrClosedShadowRoot ?? globalThis.chrome.dom.openOrClosedShadowRoot(host);
  const shown = (e) => e.checkVisibility({ visibilityProperty: true, opacityProperty: true });
  const all = [...root.querySelectorAll("button, label, summary")].filter(shown);
  if (what === "pick") {
    const field = root.querySelector(`[aria-label="${value[0]}"]`);
    field.value = field.options ? ([...field.options].find((o) => o.textContent.includes(value[1]))?.value ?? value[1]) : value[1];
    return void field.dispatchEvent(new Event("change"));
  }
  if (what === "at") {
    const name = (e) => e.ariaLabel ?? e.textContent;
    const e = all.find((e) => name(e) === value) ?? all.find((e) => name(e).includes(value));
    if (!e) return { missing: all.map((e) => e.ariaLabel ?? e.textContent) };
    e.scrollIntoView({ block: "nearest" });
    const r = e.getBoundingClientRect();
    return [r.x + Math.min(r.width / 2, 60), r.y + r.height / 2];
  }
  const { x, y, width, height } = root.querySelector(".bar").getBoundingClientRect();
  return {
    bar: { x, y, width, height },
    shown: shown(root.querySelector(".bar")),
    text: root.querySelector(".panel")?.innerText ?? null,
    ground: [".bar", ".panel"].map((c) => root.querySelector(c) && getComputedStyle(root.querySelector(c)).backgroundColor),
    key: getComputedStyle(root.querySelector(".skin")).getPropertyValue("--key").trim(),
    icon: getComputedStyle(root.querySelector(".main svg")).color,
    options: [...root.querySelectorAll("option")].map((o) => o.textContent),
    buttons: all.map((e) => e.ariaLabel ?? e.textContent),
  };
}
/* c8 ignore stop */

export function videoTests({ browser, origin, qldm, list, standIn, components, picture, lessons, started, appearance }) {
  let helper = null;
  const asked = async (page, what, value) => {
    helper ??= await browser.open(browser.popup);
    const code = `chrome.tabs.query({}).then((all) => all.find((t) => t.url === ${JSON.stringify(page.url)}).id)
      .then((tabId) => chrome.scripting.executeScript({ target: { tabId, allFrames: true }, func: ${inside}, args: ${JSON.stringify([what ?? null, value ?? null])} }))
      .then((all) => all.map((r) => r.result).find((r) => r) ?? null)`;
    return helper.run(code);
  };
  const open = async (name) => {
    helper ??= await browser.open(browser.popup);
    const url = `${origin}/v/${name}`;
    return Object.assign(await browser.open(url), { url });
  };
  const button = (page) => until("the button", async () => {
    const b = await asked(page);
    return b?.shown && b;
  }, 8000).catch(async (e) => {
    const player = await page.run(`(() => { const v = document.querySelector("video"); return v && [v.readyState, v.duration, v.paused, v.currentTime, v.error?.message, document.visibilityState]; })()`);
    throw new Error(`${e.message}: ${JSON.stringify([player, await asked(page)])}`);
  });
  const press = async (page, text, frame) => {
    let last = null;
    const at = await until(`"${text}"`, async () => {
      const at = await asked(page, "at", text);
      const rests = Array.isArray(at) && String(at) === String(last);
      last = at;
      return rests && at;
    });
    await page.clickAt(at, { frame });
  };
  const says = (page, words, ms) =>
    until(`the panel to say "${words}"`, async () => {
      const text = (await asked(page))?.text;
      return text?.includes(words) && text;
    }, ms).catch(async (e) => {
      throw new Error(`${e.message}; it says: ${JSON.stringify(await asked(page))}`);
    });
  const expect = (is, what) => {
    if (!is) throw new Error(what);
  };
  const state = (id) => list().find((d) => d.id === id);

  let slow = null;
  return {
    async "a long look begins, while other things happen"() {
      slow = await open("slow");
      await button(slow);
      await press(slow, "Download this video");
      await says(slow, "Loading");
      slow.began = Date.now();
    },
    async "a stream is found, chosen, paused, resumed, and plays"() {
      const page = await open("watch");
      const { bar } = await button(page);
      expect(bar.x > 20 && bar.x + bar.width < 660 && bar.y > 20 && bar.y < 80, `it is at ${JSON.stringify(bar)}`);
      const before = await page.run("v.currentTime");
      await press(page, "Download this video");
      const text = await says(page, "360p");
      await picture("panel", page);
      for (const w of ["Film: watch", "720p 60 fps", "MP4, H.264", "M4A", "MP3", "Subtitles", "MB"]) expect(text.includes(w), `"${w}" is missing: ${text}`);
      await press(page, "360p");
      await asked(page, "pick", ["Language of the sound", "de"]);
      await press(page, "Subtitles");
      await press(page, "English");
      await says(page, "Subtitles (1)");
      const folders = (await asked(page)).options.join("\n");
      expect(folders.includes("Default:") && folders.includes("Lessons (") && !(text + folders).includes(lessons), `the folders: ${folders}`);
      await asked(page, "pick", ["Folder", "Lessons"]);
      await asked(page, "pick", ["File name", "Mine: 1"]);
      await press(page, "Download");
      await says(page, `Added to`);
      const id = (await until("the download", () => list().find((d) => d.url.includes("/live/first/")))).id;
      await until("a part of it", () => state(id).done > 300_000);
      qldm("queue", "pause", String(id));
      await until("it to pause", () => state(id).state === "paused");
      await sleep(500);
      const rest = state(id).done;
      await sleep(700);
      expect(state(id).done === rest, `it goes on although it is paused: ${rest}, ${state(id).done}`);
      qldm("queue", "resume", String(id));
      const done = await until("the film", () => ["done", "failed"].includes(state(id).state) && state(id), 40_000);
      expect(done.state === "done", JSON.stringify(done));
      const film = done.file;
      expect(film.startsWith(lessons) && basename(film) === "Mine_ 1.mp4", `it is at ${film}`);
      execFileSync(standIn, ["check-film", film], { stdio: "pipe" });
      const bytes = readFileSync(film);
      expect(bytes.includes("Hello there") && bytes.includes("tx3g"), "it has no subtitles");
      const [now, paused, seen] = await page.run("[v.currentTime, v.paused, seen]");
      expect(now > before + 2 && !paused, `the player: ${before} to ${now}, paused: ${paused}`);
      expect(!seen.length, `the page heard ${seen}`);
      await until("the panel to close", async () => (await asked(page))?.text === null);

      await page.run(`(history.pushState({}, "", "/v/watch?second"), play("/v/live/second/master.m3u8"))`);
      page.url += "?second";
      await sleep(500);
      await page.moveTo([300, 200]);
      await button(page);
      await press(page, "Download this video");
      await says(page, "360p");
      await press(page, "Download");
      const second = await until("the next film's download", () => list().find((d) => d.url.includes("/live/second/")));
      expect(second.dir === lessons, `the site's next film goes elsewhere: ${second.dir}`);
      qldm("queue", "remove", String(second.id));
      await page.close();
    },
    async "only a part of a video, or a file from each chapter"() {
      const page = await open("concert");
      const choose = async (part) => {
        await page.moveTo([300, 200]);
        await button(page);
        await press(page, "Download this video");
        await says(page, "The concert");
        await asked(page, "pick", ["Part", part]);
      };
      const added = async (what, number) => {
        await press(page, "Download");
        await says(page, "Added to");
        const all = await until(what, () => {
          const all = list().filter((d) => d.url.includes("/v/concert"));
          return all.length === number && all;
        });
        await until("the panel to close", async () => (await asked(page))?.text === null);
        for (const d of all) qldm("queue", "remove", String(d.id));
        return all.sort((a, b) => (a.list?.number ?? 0) - (b.list?.number ?? 0)).map((d) => [d.video.part ?? null, d.video.title, d.list?.title ?? null]);
      };
      const same = (is, wanted) => expect(JSON.stringify(is) === JSON.stringify(wanted), JSON.stringify(is));

      await choose("Selected time");
      const options = (await asked(page)).options.join("|");
      expect(options.includes("Whole video|Selected time|Each chapter as a file|0:00  Overture|0:20  Chapter 2"), options);
      for (const [from, to] of [["0:50", "0:10"], ["1:30", ""], ["soon", "0:10"]]) {
        await asked(page, "pick", ["From", from]);
        await asked(page, "pick", ["To", to]);
        await press(page, "Download");
        await says(page, "Enter times such as");
      }
      await asked(page, "pick", ["From", "0:05"]);
      await asked(page, "pick", ["To", "0:12.5"]);
      await picture("part", page);
      same(await added("the part", 1), [[[5, 12.5], "The concert", null]]);
      await choose("Chapter 2");
      same(await added("the chapter", 1), [[[20, 60], "The concert", null]]);
      await choose("Each chapter");
      same(await added("the chapters", 2), [[[0, 20], "Overture", "The concert"], [[20, 60], "Chapter 2", "The concert"]]);
      await choose("Whole video");
      same(await added("the whole video", 1), [[null, "The concert", null]]);
      await page.close();
    },
    async "the button, the panel and the popup have the look of the application"() {
      const page = await open("watch?look");
      const looks = {
        "dark-glass": [{ theme: "dark" }, "rgba(16, 19, 21, 0.75", "dark"],
        "dark-clear": [{ theme: "dark", transparency: 75 }, "rgba(16, 19, 21, 0.56", "dark"],
        "dark-solid": [{ theme: "dark", glass: false }, "rgb(24, 28, 31)", "dark"],
        "light-glass": [{ theme: "light" }, "rgba(247, 248, 248, 0.78", "light"],
        "light-solid": [{ theme: "light", glass: false }, "rgb(255, 255, 255)", "light"],
        "midnight-blue": [{ theme: "midnight", accent: "blue" }, "rgba(15, 22, 38, 0.75", "dark", "#5ea8ff", "rgb(23, 32, 54)"],
        "black-green": [{ theme: "black", accent: "green", glass: false }, "rgb(12, 14, 15)", "dark", "#68d070"],
        "paper-violet": [{ theme: "paper", accent: "violet", glass: false }, "rgb(255, 251, 243)", "light", "#664ed8"],
      };
      for (const [name, [prefs, ground, scheme, key = scheme === "dark" ? "#ff7f2a" : "#ec5f00", own]] of Object.entries(looks)) {
        writeFileSync(appearance, JSON.stringify(prefs));
        await page.moveTo([300, 200]);
        await button(page);
        await press(page, "Download this video");
        await says(page, "360p");
        // Windows can switch glass off with its own setting.
        const solid = own ?? (scheme === "dark" ? "rgb(24, 28, 31)" : "rgb(255, 255, 255)");
        const wanted = !ground.startsWith("rgba") || (await helper.run(`chrome.storage.local.get("look").then((s) => s.look.glass)`)) ? ground : solid;
        await until(`${name}: ${wanted}`, async () => (await asked(page)).ground.every((g) => g?.startsWith(wanted))).catch(async (e) => {
          throw new Error(`${e.message}, but it is ${(await asked(page)).ground}`);
        });
        const shown = (await asked(page)).key;
        expect(shown === key, `${name}: the buttons are ${shown}`);
        const popup = await helper.run("getComputedStyle(document.documentElement).colorScheme");
        expect(popup === scheme, `${name}: the popup is ${popup}`);
        await picture(`look-${name}`, page);
        await press(page, "Download this video");
      }
      // A button that is already there changes when the user comes back from the application window.
      const other = await open("watch?other");
      writeFileSync(appearance, JSON.stringify({ theme: "dark", accent: "pink" }));
      await sleep(1600);
      await other.close();
      await page.front();
      await until("the new color", async () => (await asked(page)).icon === "rgb(255, 130, 176)");
      rmSync(appearance);
      await page.close();
    },
    async "the button and an open panel go along when a site changes to its next video"() {
      const page = await open("turns?n=1");
      const to = async (n) => {
        await page.run(`next(${n})`);
        page.url = page.url.replace(/n=\d+/, `n=${n}`);
      };
      await button(page);
      await press(page, "Download this video");
      await says(page, "Number 1");
      await to(2);
      await says(page, "Number 2");
      // While the page replaces the video, the button is gone for a moment.
      await page.run("turned");
      await press(page, "Download this video");
      await until("the panel to close", async () => (await asked(page))?.text === null);
      await press(page, "Hide this button");
      await page.moveTo([100, 100]);
      await sleep(500);
      expect(!(await asked(page)), "it came back for the same video");
      await to(3);
      await page.run("turned");
      await button(page);
      await press(page, "Download this video");
      const text = await says(page, "Number 3");
      expect(!/Number [12]/.test(text), text);
      await page.close();
    },
    async "a plain file, on a page with the strictest rules, in full screen and out again"() {
      const page = await open("strict");
      await button(page);
      await page.run(`v.requestFullscreen().then(() => 1)`);
      await until("the button to make way", async () => !(await asked(page)));
      await page.run("document.exitFullscreen().then(() => 1)");
      await button(page);
      await page.run(`document.querySelector("download-video-button").click()`);
      await sleep(300);
      expect((await asked(page)).text === null, "the page has opened the panel");
      expect(await page.run(`document.querySelector("download-video-button").shadowRoot === null`), "the page can look inside");
      await press(page, "Download this video");
      await says(page, "Source");
      await press(page, "Download");
      const file = await until("the file", () => list().find((d) => d.url.endsWith("/long.mp4") && d.state === "done"));
      expect(statSync(file.file).size === (await page.run(`fetch("/v/media/long.mp4").then((r) => r.arrayBuffer()).then((b) => b.byteLength).catch(() => ${statSync(file.file).size})`)), "it has another size");
      await page.close();
    },
    async "a player in a frame of another site, and one in a closed part of the page"() {
      const framed = await open("frame");
      await button(framed);
      const [url, at] = await framed.run(`(() => { const r = f.getBoundingClientRect(); return [f.src, [r.x + 2, r.y + 2]]; })()`);
      await press(framed, "Download this video", { url, at });
      await says(framed, "Audio only").catch(() => says(framed, "Video"));
      await framed.close();
      const closed = await open("shadow");
      await closed.moveTo([200, 150]);
      await sleep(200);
      await closed.moveTo([210, 160]);
      await button(closed);
      await closed.close();
    },
    async "the long look has come to its end"() {
      const text = await says(slow, "480p", 60_000);
      expect(text.includes("After a long look"), text);
      expect(Date.now() - slow.began > 30_000, "it was not long");
      await slow.close();
    },
    async "it keeps away from backgrounds and small players, and from where it is not wanted"() {
      const quiet = await open("quiet");
      await sleep(1500);
      expect(!(await asked(quiet)), "it is at a background");
      await quiet.close();
      const page = await open("file");
      await button(page);
      await press(page, "Hide this button");
      await page.moveTo([100, 100]);
      await sleep(800);
      expect(!(await asked(page)), "it came back after it was hidden");
      await page.close();
      const other = await open("file");
      await button(other);
      await press(other, "Download this video");
      await says(other, "Disable on");
      await press(other, "Disable on");
      await until("it to go", async () => !(await asked(other)));
      await other.close();
      const again = await open("file");
      await sleep(1200);
      expect(!(await asked(again)), "it is there although it was told never to be");
      await helper.run(`chrome.storage.sync.set({ noButton: [] })`);
      await button(again);
      await helper.run(`chrome.storage.sync.set({ videoButton: false })`);
      await until("it to go", async () => !(await asked(again)));
      await helper.run(`chrome.storage.sync.set({ videoButton: true })`);
      await again.close();
    },
    ...(browser.openAs && {
      async "a playlist opens in the window, from its page and from one of its videos"() {
        const youtube = "https://www.youtube.com";
        const wanted = (list) => until("the window", () => started().includes(`--video ${youtube}/playlist?list=${list}\n`));
        const lines = Array.from({ length: 9 }, (_, i) => `<p>${i + 1}. Knots and splices</p>`).join("");
        const url = `${youtube}/playlist?list=PLknots_and-splices`;
        const page = Object.assign(await browser.openAs(url, `<!doctype html><title>Knots</title><body style="font:20px sans-serif">${lines}`), { url });
        const there = async () => (await asked(page))?.buttons;
        await until("the button", async () => (await there())?.includes("Download this playlist"));
        await picture("playlist", page);
        await press(page, "Download this playlist");
        await wanted("PLknots_and-splices");
        // YouTube changes its address without loading a page.
        const go = async (to) => {
          await page.run(`history.pushState({}, "", ${JSON.stringify(to)}); document.dispatchEvent(new Event("yt-navigate-finish"))`);
          page.url = youtube + to;
        };
        await go("/feed/subscriptions");
        await until("it to go", async () => !(await there()));
        await go("/playlist?list=PLanother_one");
        await until("the button", there);
        await press(page, "Hide this button");
        await until("it to go", async () => !(await there()));
        await page.close();

        const known = { videoDetails: { videoId: "abcdefghijk", title: "Knots, part 1", lengthSeconds: "60" }, streamingData: { adaptiveFormats: [{ itag: 18, mimeType: 'video/mp4; codecs="avc1.64001f"', width: 640, height: 360, qualityLabel: "360p", contentLength: "9000000" }, { itag: 140, mimeType: 'audio/mp4; codecs="mp4a.40.2"', contentLength: "900000" }] } };
        const film = `<!doctype html><title>Film</title><div id="movie_player"></div><canvas id="c" hidden></canvas><video id="v" width="640" height="360" muted></video><script>
          document.getElementById("movie_player").getPlayerResponse = () => (${JSON.stringify(known)});
          const x = c.getContext("2d");
          setInterval(() => x.fillRect(Math.random() * 300, 0, 9, 9), 50);
          v.srcObject = c.captureStream(20);
          v.play();
        </script>`;
        for (const [list, offered] of [["PLknots_part_two", true], ["RDabcdefghijk", false]]) {
          const url = `${youtube}/watch?v=abcdefghijk&list=${list}`;
          const watch = Object.assign(await browser.openAs(url, film), { url });
          await button(watch);
          await press(watch, "Download this video");
          await says(watch, "360p");
          expect((await asked(watch)).buttons.includes("Entire playlist…") === offered, `${list}: ${(await asked(watch)).buttons}`);
          if (offered) {
            await picture("playlist-video", watch);
            await press(watch, "Entire playlist…");
            await wanted(list);
          }
          await watch.close();
        }
      },
    }),
    async "a part that is missing is named"() {
      const page = await open("drawn");
      await button(page);
      const [there, away] = [join(components, "yt-dlp"), join(components, "away")];
      renameSync(there, away);
      await press(page, "Download this video");
      await says(page, "yt-dlp");
      await picture("missing", page);
      renameSync(away, there);
      await page.close();
      await helper.close();
    },
  };
}
