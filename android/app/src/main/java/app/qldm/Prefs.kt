package app.qldm

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import org.json.JSONArray
import org.json.JSONObject

/** The preferences that belong to the app. Those of the downloads are in the settings of the queue. */
class Prefs(context: Context) {
    private val stored = context.getSharedPreferences("app", Context.MODE_PRIVATE)

    private var all by mutableStateOf(stored.all.toMap())

    private fun put(name: String, value: Any?) {
        stored.edit {
            when (value) {
                is Boolean -> putBoolean(name, value)
                is Int -> putInt(name, value)
                is String -> putString(name, value)
                else -> remove(name)
            }
        }
        all = stored.all.toMap()
    }

    /** Uses no mobile data and no other metered networks. */
    var onlyWifi: Boolean
        get() = all["only_wifi"] as? Boolean ?: false
        set(on) = put("only_wifi", on)

    var theme: Theme
        get() = Theme.entries.firstOrNull { it.name == all["theme"] } ?: Theme.System
        set(theme) = put("theme", theme.name)

    var accent: Accent
        get() = Accent.entries.firstOrNull { it.name == all["accent"] } ?: Accent.Orange
        set(accent) = put("accent", accent.name)

    var isGlass: Boolean
        get() = all["glass"] as? Boolean ?: true
        set(on) = put("glass", on)

    /** Of the glass, in percent */
    var transparency: Int
        get() = all["transparency"] as? Int ?: 50
        set(percent) = put("transparency", percent)

    /** Small rows, which show more downloads at once */
    var isCompact: Boolean
        get() = all["compact"] as? Boolean ?: false
        set(on) = put("compact", on)

    /** The quality that was used last for a video */
    var video: Rule
        get() {
            val (kind, height, ext) = ((all["video"] as? String) ?: "video 1080 mp4").split(' ', limit = 3)
            return Rule(kind == "audio", height.toLongOrNull(), ext)
        }
        set(rule) = put("video", "${if (rule.isSound) "audio" else "video"} ${rule.height} ${rule.ext}")

    /** The other devices that this app controls. Backups do not contain them, because their keys are secret. */
    var remotes: List<Remote>
        get() = Remote.read(all["remotes"] as? String ?: "[]")
        set(list) = put("remotes", JSONArray(list.map(Remote::saved)).toString())

    /** What a backup contains, in the format of the desktop version */
    fun saved(): JSONObject = json(
        "theme" to theme.name.lowercase(), "accent" to accent.name.lowercase(), "glass" to isGlass, "transparency" to transparency, "compact" to isCompact, "language" to language,
    )

    /** Takes the preferences of a backup, which may be that of a computer. */
    fun take(saved: JSONObject) {
        Theme.entries.find { it.name.lowercase() == saved.optString("theme") }?.let { theme = it }
        Accent.entries.find { it.name.lowercase() == saved.optString("accent") }?.let { accent = it }
        if (saved.has("glass")) isGlass = saved.optBoolean("glass", isGlass)
        if (saved.has("transparency")) transparency = saved.optInt("transparency", transparency).coerceIn(0, 100)
        if (saved.has("compact")) isCompact = saved.optBoolean("compact", isCompact)
    }

    /** The code of the language, or null for that of the system */
    var language: String?
        get() = all["language"] as? String
        set(code) = put("language", code)

    /** The system shows the question about notifications only twice. */
    var askedToNotify: Boolean
        get() = all["asked_to_notify"] as? Boolean ?: false
        set(asked) = put("asked_to_notify", asked)
}
