package app.qldm

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableStateSetOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.abs
import org.json.JSONObject

/** A quality of a video, or only its sound */
class Choice(val json: JSONObject) {
    val isSound = json.getString("kind") == "audio"
    val height = json.number("height")
    val ext: String = json.getString("ext")
    val codec: String = json.getString("codec")
    val isMore = json.getBoolean("more")

    val name: String
        get() {
            val fps = json.number("fps")?.takeIf { it > 30 } ?: ""
            val quality = if (isSound) t("Audio only") else height?.let { "${it}p$fps${if (json.getBoolean("hdr")) " HDR" else ""}" } ?: t("Video")
            val kind = ext.uppercase()
            val format = when {
                codec == "H.264" && ext == "mp4" -> null
                codec.isEmpty() || codec == kind || codec == "Opus" -> null
                else -> codec
            }
            val bytes = json.number("bytes")?.let { if (json.getBoolean("about")) t("about {}", size(it)) else size(it) }
            return list(quality, kind, format, bytes)
        }

    fun wish(title: String) = json("kind" to json.get("kind"), "title" to title, "height" to height, "ext" to ext, "formats" to json.get("formats"))

    /** How far this is from the quality that was chosen last */
    fun distance(last: Rule) = (if (isSound == last.isSound) 0 else 1_000_000) + abs((height ?: 0) - (last.height ?: 0)).toInt() * 10 +
        (if (codec == "H.264" || isSound) 0 else 1) + if (ext == last.ext) 0 else 2
}

/** A quality for videos that were not opened yet */
data class Rule(val isSound: Boolean, val height: Long?, val ext: String) {
    fun wish() = json("kind" to if (isSound) "audio" else "video", "height" to height, "ext" to ext)
}

fun rules() = listOf(Rule(false, null, "") to t("Best quality")) +
    listOf(2160L, 1440, 1080, 720, 480, 360).map { Rule(false, it, "mp4") to t("{h}p or lower", "h" to it) } + (Rule(true, null, "m4a") to t("Audio only, M4A"))

/** Languages for the subtitles of a list, which are unknown until each video is opened */
private val SUBTITLES = listOf(
    "en" to "English", "ar" to "العربية", "bn" to "বাংলা", "zh" to "中文", "nl" to "Nederlands", "fr" to "Français", "de" to "Deutsch", "hi" to "हिन्दी",
    "id" to "Bahasa Indonesia", "it" to "Italiano", "ja" to "日本語", "ko" to "한국어", "fa" to "فارسی", "pl" to "Polski", "pt" to "Português",
    "ru" to "Русский", "es" to "Español", "tr" to "Türkçe", "ur" to "اردو", "vi" to "Tiếng Việt",
)

/** Titles that are requested at once, and in total */
private const val AT_ONCE = 10
private const val MOST_TITLES = 300

private val TIME = Regex("""(?:(\d+):)?(?:(\d+):)?(\d+(?:\.\d+)?)""")

/** Seconds from a time such as 1:20 */
private fun secondsOf(time: String): Double? = time.trim().takeIf(TIME::matches)?.split(':')?.fold(0.0) { all, part -> all * 60 + part.toDouble() }

/** Times such as 1:02:03 */
private fun clock(seconds: Double): String {
    val all = seconds.toLong()
    val rest = "%02d".format(java.util.Locale.ROOT, all % 60)
    return if (all >= 3600) "${all / 3600}:${"%02d".format(java.util.Locale.ROOT, all / 60 % 60)}:$rest" else "${all / 60}:$rest"
}

/** Whether the page shows one video of a list */
private fun isInList(url: String): Boolean {
    val host = hostOf(url)
    return listOf("youtube.com", "youtu.be").any { host == it || host.endsWith(".$it") } && Regex("[?&]list=").containsMatchIn(url) && "/playlist" !in url
}

/** The videos of a web page */
@Composable
fun VideoSheet(app: App, url: String, close: () -> Unit) {
    var isList by rememberSaveable(url) { mutableStateOf(false) }
    var attempt by remember { mutableStateOf(0) }
    var found by remember { mutableStateOf<JSONObject?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    val settings = options(app).all
    LaunchedEffect(url, isList, attempt) {
        found = null
        problem = null
        try {
            val answer = Core.get("look_up", json("url" to url, "list" to isList))
            if (answer.getJSONArray("entries").length() + answer.getJSONArray("choices").length() == 0) problem = t("No video found on this page.") else found = answer
        } catch (e: Core.Problem) {
            problem = trouble(e.message)
        }
    }
    Sheet(close) {
        val video = found
        when {
            problem != null -> {
                Heading(t("No video found"), hostOf(url))
                Text(problem!!)
                Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), Arrangement.spacedBy(10.dp)) {
                    QuietButton(t("Download as a file"), Modifier.weight(1f).fillMaxHeight()) {
                        add(app, url)
                        close()
                    }
                    MainButton(t("Retry"), Modifier.weight(1f).fillMaxHeight()) { attempt++ }
                }
            }
            video == null || settings == null -> {
                Heading(t("Searching for videos…"), hostOf(url))
                LinearProgressIndicator(Modifier.fillMaxWidth().padding(vertical = 12.dp))
            }
            video.getJSONArray("entries").length() > 0 -> ListFields(app, url, video, settings, close)
            else -> VideoFields(app, url, video, settings, { isList = true }, close)
        }
    }
}

@Composable
fun Heading(title: String, about: String) {
    Column {
        Text(title, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, maxLines = 3, overflow = TextOverflow.Ellipsis)
        Small(about)
    }
}

/** The folder for videos first, then the others */
private fun foldersFor(settings: JSONObject): List<String> {
    val categories = settings.getJSONArray("categories").objects()
    val videos = categories.find { one -> one.getJSONArray("extensions").let { all -> (0 until all.length()).any { all.getString(it).removePrefix(".").equals("mp4", true) } } }
    return (listOfNotNull(videos?.getString("dir")) + Places.all.map { it.folder } + categories.map { it.getString("dir") }).distinct()
}

@Composable
private fun Buttons(label: String, canStart: Boolean, start: (isPaused: Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), Arrangement.spacedBy(10.dp)) {
        QuietButton(t("Download later"), Modifier.weight(1f).fillMaxHeight(), canStart) { start(true) }
        MainButton(label, Modifier.weight(1f).fillMaxHeight(), canStart) { start(false) }
    }
}

/** What to download of a single video */
@Composable
private fun ColumnScope.VideoFields(app: App, url: String, video: JSONObject, settings: JSONObject, showList: () -> Unit, close: () -> Unit) {
    val choices = remember(video) { video.getJSONArray("choices").objects().map(::Choice) }
    val folders = remember { foldersFor(settings) }
    val askToNotify = askToNotify(app)
    val title = video.getString("title")
    val seconds = if (video.isNull("seconds")) null else video.getDouble("seconds")
    var quality by remember(video) { mutableStateOf(choices.minBy { it.distance(app.prefs.video) }) }
    var hasAll by remember(video) { mutableStateOf(quality.isMore) }
    var language by remember(video) { mutableStateOf<String?>(null) }
    var subtitles by remember(video) { mutableStateOf(emptyList<String>()) }
    var part by remember(video) { mutableStateOf(WHOLE) }
    var from by remember { mutableStateOf("") }
    var to by remember { mutableStateOf("") }
    var name by remember(video) { mutableStateOf(title) }
    var dir by remember { mutableStateOf<String?>(folders[0]) }

    Heading(shown(title), list(hostOf(url), seconds?.let(::clock)))
    val isHiding = !hasAll && choices.any { it.isMore }
    val qualities = choices.filter { hasAll || !it.isMore }.map { it to it.name } + if (isHiding) listOf(null to t("All formats…")) else emptyList()
    MenuLine(t("Quality"), qualities, quality, "film") { if (it == null) hasAll = true else quality = it }
    val languages = video.getJSONArray("audio").objects()
    if (languages.size > 1) {
        val names = languages.map { one ->
            val spoken = shown(one.getString("name").ifEmpty { one.getString("language") })
            val isMain = one.getBoolean("main")
            one.getString("language").takeIf { !isMain } to if (isMain) "$spoken (${t("original")})" else spoken
        }
        MenuLine(t("Language"), names.sortedBy { it.first != null }, language, "note") { language = it }
    }
    val chapters = video.optJSONArray("chapters")?.objects().orEmpty()
    fun titleOf(index: Int) = chapters[index].getString("title").ifEmpty { t("Chapter {}", index + 1) }
    val parts = listOf(WHOLE to t("Whole video"), TIME_ONLY to t("Selected time")) + (if (chapters.size > 1) listOf(EACH to t("Each chapter as a file")) else emptyList()) +
        chapters.indices.map { it to "${clock(chapters[it].getDouble("start"))}  ${shown(titleOf(it))}" }
    MenuLine(t("Part"), parts, part, "clock") { part = it }
    val start = secondsOf(from.ifBlank { "0" })
    val end = if (to.isBlank()) END else secondsOf(to)
    val isTime = start != null && end != null && end > start && (from.isNotBlank() || to.isNotBlank())
    if (part == TIME_ONLY) {
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp)) {
            Column(Modifier.weight(1f)) { Field(t("From"), from, "0:00") { from = it } }
            Column(Modifier.weight(1f)) { Field(t("To"), to, seconds?.let(::clock) ?: t("End")) { to = it } }
        }
        if (!isTime) Small(t("Enter times such as 1:20 and 3:45"))
    }
    val written = video.getJSONArray("subtitles").objects().map { one ->
        val spoken = shown(one.getString("name").ifEmpty { one.getString("language") })
        one.getString("language") to if (one.getBoolean("automatic")) "$spoken (${t("auto-generated")})" else spoken
    }
    if (!quality.isSound && written.isNotEmpty()) SubtitleLine(written, subtitles) { subtitles = it }
    Field(t("Name"), name) { name = it }
    FolderLine(t("Save to"), dir, null, folders) { dir = it }
    Buttons(if (part == EACH) n(chapters.size.toLong(), "Download 1 file", "Download {n} files") else t("Download"), part != TIME_ONLY || isTime) { isPaused ->
        app.prefs.video = Rule(quality.isSound, quality.height, quality.ext)
        val wish = quality.wish(title)
            .with("subtitles" to if (quality.isSound) emptyList() else subtitles, "audio" to language)
        fun of(one: JSONObject) = listOf(one.getDouble("start"), one.getDouble("end"))
        val address = video.getString("url")
        val new = when (part) {
            WHOLE -> listOf(wish to null)
            TIME_ONLY -> listOf(wish.with("part" to listOf(start, end)) to null)
            EACH -> chapters.mapIndexed { index, chapter ->
                wish.with("title" to titleOf(index), "part" to of(chapter)) to
                    json("url" to address, "title" to name.trim().ifEmpty { title }, "number" to index + 1, "count" to chapters.size, "folder" to true, "numbered" to true)
            }
            else -> listOf(wish.with("title" to titleOf(part), "part" to of(chapters[part])) to null)
        }
        app.act {
            for ((what, list) in new) {
                val own = name.trim().takeIf { list == null && it.isNotEmpty() && (it != title || part >= 0) }
                Core.tell("add", json("url" to address, "name" to own, "dir" to dir, "paused" to isPaused, "video" to what, "list" to list))
            }
        }
        askToNotify()
        close()
    }
    Row(Modifier.align(Alignment.CenterHorizontally).horizontalScroll(rememberScrollState())) {
        if (isInList(url)) TextButton(showList) { Text(t("Entire playlist…"), color = LocalLook.current.key) }
        TextButton({
            add(app, url)
            close()
        }) { Text(t("Download as a file"), color = LocalLook.current.key) }
    }
}

// Parts of a video other than its chapters, which have the numbers from 0
private const val WHOLE = -1
private const val TIME_ONLY = -2
private const val EACH = -3

/** The end of a part that goes on until the end of the video */
private const val END = 1e6

@Composable
private fun SubtitleLine(all: List<Pair<String, String>>, chosen: List<String>, change: (List<String>) -> Unit) {
    var isOpen by remember { mutableStateOf(false) }
    val names = all.filter { it.first in chosen }.map { it.second }
    OpenLine(t("Subtitles"), if (names.isEmpty()) t("None") else list(*names.toTypedArray()), "doc") { isOpen = true }
    if (!isOpen) return
    var new by remember { mutableStateOf(chosen) }
    FormDialog(t("Subtitles"), { isOpen = false }, true, save = { change(new) }, label = t("Set")) {
        for ((code, name) in all) Check(name, code in new) { on -> new = if (on) new + code else new - code }
    }
}

/** A video of a playlist or series */
private class Entry(val json: JSONObject) {
    val url: String = json.getString("url")
    val number = json.getLong("number")
    val season = json.number("season")
    val episode = json.number("episode")
    val isUntitled = json.optBoolean("untitled")
    val title: String = json.getString("title")
    val seconds = if (json.isNull("seconds")) null else json.getDouble("seconds")
    val part: String get() = season?.let { t("Season {season}", "season" to it) } ?: json.optString("part").ifEmpty { t("Other videos") }
}

/** The videos of a playlist or series */
@Composable
private fun ColumnScope.ListFields(app: App, url: String, video: JSONObject, settings: JSONObject, close: () -> Unit) {
    val folders = remember { foldersFor(settings) }
    val askToNotify = askToNotify(app)
    val title = video.getString("title")
    var entries by remember(video) { mutableStateOf(video.getJSONArray("entries").objects().map(::Entry)) }
    val known = remember(video) { app.items.value.orEmpty().filter { !it.isPlain }.associateBy { it.url } }
    val chosen = remember(video) { mutableStateSetOf<String>().apply { addAll(entries.map { it.url }.filter { it !in known }) } }
    var rule by remember { mutableStateOf(rules().map { it.first }.find { it == app.prefs.video } ?: Rule(false, 1080, "mp4")) }
    var subtitles by remember { mutableStateOf<String?>(null) }
    var hasFolder by remember { mutableStateOf(true) }
    var isNumbered by remember { mutableStateOf(true) }
    var dir by remember { mutableStateOf<String?>(folders[0]) }

    // The site does not always state the titles in its list.
    LaunchedEffect(video) {
        for (some in entries.filter { it.isUntitled }.take(MOST_TITLES).map { it.url }.chunked(AT_ONCE)) {
            val named = try {
                Core.get("look_up", json("url" to url, "list" to true, "entries" to some)).getJSONArray("entries").objects().associateBy { it.getString("url") }
            } catch (_: Core.Problem) {
                break
            }
            entries = entries.map { old ->
                val new = named[old.url] ?: return@map old
                val fields = listOf("seconds", "season", "episode").filter { old.json.isNull(it) }.map { it to new.opt(it) }
                Entry(old.json.with("title" to new.getString("title"), "untitled" to false, *fields.toTypedArray()))
            }
        }
    }
    val isSeries = entries.any { it.season != null }
    Heading(shown(title), list(hostOf(url), n(entries.size.toLong(), "1 video", "{n} videos")))
    MenuLine(t("Quality"), rules(), rule, "film") { rule = it }
    if (!rule.isSound) MenuLine(t("Subtitles"), listOf(null to t("None")) + SUBTITLES, subtitles, "doc") { subtitles = it }
    FolderLine(t("Save to"), dir, null, folders) { dir = it }
    Check(if (isSeries) t("Folder for the series and each season") else t("Folder for the playlist"), hasFolder) { hasFolder = it }
    Check(t("Number the files"), isNumbered) { isNumbered = it }
    HorizontalDivider(color = LocalLook.current.line)
    fun set(some: List<Entry>, on: Boolean) = some.map { it.url }.let { if (on) chosen.addAll(it) else chosen.removeAll(it.toSet()) }
    Check(t("Select all"), chosen.size == entries.size, n(chosen.size.toLong(), "1 video", "{n} videos"), true) { set(entries, it) }
    val isParted = isSeries || entries.any { it.json.optString("part").isNotEmpty() }
    val sorted = entries.sortedWith(compareBy({ it.season ?: Long.MAX_VALUE }, { if (it.season == null) 0 else it.episode ?: Long.MAX_VALUE }))
    val rows: List<Pair<String?, List<Entry>>> = if (isParted) sorted.groupBy { it.part }.flatMap { (part, some) -> listOf(part to some) + some.map { null to listOf(it) } } else entries.map { null to listOf(it) }
    LazyColumn(Modifier.fillMaxWidth().heightIn(max = 280.dp)) {
        items(rows) { (part, some) ->
            val one = some[0]
            when {
                part != null -> Check(shown(part), some.all { it.url in chosen }, n(some.size.toLong(), "1 video", "{n} videos"), true) { set(some, it) }
                else -> {
                    val about = known[one.url]?.let { if (it.state == State.Done) t("Downloaded") else t("In the list") } ?: one.seconds?.let(::clock)
                    Check("${one.episode?.takeIf { one.season != null } ?: one.number}. ${shown(one.title)}", one.url in chosen, about) { set(some, it) }
                }
            }
        }
    }
    Buttons(n(chosen.size.toLong(), "Download 1 video", "Download {n} videos"), chosen.isNotEmpty()) { isPaused ->
        val new = sorted.filter { it.url in chosen }.map { one ->
            val name = one.title.takeIf { !one.isUntitled }
            val wish = rule.wish().with("title" to name, "subtitles" to listOfNotNull(subtitles.takeIf { !rule.isSound }))
            val list = json(
                "url" to url, "title" to title, "number" to one.number, "count" to entries.size, "season" to one.season, "episode" to one.episode,
                "folder" to hasFolder, "numbered" to isNumbered,
            )
            json("url" to one.url, "dir" to dir, "paused" to isPaused, "video" to wish, "list" to list)
        }
        app.prefs.video = rule
        app.act { new.forEach { Core.tell("add", it) } }
        askToNotify()
        close()
    }
}
