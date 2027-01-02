package app.qldm

import android.content.res.AssetManager
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale

/** A language of the interface. `form` returns the plural form of a number, as in crates/language/src/plural.rs. */
class Language(val code: String, val name: String, val form: (Long) -> Int) {
    val isFromRight get() = code == "ar" || code == "ur"
}

private val one = { n: Long -> if (n == 1L) 0 else 1 }
private val upToOne = { n: Long -> if (n <= 1) 0 else 1 }
private val single = { _: Long -> 0 }

private fun russian(n: Long) = when {
    n % 10 == 1L && n % 100 != 11L -> 0
    n % 10 in 2..4 && n % 100 !in 12..14 -> 1
    else -> 2
}

private fun arabic(n: Long) = when {
    n <= 2 -> n.toInt()
    n % 100 in 3..10 -> 3
    n % 100 in 11..99 -> 4
    else -> 5
}

/** The texts of the interface. The English text is the key, the translations are in the folder `languages`. */
object Words {
    val ALL = listOf(
        Language("ar", "العربية", ::arabic),
        Language("bn", "বাংলা", upToOne),
        Language("de", "Deutsch", one),
        Language("en", "English", one),
        Language("es", "Español", one),
        Language("es-419", "Español (Latinoamérica)", one),
        Language("fr", "Français", upToOne),
        Language("hi", "हिन्दी", upToOne),
        Language("ja", "日本語", single),
        Language("pt-BR", "Português (Brasil)", upToOne),
        Language("ru", "Русский", ::russian),
        Language("ur", "اردو", one),
        Language("zh-Hans", "简体中文", single),
        Language("zh-Hant", "繁體中文", single),
    )

    private class Loaded(val language: Language, val texts: JSONObject)

    private var loaded by mutableStateOf(Loaded(ALL.first { it.code == "en" }, JSONObject()))

    val language get() = loaded.language

    /** Chooses the language with this code, or that of the system. */
    fun choose(assets: AssetManager, code: String?) {
        val language = ALL.firstOrNull { it.code == code } ?: ofSystem()
        val texts = when (language.code) {
            "en" -> JSONObject()
            else -> JSONObject(assets.open("languages/${language.code}.json").bufferedReader().use { it.readText() })
        }
        loaded = Loaded(language, texts)
    }

    private fun ofSystem(): Language {
        val locale = Locale.getDefault()
        val code = when (locale.language) {
            "zh" -> if (locale.script == "Hant" || locale.country in setOf("TW", "HK", "MO")) "zh-Hant" else "zh-Hans"
            "pt" -> "pt-BR"
            "es" -> if (locale.country.isEmpty() || locale.country == "ES") "es" else "es-419"
            else -> locale.language
        }
        return ALL.firstOrNull { it.code == code } ?: ALL.first { it.code == "en" }
    }

    fun text(key: String): String = loaded.texts.opt(key) as? String ?: key

    fun text(n: Long, one: String, many: String): String {
        val forms = loaded.texts.opt(many) as? JSONArray ?: return if (n == 1L) one else many
        return forms.optString(loaded.language.form(n), many)
    }
}

private val HOLE = Regex("""\{(\w*)(?::[^}]*)?\}""")

/** Fills `{}` in their order, `{0}` by its position, and `{name}` with the pair of this name. */
private fun fill(text: String, values: Array<out Any>): String {
    if (values.isEmpty()) return text
    var position = 0
    val named = values.filterIsInstance<Pair<*, *>>().toMap()
    val plain = values.filter { it !is Pair<*, *> }
    return HOLE.replace(text) { hole ->
        val name = hole.groupValues[1]
        val value = when {
            name.isEmpty() -> plain.getOrNull(position++)
            name.all(Char::isDigit) -> plain.getOrNull(name.toInt())
            else -> named[name]
        }
        val shown = (value ?: hole.value).toString()
        // Names and numbers keep their direction inside a text from the right.
        if (Words.language.isFromRight) "\u2068$shown\u2069" else shown
    }
}

/** The text in the chosen language. `tools/languages.mjs` collects the calls. */
fun t(key: String, vararg values: Any): String = fill(Words.text(key).substringBefore('|'), values)

/** As [t], for texts with a number, which is `{n}` in the text */
fun n(number: Long, one: String, many: String, vararg values: Any): String =
    fill(Words.text(number, one, many), arrayOf("n" to number, *values))
