// Tells video.js where a site shows videos and playlists. The versions for the extension stores do not contain this
// file, see tools/stores.mjs.

globalThis.site = (() => {
  if (!/(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname)) return undefined;
  return {
    hasVideo: () => /^\/(watch|shorts\/|embed\/|live\/)/.test(location.pathname),
    // Whether the address names a playlist. Mixes (RD...) have no end.
    hasList: () => /^(?!RD(?!CLAK))[\w-]{2,}$/.test(new URLSearchParams(location.search).get("list") ?? ""),
    changed: "yt-navigate-finish",
  };
})();
