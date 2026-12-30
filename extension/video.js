// Shows a download button on videos and a panel with the available formats.

(() => {
  const TAG = "download-video-button";
  const NAME = chrome.runtime.getManifest().short_name;
  const SMALLEST = { width: 240, height: 130 };
  const STAYS = 4000;

  document.querySelectorAll(TAG).forEach((old) => old.remove());

  const alive = () => !!chrome.runtime?.id;
  const inRoots = new WeakSet();
  const began = new WeakMap();
  let on = false;
  const hidden = new WeakMap();
  const here = () => location.href.split("#")[0];
  let current = null;
  let ui = null;
  let look = null;

  // Access to closed shadow roots, where some sites place their players.
  const closedRoot = (element) => {
    try {
      return element.openOrClosedShadowRoot ?? chrome.dom?.openOrClosedShadowRoot(element) ?? element.shadowRoot;
    } catch {
      return null;
    }
  };

  const special = globalThis.site;
  const inList = () => !!special?.hasList();

  // Excludes small videos such as previews.
  function fits(video, byPointer) {
    if (hidden.get(video) === here() || !video.isConnected || document.fullscreenElement || special?.hasVideo() === false) return false;
    if (video.mediaKeys || video.readyState < 1 || video.duration < 5) return false;
    if (!byPointer && video.loop && video.muted && !video.controls) return false;
    const r = video.getBoundingClientRect();
    if (r.width < SMALLEST.width || r.height < SMALLEST.height) return false;
    if (r.bottom < 60 || r.right < 60 || r.top > innerHeight - 60 || r.left > innerWidth - 60) return false;
    return video.checkVisibility?.({ opacityProperty: true, visibilityProperty: true }) ?? true;
  }

  function heard(event) {
    if (!on || !alive()) return;
    const video = event.target;
    if (!(video instanceof HTMLVideoElement)) return;
    if (event.type === "loadstart") began.set(video, Date.now());
    else if (event.type === "timeupdate") {
      if (video === current) follow();
      else if (!current && fits(video)) show(video);
    } else if (event.type === "emptied") {
      if (video === current && !ui?.panel) leave();
    } else if (event.type === "encrypted" || event.type === "loadedmetadata" || event.type === "playing") {
      if (fits(video)) show(video);
      else if (video === current && (!ui?.panel || video.mediaKeys || event.type === "encrypted")) leave();
      if (video === current) follow();
    }
  }

  const EVENTS = ["loadstart", "loadedmetadata", "playing", "timeupdate", "emptied", "encrypted"];
  function listenIn(root) {
    if (inRoots.has(root)) return;
    inRoots.add(root);
    for (const e of EVENTS) root.addEventListener(e, heard, { capture: true, passive: true });
  }

  let moved = 0;
  function pointed(event) {
    if (!on || event.timeStamp - moved < 150) return;
    moved = event.timeStamp;
    if (!alive()) return;
    offerList();
    if (ui && event.target === ui.host) return wake();
    const { clientX: x, clientY: y } = event;
    const under = (video) => {
      const r = video.getBoundingClientRect();
      return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom && fits(video, true);
    };
    let video = [...document.getElementsByTagName("video")].slice(0, 50).find(under);
    if (!video) {
      const roots = new Set(event.composedPath().filter((n) => n instanceof ShadowRoot));
      if (event.target instanceof Element) roots.add(closedRoot(event.target));
      for (const root of roots) {
        const inside = root?.querySelectorAll("video");
        if (!inside?.length) continue;
        listenIn(root);
        video ??= [...inside].find(under);
      }
    }
    if (video) show(video);
  }

  const make = (tag, className, text, more) => Object.assign(document.createElement(tag), { className: className ?? "", textContent: text ?? "" }, more);
  const onClick = (element, act) => {
    element.addEventListener("click", (event) => {
      if (event.isTrusted) act(event);
    });
    return element;
  };
  const button = (className, text, act, more) => onClick(make("button", className, text, { type: "button", ...more }), act);

  function icon(path) {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 16 16");
    svg.setAttribute("aria-hidden", "true");
    const line = document.createElementNS("http://www.w3.org/2000/svg", "path");
    line.setAttribute("d", path);
    svg.append(line);
    return svg;
  }

  // An element above the page, with the given parts in a closed shadow root.
  function stage(...parts) {
    const host = document.createElement(TAG);
    for (const [name, value] of Object.entries({ all: "initial", position: "fixed", "z-index": "2147483647", left: "0", top: "0", width: "max-content", display: "block" }))
      host.style.setProperty(name, value, "important");
    const root = host.attachShadow({ mode: "closed" });
    try {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync(STYLE);
      root.adoptedStyleSheets = [sheet];
    } catch {
      root.append(make("style", "", STYLE));
    }
    const skin = make("div", "skin");
    skin.append(...parts);
    root.append(skin);
    for (const e of ["click", "dblclick", "auxclick", "mousedown", "mouseup", "pointerdown", "pointerup", "contextmenu", "wheel", "focusin", "touchstart", "touchend"])
      host.addEventListener(e, (event) => event.stopPropagation(), { passive: true });
    return { host, root, skin };
  }

  const ARROW = "M8 2v8m0 0L4.8 6.8M8 10l3.2-3.2M2.5 12.5h11";
  function barOf(main, hide) {
    const away = button("away", "", hide, { title: t("Hide"), ariaLabel: t("Hide this button") });
    away.append(icon("M4.5 4.5l7 7m0-7l-7 7"));
    const bar = make("div", "bar");
    bar.append(main, away);
    return bar;
  }

  function build() {
    const main = button("main", "", () => (ui.panel ? closePanel() : openPanel()), { ariaExpanded: "false", ariaHasPopup: "dialog" });
    main.append(icon(ARROW), t("Download this video"));
    const bar = barOf(main, () => (hidden.set(current, here()), leave()));
    let rests = 0;
    main.addEventListener("pointerenter", () => (rests = setTimeout(() => prepare(true), 120)));
    main.addEventListener("pointerleave", () => clearTimeout(rests));
    return { ...stage(bar), bar, main, panel: null };
  }

  let whole = null;
  let hiddenList = "";
  const openList = () => chrome.runtime.sendMessage({ list: location.href }).catch(() => ({ unreachable: true }));

  // Shows a button on the page of a playlist.
  function offerList() {
    const wanted = on && window === top && location.pathname === "/playlist" && inList() && hiddenList !== here();
    if (!wanted) return whole?.host.remove();
    if (whole?.host.isConnected) return;
    if (!whole) {
      const text = make("span", "", t("Download this playlist"), { role: "status" });
      const main = button("main", "", async () => {
        const reply = await openList();
        if (!reply?.ok) text.textContent = wrong(reply ?? {});
        setTimeout(() => (text.textContent = t("Download this playlist")), 5000);
      });
      main.append(icon(ARROW), text);
      whole = stage(barOf(main, () => ((hiddenList = here()), offerList())));
      for (const [name, value] of Object.entries({ left: "auto", top: "auto", right: "28px", bottom: "28px" })) whole.host.style.setProperty(name, value, "important");
    }
    wear();
    document.documentElement.append(whole.host);
  }

  // Applies the appearance of the application window. Without it, that of the browser applies.
  function wear() {
    for (const shown of [ui, whole]) if (shown) dress(shown.skin);
  }
  function dress(skin) {
    skin.className = `skin ${look ? (look.dark ? "dark" : "light") : ""} ${look?.glass ? "glass" : ""}`;
    skin.dir = texts.direction();
    skin.lang = texts.code();
    const own = look?.colors ?? {};
    const put = (name, value) => (value ? skin.style.setProperty(`--${name}`, value) : skin.style.removeProperty(`--${name}`));
    const usual = look?.dark ? 0.753 : 0.78;
    const part = (look?.transparency ?? 50) / 50;
    put("veil", String(part <= 1 ? 1 - (1 - usual) * part : usual * (1.5 - part / 2)));
    for (const name of ["key", "on-key"]) put(name, own[name]);
    // Glass has its own text colors, which can be read on any background.
    for (const name of ["pane", "up2", "up3", "ink", "dim", "line"]) put(name, look?.glass ? null : own[name]);
    put("field", look?.glass ? null : own.bg);
    put("sheet", look?.glass && !look.dark ? own.bg : own.sheet);
    if (look?.glass && own.bg) put("pane", `rgb(${own.bg.match(/\w\w/g).map((c) => parseInt(c, 16)).join(" ")} / var(--veil))`);
  }

  function show(video) {
    if (ui?.panel && video !== current) return;
    if (!ui) {
      ui = build();
      wear();
    }
    current = video;
    if (!ui.host.isConnected) document.documentElement.append(ui.host);
    place();
    wake();
    prepare(false);
  }

  let prepared = "";
  function prepare(near) {
    if (!current || ui.panel || !alive()) return;
    const about = asked(undefined);
    const key = `${near} ${about.at} ${about.src || current.src}`;
    if (key === prepared) return;
    prepared = key;
    chrome.runtime.sendMessage({ prepare: { ...about, near } }).catch(() => {});
  }

  function leave() {
    current = null;
    closePanel();
    ui?.host.remove();
  }

  let sleeper = 0;
  function wake() {
    ui.bar.classList.remove("asleep");
    clearTimeout(sleeper);
    sleeper = setTimeout(() => {
      if (ui?.panel || !current) return;
      if (current.paused || ui.bar.matches(":hover, :focus-within")) return wake();
      ui.bar.classList.add("asleep");
    }, STAYS);
  }

  function place() {
    if (!current || !ui) return;
    if (!ui.panel && !fits(current, true)) return leave();
    const video = current.getBoundingClientRect();
    const width = ui.host.offsetWidth;
    const right = Math.min(video.right, document.documentElement.clientWidth) - 10;
    const left = Math.max(4, right - width);
    let top = Math.max(video.top, 0) + 10;
    if (ui.panel) top = Math.max(4, Math.min(top, innerHeight - ui.host.offsetHeight - 6));
    const to = `translate(${Math.round(left)}px, ${Math.round(top)}px)`;
    if (ui.at !== to) ui.host.style.setProperty("transform", (ui.at = to), "important");
  }

  const size = (bytes) => {
    const units = ["B", "KB", "MB", "GB", "TB"];
    let i = 0;
    for (; bytes >= 1024 && i < units.length - 1; i++) bytes /= 1024;
    return `${i && bytes < 100 ? bytes.toFixed(1) : Math.round(bytes)} ${units[i]}`;
  };
  const clock = (seconds) => {
    const s = Math.round(seconds);
    const two = (n) => String(n).padStart(2, "0");
    return s >= 3600 ? `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`;
  };
  // Reads a time such as 1:02:03, 2:30.5 or 90.
  const secondsOf = (time) => (/^(\d+:){0,2}\d+(\.\d*)?$/.test(time) ? time.split(":").reduce((all, n) => all * 60 + Number(n), 0) : NaN);
  const languageName = (code, name) => {
    let known = "";
    try {
      known = new Intl.DisplayNames([navigator.language, "en"], { type: "language" }).of(code);
    } catch {
    }
    return name && name !== code ? name : known || code;
  };

  let port = null;
  let beat = 0;

  function say(message) {
    try {
      port?.postMessage(message);
    } catch {
      closePanel();
    }
  }

  function openPanel() {
    if (!alive()) return leave();
    ui.panel = make("section", "panel", "", { role: "dialog", ariaLabel: t("Download with {name}", { name: NAME }), tabIndex: -1 });
    ui.panel.append(make("div", "body"));
    subject = null;
    ui.bar.after(ui.panel);
    ui.main.ariaExpanded = "true";
    port = chrome.runtime.connect({ name: "video" });
    port.onMessage.addListener(told);
    port.onDisconnect.addListener(() => {
      port = null;
      if (ui?.panel && !ui.panel.dataset.over) problem({ error: t("The connection to {name} was lost", { name: NAME }) });
    });
    beat = setInterval(() => say({ here: true }), 10_000);
    search();
    ui.panel.focus({ preventScroll: true });
  }

  function closePanel() {
    clearInterval(beat);
    port?.disconnect();
    port = null;
    ui?.panel?.remove();
    if (ui) {
      ui.panel = null;
      ui.main.ariaExpanded = "false";
      if (current) wake();
      place();
    }
  }

  const fill = (...parts) => {
    if (!ui?.panel) return;
    ui.panel.replaceChildren(...parts.flat().filter(Boolean));
    place();
  };

  const asked = (source) => ({ source, at: location.href, src: /^https?:/i.test(current?.currentSrc ?? "") ? current.currentSrc : "", since: began.get(current) ?? 0 });
  let subject = null;

  const search = (source) => {
    const before = subject;
    subject = { at: here(), src: current?.currentSrc, early: false };
    subject.early = !!before && before.at !== subject.at && before.src === subject.src;
    fill(make("p", "wait", t("Loading formats…"), { role: "status" }));
    say({ look: asked(source) });
  };

  function follow() {
    place();
    if (!ui?.panel || ui.panel.dataset.over || !subject || !current || current.readyState < 1) return;
    const src = current.currentSrc;
    if (here() !== subject.at || (src !== subject.src && (subject.early || /^https?:/i.test(src)))) search();
  }

  function told(message) {
    if (!ui?.panel) return;
    if (message.folders && !message.found) return useFolders(message);
    if (message.found) return choose(message);
    if (message.taken) {
      ui.panel.dataset.over = "yes";
      fill(make("p", "good", t("Added to {name}.", { name: NAME }), { role: "status" }));
      return setTimeout(() => ui?.panel?.dataset.over && closePanel(), 2500);
    }
    problem(message);
  }

  function others({ sources, source }) {
    if (!sources || sources.length < 2) return null;
    const select = make("select", "", "", { ariaLabel: t("Found on this page") });
    select.append(...sources.map((s, i) => make("option", "", { stream: t("Stream"), file: t("File"), page: t("Page") }[s.kind] + (s.name ? `: ${s.name}` : "") + (s.size ? `, ${size(s.size)}` : ""), { value: i, selected: i === source })));
    select.addEventListener("change", (event) => event.isTrusted && search(Number(select.value)));
    const label = make("label", "row", `${t("Source")} `);
    label.append(select);
    return label;
  }

  const rough = (about, bytes) => (about ? t("about {size}", { size: size(bytes) }) : size(bytes));
  const site = () => location.hostname.replace(/^www\./, "");
  const footer = () => {
    const foot = make("footer");
    foot.append(
      button("link", t("More options"), () => (say({ open: true }), closePanel()), { title: t("Opens {name}", { name: NAME }) }),
      button("link", t("Disable on {site}", { site: site() }), () => (say({ never: location.hostname }), leave()))
    );
    return foot;
  };

  const wrong = (reply) => (reply.unreachable ? t("{name} is not installed or not set up for this browser.", { name: NAME }) : `${reply.error ?? t("The download failed")}`.replace(/^./, (c) => c.toUpperCase()).replace(/\.?$/, "."));
  function problem(message) {
    fill(make("p", "bad", wrong(message), { role: "alert" }), others(message), button("", t("Retry"), () => (port ? search(message.source) : (closePanel(), openPanel()))), footer());
  }

  const label = (c) => {
    const height = c.height ?? (c.kind === "video" && current?.videoHeight ? Math.min(current.videoHeight, current.videoWidth || Infinity) : null);
    if (c.kind === "audio") return { m4a: "M4A", opus: "Opus", mp3: "MP3", ogg: "Ogg" }[c.ext] ?? c.ext.toUpperCase();
    return `${height ? `${height}p` : t("Video")}${c.fps > 30 ? ` ${c.fps} fps` : ""}${c.hdr ? " HDR" : ""}`;
  };

  const OTHER = "other";
  let useFolders = () => {};

  function choose({ found, last, sources, source, folders, folder }) {
    if (found.entries?.length) {
      const text = make("p", "", t("“{title}” is a playlist. Number of videos: {number}", { title: found.title, number: found.entries.length }));
      return fill(text, others({ sources, source }), button("primary", t("Open in {name}", { name: NAME }), () => (say({ open: true }), closePanel())), footer());
    }
    const head = make("header");
    const tile = make("span", "tile");
    tile.append(icon("M2 3h12v10H2zM6.5 5.8 10 8l-3.5 2.2z"));
    const about = make("div");
    about.append(make("h2", "", found.title || document.title || t("Video"), { title: found.title }), make("span", "dim", [site(), found.seconds && clock(found.seconds)].filter(Boolean).join(", ")));
    head.append(tile, about);

    const like = (c) => last && !c.more && c.kind === last.kind && c.ext === last.ext && (c.height ?? 0) <= (last.height ?? Infinity) && (last.kind === "audio" || (c.codec === last.codec));
    const chosen = Math.max(0, found.choices.findIndex(like));
    const list = make("div", "choices", "", { role: "radiogroup", ariaLabel: t("Quality") });
    const rows = found.choices.map((c, i) => {
      const row = make("label", `choice${c.more ? " more" : ""}`);
      const input = make("input", "", "", { type: "radio", name: "choice", value: i, checked: i === chosen });
      const bytes = c.bytes ? rough(c.about, c.bytes) : "";
      const detail = c.kind === "audio" ? (c.ext === "mp3" && !c.formats.length ? "" : t("Audio only")) : [c.ext.toUpperCase(), c.codec].filter(Boolean).join(", ");
      row.append(input, make("span", "what", label(c)), make("span", "dim", detail), make("span", "size", bytes));
      return row;
    });
    list.append(...rows);
    const more = found.choices.some((c) => c.more) && button("link", t("All formats…"), () => (list.classList.add("all"), more.remove(), place()));

    const audio = make("select", "", "", { ariaLabel: t("Audio language") });
    audio.append(...(found.audio ?? []).map((a) => make("option", "", languageName(a.language, a.name) + (a.main ? ` (${t("original")})` : ""), { value: a.main ? "" : a.language })));
    const spoken = make("label", "row", `${t("Audio")} `);
    spoken.append(audio);

    const texts = make("details", "texts");
    const count = make("summary", "", t("Subtitles"));
    const boxes = (found.subtitles ?? []).slice(0, 200).map((s) => {
      const row = make("label", "check");
      row.append(make("input", "", "", { type: "checkbox", value: s.language }), languageName(s.language, s.name) + (s.automatic ? ` (${t("auto-generated")})` : ""));
      return row;
    });
    texts.append(count, ...boxes);
    const ticked = () => [...texts.querySelectorAll("input:checked")].map((i) => i.value);
    texts.addEventListener("change", () => (count.textContent = ticked().length ? `${t("Subtitles")} (${ticked().length})` : t("Subtitles")));
    texts.addEventListener("toggle", place);

    const now = () => found.choices[Number(list.querySelector("input:checked")?.value ?? 0)];

    const makeup = make("p", "dim makeup", "", { role: "status" });
    const smaller = button("link", "", () => {
      list.classList.add("all");
      more?.remove?.();
      const row = rows[Number(smaller.value)];
      row.querySelector("input").checked = true;
      row.scrollIntoView({ block: "nearest" });
      changed();
    });
    function changed() {
      const c = now();
      texts.hidden = c?.kind === "audio" || !boxes.length;
      makeup.textContent = c?.kind === "video" && c.sound && c.bytes > c.sound ? t("Video {video}, audio {audio}", { video: rough(c.about, c.bytes - c.sound), audio: rough(c.about, c.sound) }) : "";
      makeup.hidden = !makeup.textContent;
      const same = found.choices.filter((o) => o.kind === "video" && o.bytes && o.height === c?.height && (o.fps ?? 0) >= (c.fps ?? 0) && o.hdr === c.hdr);
      const least = same.reduce((a, b) => (b.bytes < a.bytes ? b : a), c ?? {});
      smaller.hidden = !(c?.kind === "video" && c.bytes && least.bytes < c.bytes * 0.8);
      smaller.value = found.choices.indexOf(least);
      if (!smaller.hidden) smaller.textContent = t("Smaller file: {size} ({codec})", { size: size(least.bytes), codec: least.codec });
      place();
    }
    list.addEventListener("change", changed);

    const chapters = found.chapters ?? [];
    const [WHOLE, TIME, EACH] = ["whole", "time", "each"];
    const part = make("select", "", "", { ariaLabel: t("Part") });
    part.append(
      make("option", "", t("Whole video"), { value: WHOLE }),
      make("option", "", t("Selected time"), { value: TIME }),
      ...(chapters.length ? [make("option", "", t("Each chapter as a file"), { value: EACH })] : []),
      ...chapters.map((c, i) => make("option", "", `${clock(c.start)}  ${c.title || t("Chapter {}").replace("{}", i + 1)}`, { value: i }))
    );
    const parted = make("label", "row", `${t("Part")} `);
    parted.append(part);
    const times = make("div", "row times", "", { hidden: true });
    const [from, to] = [[t("From"), "0:00"], [t("To"), found.seconds ? clock(found.seconds) : ""]].map(([name, placeholder]) => {
      const time = make("input", "text", "", { type: "text", maxLength: 12, spellcheck: false, placeholder, ariaLabel: name });
      const label = make("label", "", `${name} `);
      label.append(time);
      times.append(label);
      return time;
    });
    const mistake = make("p", "bad", t("Enter times such as 1:20 and 3:45"), { role: "alert", hidden: true });
    times.addEventListener("input", () => ((mistake.hidden = true), place()));
    part.addEventListener("change", () => {
      times.hidden = part.value !== TIME;
      mistake.hidden = true;
      if (!times.hidden) from.focus();
      place();
    });
    // Nothing for the whole video, and undefined for times that are not valid
    const wanted = () => {
      if (part.value === WHOLE) return null;
      if (part.value === EACH) return { each: true };
      if (part.value !== TIME) return { chapter: Number(part.value) };
      const [start, end] = [from.value.trim() ? secondsOf(from.value.trim()) : 0, to.value.trim() ? secondsOf(to.value.trim()) : 1e6];
      return start < end && !(start >= found.seconds) ? { start, end } : undefined;
    };

    const name = make("input", "text", "", { type: "text", value: found.title || document.title, maxLength: 200, spellcheck: false, ariaLabel: t("File name") });
    const named = make("label", "row", `${t("Name")} `);
    named.append(name);
    const where = make("select", "", "", { ariaLabel: t("Folder") });
    let chosenFolder = 0;
    useFolders = ({ folders, folder }) => {
      chosenFolder = folder ?? 0;
      where.replaceChildren(
        ...(folders ?? []).map((f, i) => make("option", "", i ? f : t("Default: {folder}", { folder: f }), { value: i, selected: i === chosenFolder })),
        make("option", "", t("Browse…"), { value: OTHER })
      );
    };
    useFolders({ folders, folder });
    where.addEventListener("change", () => {
      if (where.value !== OTHER) return (chosenFolder = Number(where.value));
      where.value = chosenFolder;
      say({ folder: true });
    });
    const saved = make("label", "row", `${t("Folder")} `);
    saved.append(where);

    const go = button("primary", t("Download"), () => {
      const { kind, ext, formats, height, codec } = now();
      const part = wanted();
      mistake.hidden = part !== undefined;
      place();
      if (part === undefined) return from.focus();
      go.disabled = true;
      go.textContent = t("Starting…");
      say({ take: { kind, ext, formats, height, codec, subtitles: kind === "audio" ? [] : ticked(), audio: audio.value || null, name: name.value.trim(), folder: chosenFolder, part } });
    });
    fill(head, list, more, makeup, smaller, parted, times, mistake, found.audio?.length > 1 && spoken, texts, named, folders?.length > 0 && saved, others({ sources, source }), go, inList() && button("", t("Entire playlist…"), async () => {
      const reply = await openList();
      if (reply?.ok) closePanel();
      else problem(reply ?? {});
    }), footer());
    changed();
    rows[chosen]?.scrollIntoView({ block: "nearest" });
  }

  const STYLE = `
    .skin { color-scheme: light dark;
      --pane: light-dark(#ffffff, #181c1f); --sheet: light-dark(#ffffff, #181c1f); --field: light-dark(#f7f8f8, #101315); --up2: light-dark(#e9ecec, #20262a); --up3: light-dark(#dde2e2, #2a3136);
      --ink: light-dark(#14191b, #eceff0); --dim: light-dark(#566165, #9aa4a8); --line: light-dark(#14191b17, #ffffff14); --edge: light-dark(#7c888d, #77838a);
      --key: light-dark(#ec5f00, #ff7f2a); --on-key: #1c0d02; --flow: var(--key); --good: light-dark(#0b7466, #1baf9a); --bad: light-dark(#b3362b, #f08a80);
      --rim: 0 0 #0000; --round: 10px; --capsule: 9px; --backdrop: none; }
    .skin.dark { color-scheme: dark; }
    .skin.light { color-scheme: light; }
    .skin.glass {
      --pane: light-dark(rgb(247 248 248 / var(--veil)), rgb(16 19 21 / var(--veil))); --sheet: light-dark(#f0f3f5, #181c1f); --field: light-dark(#ffffff66, #10131550); --up2: light-dark(#14191b0d, #ffffff14); --up3: light-dark(#14191b1a, #ffffff22);
      --ink: light-dark(#0c1011, #f6f8f8); --dim: light-dark(#2f393c, #d6dddf); --line: light-dark(#14191b26, #ffffff24); --edge: light-dark(#56616a, #98a3a9);
      --flow: light-dark(color-mix(in srgb, var(--key) 80%, #000), var(--key)); --good: light-dark(#006d5c, #4fd0bd); --bad: light-dark(#7d1c14, #ffc4bd);
      --rim: inset .8px 1.2px 1px light-dark(#fffffff2, #ffffff6b), inset -.8px -1px 1px light-dark(#ffffff80, #ffffff29);
      --round: 16px; --capsule: 999px; }
    .skin.glass.light { --backdrop: blur(28px) saturate(1.6) brightness(1.12); }
    .skin.glass.dark { --backdrop: blur(28px) saturate(1.6) brightness(.72); }
    * { box-sizing: border-box; margin: 0; scrollbar-width: thin; scrollbar-color: color-mix(in srgb, var(--edge) 60%, transparent) transparent; }
    [hidden] { display: none !important; }
    .bar, .panel { font: 13px/1.45 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif; color: var(--ink); text-align: start; letter-spacing: normal; cursor: default; user-select: none; background: var(--pane); backdrop-filter: var(--backdrop); }
    .bar { display: flex; width: max-content; margin-inline-start: auto; border-radius: 17px; box-shadow: 0 0 0 1px var(--line), 0 2px 10px rgb(0 0 0 / .35), var(--rim); transition: opacity .2s, visibility .2s; overflow: hidden; }
    .bar.asleep { opacity: 0; visibility: hidden; }
    button, select, input { font: inherit; color: inherit; }
    button { display: inline-flex; align-items: center; justify-content: center; gap: 7px; min-height: 34px; padding: 4px 14px; border: 0; border-radius: var(--capsule); background: var(--up2); box-shadow: var(--rim); font-weight: 600; }
    button:hover:enabled { background: var(--up3); }
    button:disabled { opacity: .6; }
    .bar button { border-radius: 0; background: none; box-shadow: none; padding: 4px 8px 4px 13px; }
    .bar button:hover:enabled { background: var(--up2); }
    .bar .away { padding: 4px 11px 4px 8px; color: var(--dim); }
    svg { flex: none; width: 15px; height: 15px; fill: none; stroke: currentColor; stroke-width: 1.7; stroke-linecap: round; stroke-linejoin: round; }
    .away svg { width: 13px; height: 13px; }
    .main svg { color: var(--flow); }
    .panel { display: flex; flex-direction: column; gap: 10px; width: min(372px, calc(100vw - 12px)); max-height: calc(100vh - 56px); overflow-y: auto; margin-top: 7px; padding: 16px; border-radius: calc(var(--round) * 1.4); box-shadow: 0 0 0 1px light-dark(#0000001f, #ffffff1c), 0 14px 40px light-dark(#00000040, #0000008c), var(--rim); outline: none; }
    header { display: flex; gap: 12px; align-items: center; }
    header div { min-width: 0; }
    .tile { display: grid; place-items: center; flex: none; width: 42px; height: 42px; border-radius: 10px; color: var(--flow); background: color-mix(in srgb, var(--flow) 20%, transparent); box-shadow: var(--rim); }
    .tile svg { width: 20px; height: 20px; stroke-width: 1.3; }
    h2 { font: 600 15px/1.35 "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif; display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: 2; overflow: hidden; overflow-wrap: anywhere; }
    .dim, .size { color: var(--dim); }
    .choices { display: flex; flex-direction: column; gap: 1px; max-height: 240px; min-height: 60px; margin: 0 -8px; overflow-y: auto; }
    .choice { position: relative; display: grid; grid-template-columns: minmax(84px, auto) 1fr auto; gap: 10px; align-items: center; flex: none; min-height: 34px; padding: 4px 12px; border-radius: 8px; }
    .choice input { position: absolute; opacity: 0; }
    .choice:hover { background: var(--up2); }
    .choice:has(:checked), .choice:has(:checked) :is(.dim, .size) { background: var(--key); color: var(--on-key); }
    .choice:has(:focus-visible) { outline: 2px solid var(--ink); outline-offset: -2px; }
    .choice.more { display: none; }
    .all .choice.more { display: grid; }
    .what { font-weight: 600; white-space: nowrap; }
    .size { font-variant-numeric: tabular-nums; white-space: nowrap; }
    input { accent-color: var(--key); margin: 0; }
    .row { display: flex; align-items: center; justify-content: space-between; gap: 10px; color: var(--dim); font-weight: 600; white-space: nowrap; }
    select, .text { min-height: 34px; border: 1px solid var(--line); border-radius: var(--capsule); background: var(--field); color: var(--ink); font-weight: 400; }
    option { background: var(--sheet); color: var(--ink); }
    select { padding: 4px 10px; min-width: 0; max-width: 272px; }
    .text { flex: 0 1 272px; width: 272px; min-width: 0; padding: 4px 13px; user-select: text; cursor: text; }
    .text:focus { border-color: var(--key); outline: none; }
    .row > select { flex: 0 1 272px; }
    .times { justify-content: end; gap: 14px; }
    .times .text { width: 84px; margin-inline-start: 4px; }
    .makeup { margin-top: -4px; }
    .check { display: flex; align-items: center; gap: 8px; padding: 3px 2px; }
    .texts[open] { max-height: 150px; overflow-y: auto; flex: none; }
    summary { font-weight: 600; color: var(--dim); }
    .primary { background: var(--key); color: var(--on-key); box-shadow: none; min-height: 38px; flex: none; }
    .primary:hover:enabled { background: var(--key); opacity: .9; }
    .link { align-self: start; min-height: 28px; margin: 0 -10px; padding: 2px 10px; background: none; box-shadow: none; color: var(--dim); }
    .link:hover:enabled { background: var(--up2); color: var(--ink); }
    .good { color: var(--good); font-weight: 600; } .bad { color: var(--bad); overflow-wrap: anywhere; }
    footer { display: flex; justify-content: space-between; gap: 20px; }
    :focus-visible { outline: 2px solid var(--ink); outline-offset: -2px; }
    @media (prefers-reduced-motion: reduce) { .bar { transition: none; } }`;

  const keys = (event) => {
    if (!ui || event.target !== ui.host) return;
    event.stopImmediatePropagation();
    if (event.type !== "keydown" || !ui.panel) return;
    if (event.key === "Escape") {
      closePanel();
      ui.main.focus();
    } else if (event.key === "Enter" && event.isTrusted && !event.isComposing && ui.root.activeElement?.matches(".text")) {
      ui.panel.querySelector(".primary")?.focus();
    }
  };
  for (const e of ["keydown", "keyup", "keypress", "beforeinput", "input", "paste", "copy", "cut"]) window.addEventListener(e, keys, true);
  window.addEventListener("pointermove", pointed, { capture: true, passive: true });
  window.addEventListener("scroll", () => current && place(), { capture: true, passive: true });
  // The appearance may have been changed in the application window in the meantime.
  const back = (event) => event.isTrusted && !document.hidden && (ui || whole) && alive() && chrome.runtime.sendMessage({ dress: true }).catch(() => {});
  window.addEventListener("focus", back);
  document.addEventListener("visibilitychange", back);
  window.addEventListener("resize", () => current && place(), { passive: true });
  document.addEventListener("fullscreenchange", () => current && (document.fullscreenElement ? leave() : 0));
  window.addEventListener("pointerdown", (event) => ui?.panel && event.isTrusted && event.target !== ui.host && closePanel(), { capture: true, passive: true });
  if (special) document.addEventListener(special.changed, () => alive() && offerList());
  listenIn(document);

  // Applies the settings of the popup.
  function obey(settings) {
    const site = location.hostname;
    on = settings.videoButton && !settings.noButton.some((s) => site === s || site.endsWith(`.${s}`));
    if (!on) leave();
    offerList();
  }
  const read = () => chrome.storage.sync.get({ videoButton: true, noButton: [] }).then(obey, () => {});
  read();
  chrome.storage.local.get("look").then((saved) => ((look = saved.look ?? null), wear()), () => {});
  chrome.storage.onChanged.addListener((changes, area) => {
    if (area === "sync" && alive()) read();
    if (area === "local" && changes.look) (look = changes.look.newValue ?? null), wear();
  });
})();
