//! The languages of the interface, sorted by code.

use crate::plural::Plural;

pub struct Language {
    pub code: &'static str,
    /// The name in the language itself
    pub name: &'static str,
    pub english: &'static str,
    pub plural: Plural,
}

const fn language(code: &'static str, name: &'static str, english: &'static str, plural: Plural) -> Language {
    Language {
        code,
        name,
        english,
        plural,
    }
}

pub static ALL: &[Language] = &[
    language("af", "Afrikaans", "Afrikaans", Plural::B),
    language("am", "አማርኛ", "Amharic", Plural::C),
    language("ar", "العربية", "Arabic", Plural::Ar),
    language("as", "অসমীয়া", "Assamese", Plural::C),
    language("az", "Azərbaycanca", "Azerbaijani", Plural::B),
    language("be", "Беларуская", "Belarusian", Plural::Ru),
    language("bg", "Български", "Bulgarian", Plural::B),
    language("bn", "বাংলা", "Bengali", Plural::C),
    language("bs", "Bosanski", "Bosnian", Plural::Sr),
    language("ca", "Català", "Catalan", Plural::B),
    language("ceb", "Cebuano", "Cebuano", Plural::Fil),
    language("ckb", "کوردیی ناوەندی", "Central Kurdish", Plural::B),
    language("cs", "Čeština", "Czech", Plural::Cs),
    language("cy", "Cymraeg", "Welsh", Plural::Cy),
    language("da", "Dansk", "Danish", Plural::B),
    language("de", "Deutsch", "German", Plural::B),
    language("el", "Ελληνικά", "Greek", Plural::B),
    language("en", "English", "English", Plural::B),
    language("eo", "Esperanto", "Esperanto", Plural::B),
    language("es", "Español", "Spanish", Plural::B),
    language(
        "es-419",
        "Español (Latinoamérica)",
        "Spanish (Latin America)",
        Plural::B,
    ),
    language("et", "Eesti", "Estonian", Plural::B),
    language("eu", "Euskara", "Basque", Plural::B),
    language("fa", "فارسی", "Persian", Plural::C),
    language("fi", "Suomi", "Finnish", Plural::B),
    language("fil", "Filipino", "Filipino", Plural::Fil),
    language("fo", "Føroyskt", "Faroese", Plural::B),
    language("fr", "Français", "French", Plural::C),
    language("fy", "Frysk", "West Frisian", Plural::B),
    language("ga", "Gaeilge", "Irish", Plural::Ga),
    language("gd", "Gàidhlig", "Scottish Gaelic", Plural::Gd),
    language("gl", "Galego", "Galician", Plural::B),
    language("gu", "ગુજરાતી", "Gujarati", Plural::C),
    language("ha", "Hausa", "Hausa", Plural::B),
    language("he", "עברית", "Hebrew", Plural::He),
    language("hi", "हिन्दी", "Hindi", Plural::C),
    language("hr", "Hrvatski", "Croatian", Plural::Sr),
    language("ht", "Kreyòl ayisyen", "Haitian Creole", Plural::A),
    language("hu", "Magyar", "Hungarian", Plural::B),
    language("hy", "Հայերեն", "Armenian", Plural::C),
    language("id", "Bahasa Indonesia", "Indonesian", Plural::A),
    language("ig", "Igbo", "Igbo", Plural::A),
    language("is", "Íslenska", "Icelandic", Plural::Is),
    language("it", "Italiano", "Italian", Plural::B),
    language("ja", "日本語", "Japanese", Plural::A),
    language("jv", "Basa Jawa", "Javanese", Plural::A),
    language("ka", "ქართული", "Georgian", Plural::B),
    language("kk", "Қазақша", "Kazakh", Plural::B),
    language("km", "ខ្មែរ", "Khmer", Plural::A),
    language("kn", "ಕನ್ನಡ", "Kannada", Plural::C),
    language("ko", "한국어", "Korean", Plural::A),
    language("ku", "Kurdî (Kurmancî)", "Kurdish", Plural::B),
    language("ky", "Кыргызча", "Kyrgyz", Plural::B),
    language("lb", "Lëtzebuergesch", "Luxembourgish", Plural::B),
    language("lo", "ລາວ", "Lao", Plural::A),
    language("lt", "Lietuvių", "Lithuanian", Plural::Lt),
    language("lv", "Latviešu", "Latvian", Plural::Lv),
    language("mg", "Malagasy", "Malagasy", Plural::C),
    language("mi", "Māori", "Maori", Plural::B),
    language("mk", "Македонски", "Macedonian", Plural::Is),
    language("ml", "മലയാളം", "Malayalam", Plural::B),
    language("mn", "Монгол", "Mongolian", Plural::B),
    language("mr", "मराठी", "Marathi", Plural::B),
    language("ms", "Bahasa Melayu", "Malay", Plural::A),
    language("mt", "Malti", "Maltese", Plural::Mt),
    language("my", "မြန်မာ", "Burmese", Plural::A),
    language("nb", "Norsk bokmål", "Norwegian Bokmål", Plural::B),
    language("ne", "नेपाली", "Nepali", Plural::B),
    language("nl", "Nederlands", "Dutch", Plural::B),
    language("nn", "Norsk nynorsk", "Norwegian Nynorsk", Plural::B),
    language("oc", "Occitan", "Occitan", Plural::C),
    language("or", "ଓଡ଼ିଆ", "Odia", Plural::B),
    language("pa", "ਪੰਜਾਬੀ", "Punjabi", Plural::C),
    language("pl", "Polski", "Polish", Plural::Pl),
    language("ps", "پښتو", "Pashto", Plural::B),
    language("pt-BR", "Português (Brasil)", "Portuguese (Brazil)", Plural::C),
    language("pt-PT", "Português (Portugal)", "Portuguese (Portugal)", Plural::B),
    language("ro", "Română", "Romanian", Plural::Ro),
    language("ru", "Русский", "Russian", Plural::Ru),
    language("rw", "Ikinyarwanda", "Kinyarwanda", Plural::A),
    language("sd", "سنڌي", "Sindhi", Plural::B),
    language("si", "සිංහල", "Sinhala", Plural::C),
    language("sk", "Slovenčina", "Slovak", Plural::Cs),
    language("sl", "Slovenščina", "Slovenian", Plural::Sl),
    language("so", "Soomaali", "Somali", Plural::B),
    language("sq", "Shqip", "Albanian", Plural::B),
    language("sr", "Српски", "Serbian", Plural::Sr),
    language("sr-Latn", "Srpski (latinica)", "Serbian (Latin)", Plural::Sr),
    language("su", "Basa Sunda", "Sundanese", Plural::A),
    language("sv", "Svenska", "Swedish", Plural::B),
    language("sw", "Kiswahili", "Swahili", Plural::B),
    language("ta", "தமிழ்", "Tamil", Plural::B),
    language("te", "తెలుగు", "Telugu", Plural::B),
    language("tg", "Тоҷикӣ", "Tajik", Plural::A),
    language("th", "ไทย", "Thai", Plural::A),
    language("tk", "Türkmençe", "Turkmen", Plural::B),
    language("tr", "Türkçe", "Turkish", Plural::B),
    language("tt", "Татарча", "Tatar", Plural::A),
    language("ug", "ئۇيغۇرچە", "Uyghur", Plural::B),
    language("uk", "Українська", "Ukrainian", Plural::Ru),
    language("ur", "اردو", "Urdu", Plural::B),
    language("uz", "Oʻzbekcha", "Uzbek", Plural::B),
    language("vi", "Tiếng Việt", "Vietnamese", Plural::A),
    language("xh", "isiXhosa", "Xhosa", Plural::B),
    language("yo", "Yorùbá", "Yoruba", Plural::A),
    language("zh-Hans", "简体中文", "Chinese (Simplified)", Plural::A),
    language("zh-Hant", "繁體中文", "Chinese (Traditional)", Plural::A),
    language("zu", "isiZulu", "Zulu", Plural::C),
];

/// The languages with a file in the folder `languages`
static TRANSLATED: &[&str] = include!(concat!(env!("OUT_DIR"), "/translated.rs"));

impl Language {
    pub fn is_translated(&self) -> bool {
        TRANSLATED.contains(&self.code)
    }

    /// This language, or a variant of it, if it is translated
    pub(crate) fn or_variant(&'static self) -> Option<&'static Language> {
        let base = |l: &Language| l.code.split('-').next();
        let variant = || ALL.iter().find(|l| l.is_translated() && base(l) == base(self));
        if self.is_translated() { Some(self) } else { variant() }
    }

    pub fn is_rtl(&self) -> bool {
        matches!(self.code, "ar" | "ckb" | "fa" | "he" | "ps" | "sd" | "ug" | "ur")
    }

    /// The language for a locale of the system, such as `de-AT`
    pub fn for_locale(locale: &str) -> Option<&'static Language> {
        let locale = locale.split(['.', '@']).next()?.replace('_', "-").to_ascii_lowercase();
        let mut parts = locale.split('-');
        let base = parts.next()?;
        let rest: Vec<&str> = parts.collect();
        let has = |part: &str| rest.contains(&part);
        let code = match base {
            "zh" if has("hant") || !has("hans") && (has("tw") || has("hk") || has("mo")) => "zh-hant",
            "zh" => "zh-hans",
            "pt" if rest.is_empty() || has("br") => "pt-br",
            "pt" => "pt-pt",
            "es" if rest.is_empty() || has("es") => "es",
            "es" => "es-419",
            "sr" | "sh" if has("latn") || base == "sh" => "sr-latn",
            "no" => "nb",
            "tl" => "fil",
            "iw" => "he",
            "in" => "id",
            "ku" if has("arab") || has("iq") => "ckb",
            "kmr" => "ku",
            _ => base,
        };
        ALL.iter().find(|l| l.code.eq_ignore_ascii_case(code))
    }
}
