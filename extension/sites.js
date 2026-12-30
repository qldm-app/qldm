// Reads the video and playlist from the addresses of sites that need it, and the formats known to their player.
// The versions for the extension stores do not contain this file, see tools/stores.mjs.

globalThis.sites = (() => {
  const parsed = (url) => {
    try {
      return new URL(url);
    } catch {
      return null;
    }
  };
  const isYouTube = (url) => /(^|\.)youtube(-nocookie)?\.com$/.test(parsed(url)?.hostname ?? "");

  function idOf(url) {
    if (!isYouTube(url)) return null;
    const { pathname, searchParams } = parsed(url);
    const id = pathname === "/watch" ? searchParams.get("v") : /^\/(?:shorts|live|embed)\/([^/]+)/.exec(pathname)?.[1];
    return /^[\w-]{11}$/.test(id ?? "") ? id : null;
  }

  // Runs in the page.
  function readPlayer(id) {
    const players = ["movie_player", "shorts-player"].map((name) => document.getElementById(name));
    for (const player of [...players, document.querySelector(".html5-video-player")]) {
      const r = player?.getPlayerResponse?.();
      if (r?.videoDetails?.videoId !== id) continue;
      const formats = r.streamingData?.adaptiveFormats ?? [];
      if (r.videoDetails.isLive || !formats.length || formats.some((f) => f.drmFamilies)) return { none: true };
      const number = (n) => Number(n) || undefined;
      const text = (t) => (t === undefined ? undefined : String(t).slice(0, 200));
      return {
        title: text(r.videoDetails.title),
        known: {
          seconds: number(r.videoDetails.lengthSeconds),
          formats: formats.slice(0, 300).map((f) => ({
            id: text(f.itag),
            mime: text(f.mimeType),
            width: number(f.width),
            height: number(f.height),
            label: text(f.qualityLabel),
            fps: number(f.fps),
            hdr: / HDR/.test(f.qualityLabel ?? ""),
            bytes: number(f.contentLength),
            rate: number(f.averageBitrate ?? f.bitrate),
            channels: number(f.audioChannels),
            language: text(f.audioTrack?.id?.split(".")[0]),
            language_name: text(f.audioTrack?.displayName),
            main: f.audioTrack?.audioIsDefault ?? true,
            evened: !!f.isDrc,
          })),
          subtitles: (r.captions?.playerCaptionsTracklistRenderer?.captionTracks ?? []).slice(0, 200).map((c) => ({
            language: text(c.languageCode),
            name: text(c.name?.simpleText ?? c.name?.runs?.map((run) => run.text).join("")) ?? "",
            automatic: c.kind === "asr",
          })),
        },
      };
    }
    return null;
  }

  return {
    // Whether only the page itself is a source, not the media it loads.
    hasOnlyPage: isYouTube,

    // The address of the video without the parts that do not belong to it.
    addressOf(url) {
      const id = idOf(url);
      return id ? `https://www.youtube.com/watch?v=${id}` : url;
    },

    // The playlist named by an address. Mixes (RD...) are generated for each viewer and have no end.
    listOf(url) {
      const list = isYouTube(url) && parsed(url).searchParams.get("list");
      return /^(?!RD(?!CLAK))[\w-]{2,}$/.test(list || "") ? `https://www.youtube.com/playlist?list=${list}` : null;
    },

    async knownOnPage({ tab, frameId }, url) {
      const id = idOf(url);
      if (!id) return {};
      for (let i = 0; i < 10; i++) {
        const told = await chrome.scripting
          .executeScript({ target: { tabId: tab.id, frameIds: [frameId] }, world: "MAIN", func: readPlayer, args: [id] })
          .then(([r]) => r?.result, () => ({ none: true }));
        if (told) return told;
        await new Promise((done) => setTimeout(done, 200));
      }
      return {};
    },
  };
})();
