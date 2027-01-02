package app.qldm

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableStateSetOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

/** Where the links of a selection come from */
sealed class Several {
    class Links(val urls: List<String>, val fields: (String) -> JSONObject) : Several()

    class Page(val url: String) : Several()

    class Archive(val item: Item) : Several()
}

private class Found(val url: String, val name: String, val about: String, val size: Long?, val isKnown: Boolean, val member: JSONObject? = null) {
    val kind = Kind.of(name)
    val isFile get() = kind != Kind.Other
}

private suspend fun find(app: App, from: Several): List<Found> {
    val items = app.items.value.orEmpty()
    val known = items.map { it.url }.toSet()
    val torrents = items.mapNotNull { it.torrent?.hash }.toSet()
    fun link(url: String, text: String): Found {
        val name = nameIn(url)
        val about = text.split(Regex("\\s+")).joinToString(" ").trim().takeIf { it.isNotEmpty() && it != name } ?: hostOf(url)
        return Found(url, name, about, null, url in known || isMagnet(url) && hashOf(url) in torrents)
    }
    return when (from) {
        is Several.Links -> from.urls.map { link(it, "") }
        is Several.Page -> Core.list("links", json("url" to from.url)).objects().map { link(it.getString("url"), it.getString("text")) }
        is Several.Archive -> Core.list("archive", json("id" to from.item.id)).objects().map {
            val path = it.getString("name")
            Found(from.item.url, path.substringAfterLast('/'), path.substringBeforeLast('/', ""), it.getLong("size"), false, it)
        }
    }
}

/** A selection of several links or files, which are added without a question for each */
@Composable
fun SeveralSheet(app: App, from: Several, close: () -> Unit) {
    val look = LocalLook.current
    val askToNotify = askToNotify(app)
    var all by remember(from) { mutableStateOf<List<Found>?>(null) }
    var problem by remember(from) { mutableStateOf<String?>(null) }
    var filter by remember(from) { mutableStateOf<String?>(null) }
    var words by remember(from) { mutableStateOf("") }
    var dir by remember(from) { mutableStateOf<String?>(null) }
    val chosen = remember(from) { mutableStateSetOf<Int>() }
    LaunchedEffect(from) {
        try {
            val found = find(app, from)
            if (from is Several.Page && found.any { it.isFile }) filter = FILES
            if (from is Several.Links) chosen += found.indices.filter { !found[it].isKnown }
            all = found
        } catch (e: Core.Problem) {
            problem = trouble(e.message)
        }
    }
    Sheet(close) {
        val title = when (from) {
            is Several.Links -> n(from.urls.size.toLong(), "1 link", "{n} links")
            is Several.Page -> t("Links on {}", hostOf(from.url))
            is Several.Archive -> t("Contents of the archive")
        }
        Text(title, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
        val found = all
        if (problem != null) return@Sheet Small(problem!!, color = look.bad)
        if (found == null) {
            Small(if (from is Several.Archive) t("Reading archive…") else t("Reading page"))
            return@Sheet LinearProgressIndicator(Modifier.fillMaxWidth().padding(vertical = 12.dp))
        }
        if (found.isEmpty()) return@Sheet Small(if (from is Several.Archive) t("No files found.") else t("No links found."))

        fun fits(one: Found, filter: String?) = filter == null || (if (filter == FILES) one.isFile else one.kind.name == filter)
        val parts = words.lowercase().split(' ').filter { it.isNotEmpty() }
        val shown = found.withIndex().filter { (_, one) -> fits(one, filter) && "${one.name} ${one.about} ${one.url}".lowercase().let { whole -> parts.all { it in whole } } }
        val filters = listOfNotNull(FILES.takeIf { from !is Several.Archive }) + Kind.entries.filter { it != Kind.Other }.map { it.name }
        Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), Arrangement.spacedBy(8.dp)) {
            for (one in listOf<String?>(null) + filters) {
                val count = found.count { fits(it, one) }
                if (count == 0 && one != filter) continue
                val name = when (one) {
                    null -> t("All")
                    FILES -> t("Files")
                    else -> nameOf(Kind.valueOf(one))
                }
                FilterChip(filter == one, { filter = one }, { Text("$name  $count") }, shape = look.capsule(8))
            }
        }
        if (found.size > 8) Field(t("Filter by name"), words) { words = it }
        val isAll = shown.isNotEmpty() && shown.all { it.index in chosen }
        Check(t("Select all"), isAll, isStrong = true) { on -> shown.forEach { if (on) chosen += it.index else chosen -= it.index } }
        HorizontalDivider(color = look.line)
        LazyColumn(Modifier.heightIn(max = 300.dp)) {
            itemsIndexed(shown, { _, one -> one.index }) { _, (index, one) ->
                val about = list(if (one.isKnown) t("Already in the list") else one.about, one.size?.let(::size))
                Check(shown(one.name), index in chosen, more = shown(about)) { on -> if (on) chosen += index else chosen -= index }
            }
        }
        HorizontalDivider(color = look.line)
        FolderLine(t("Save to"), dir, t("Same as other downloads"), Places.all.map { it.folder }) { dir = it }
        fun start(isPaused: Boolean) {
            val wanted = chosen.sorted().map { found[it] }
            app.act { addAll(from, wanted, dir, isPaused) }
            askToNotify()
            close()
        }
        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), Arrangement.spacedBy(10.dp)) {
            QuietButton(t("Download later"), Modifier.weight(1f).fillMaxHeight(), chosen.isNotEmpty()) { start(true) }
            MainButton(n(chosen.size.toLong(), "Download 1 file", "Download {n} files"), Modifier.weight(1f).fillMaxHeight(), chosen.isNotEmpty()) { start(false) }
        }
    }
}

/** The filter for everything except web pages */
private const val FILES = "files"

private suspend fun addAll(from: Several, wanted: List<Found>, dir: String?, isPaused: Boolean) {
    var problem: Core.Problem? = null
    wanted.forEachIndexed { index, one ->
        val own = arrayOf("dir" to dir, "paused" to isPaused)
        val new = when (from) {
            is Several.Links -> from.fields(one.url).with("ask" to false, *own)
            is Several.Page -> json("url" to one.url, "referer" to from.url, *own)
            is Several.Archive -> {
                // Several files of an archive get a folder with its name.
                val folder = json("url" to one.url, "title" to from.item.name.substringBeforeLast('.'), "number" to index + 1, "count" to wanted.size, "folder" to true)
                json("url" to one.url, "like" to from.item.id, "video" to json("title" to one.name, "member" to one.member), "list" to folder.takeIf { wanted.size > 1 }, *own)
            }
        }
        try {
            Core.tell("add", new)
        } catch (e: Core.Problem) {
            problem = e
        }
    }
    problem?.let { throw it }
}

private val PART = Regex("""\[(\d{1,9})-(\d{1,9})]|\[([a-z])-([a-z])]|\[([A-Z])-([A-Z])]""")

/** The links that a pattern such as `https://example.org/photo[001-120].jpg` stands for. Null if it is none. */
fun numbered(link: String): List<String>? {
    val part = PART.find(link) ?: return null
    val (from, to) = part.groupValues.drop(1).filter { it.isNotEmpty() }
    val values = if (from[0].isDigit()) {
        if (to.toInt() < from.toInt() || to.toInt() - from.toInt() >= MOST) return null
        (from.toInt()..to.toInt()).map { if (from[0] == '0') it.toString().padStart(from.length, '0') else it.toString() }
    } else {
        (from[0]..to[0]).map { it.toString() }
    }
    val all = values.flatMap { value ->
        val rest = link.substring(part.range.last + 1)
        (numbered(rest) ?: listOf(rest)).map { link.substring(0, part.range.first) + value + it }
    }
    return all.takeIf { it.size in 1..MOST }
}

private const val MOST = 5000
