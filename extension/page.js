// Reports links that are opened with the context menu or Alt+click, see `remember` in background.js.

(() => {
  let told = false;

  function say(message) {
    try {
      chrome.runtime.sendMessage(message).catch(() => {});
    } catch {
    }
  }

  function tell(event) {
    const target = event.composedPath()[0];
    if (!(target instanceof Element)) return;
    const media = target.closest("img, video, audio");
    const urls = [target.closest("a[href]")?.href, media?.currentSrc || media?.src].filter((u) => /^https?:/i.test(u ?? ""));
    if (!urls.length && !told) return;
    told = urls.length > 0;
    say({ save: urls });
  }

  document.addEventListener("contextmenu", tell, true);
  document.addEventListener(
    "mousedown",
    (event) => {
      if (event.button !== 0) return;
      if (event.altKey) return tell(event);
      if (told) say({ save: [] });
      told = false;
    },
    true
  );
})();
