// The texts in the language of the application, or of the browser. The key of a text is the English text.

(() => {
  let chosen = null;
  // Fills {name} with the value `name`.
  globalThis.t = (text, values = {}) => (chosen?.words[text] ?? text.split("|")[0]).replace(/\{(\w+)\}/g, (_, name) => values[name] ?? "");

  const RTL = ["ar", "ckb", "fa", "he", "ps", "sd", "ug", "ur"];
  const use = (texts) => (chosen = texts ?? null);
  const area = chrome.storage?.local;
  globalThis.texts = {
    direction: () => (RTL.includes(chosen?.code) ? "rtl" : "ltr"),
    code: () => chosen?.code ?? "en",
    // The background script keeps the texts in the storage for the pages.
    ready: Promise.resolve(area?.get("texts")).then((saved) => use(saved?.texts), () => {}),
    async choose(code) {
      const texts = await find(code ? [code] : navigator.languages.flatMap(names));
      await globalThis.texts.ready;
      if ((texts?.code ?? null) === (chosen?.code ?? null) && texts?.version === chosen?.version) return false;
      use(texts);
      await area.set({ texts });
      return true;
    },
  };
  area?.onChanged.addListener((changes) => changes.texts && use(changes.texts.newValue));

  // The files that can match a language of the browser, such as "zh-TW"
  function names(tag) {
    const [base, ...rest] = tag.split("-");
    if (base === "zh") return [/hant|tw|hk|mo/i.test(rest) && !/hans/i.test(rest) ? "zh-Hant" : "zh-Hans"];
    if (base === "pt") return [/pt/i.test(rest) ? "pt-PT" : "pt-BR"];
    if (base === "es") return [rest.length && !/es/i.test(rest) ? "es-419" : "es"];
    if (base === "sr") return [/latn/i.test(rest) ? "sr-Latn" : "sr"];
    return [{ no: "nb", tl: "fil", iw: "he", in: "id" }[base] ?? base];
  }

  async function find(codes) {
    const { version } = chrome.runtime.getManifest();
    for (const code of codes) {
      if (code === "en") return null;
      const file = await fetch(chrome.runtime.getURL(`texts/${code}.json`)).catch(() => null);
      if (file?.ok) return { code, version, words: await file.json() };
    }
    return null;
  }
})();
