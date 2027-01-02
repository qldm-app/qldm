package app.qldm

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

/** Reads the feeds while the app is closed. The queue itself reads them only while the app runs. */
object Feeds {
    private const val JOB = 2

    fun automatic(settings: JSONObject) = settings.getJSONArray("feeds").objects().filter { it.getBoolean("automatic") }.map { it.getLong("id") }

    fun plan(app: App, settings: JSONObject) {
        val jobs = app.getSystemService(JobScheduler::class.java)
        if (automatic(settings).isEmpty()) return jobs.cancel(JOB)
        val network = if (app.prefs.onlyWifi) JobInfo.NETWORK_TYPE_UNMETERED else JobInfo.NETWORK_TYPE_ANY
        if (jobs.getPendingJob(JOB)?.networkType == network) return
        val job = JobInfo.Builder(JOB, ComponentName(app, FeedJob::class.java))
            .setRequiredNetworkType(network).setPersisted(true).setPeriodic(TimeUnit.MINUTES.toMillis(30))
        jobs.schedule(job.build())
    }
}

class FeedJob : JobService() {
    private var work: Job? = null

    override fun onStartJob(job: JobParameters): Boolean {
        val app = application as App
        work = app.scope.launch {
            try {
                app.started()
                for (id in Feeds.automatic(Core.get("settings"))) {
                    try {
                        Core.get("feed", json("id" to id, "again" to true))
                    } catch (_: Core.Problem) {
                        // The next one can be available.
                    }
                }
                // The list takes a moment to contain the new downloads.
                delay(3000)
                while (Keeper.active.isNotEmpty() && !Keeper.isOn) delay(2000)
            } catch (_: Core.Problem) {
                // The queue could not start.
            }
            jobFinished(job, false)
        }
        return true
    }

    override fun onStopJob(job: JobParameters): Boolean {
        work?.cancel()
        return false
    }
}

@Composable
fun FeedsScreen(app: App, options: Options, settings: JSONObject, below: PaddingValues, close: () -> Unit) {
    val all = settings.getJSONArray("feeds").objects()
    var edited by remember { mutableStateOf<JSONObject?>(null) }
    var opened by rememberSaveable { mutableStateOf<Long?>(null) }
    val next = (all.maxOfOrNull { it.getLong("id") } ?: 0) + 1
    fun save(feeds: List<JSONObject>) = options.change("feeds" to feeds)
    BackHandler(onBack = close)
    Screen(below, { BackBar(t("Feeds"), close) }) { space ->
        Column(Modifier.verticalScroll(rememberScrollState()).padding(space).padding(bottom = 24.dp)) {
            Gap()
            Group(null) {
                if (all.isEmpty()) Small(t("No feeds. Many podcasts, video channels and torrent sites offer one."), Modifier.padding(16.dp))
                for (feed in all) FeedRow(feed, { opened = feed.getLong("id") }) { edited = feed }
            }
            QuietButton(t("Add feed"), Modifier.padding(16.dp).fillMaxWidth()) {
                edited = json("id" to next, "name" to "", "url" to "", "automatic" to true, "words" to "", "dir" to null, "queue" to 0, "height" to null, "sound" to false)
            }
            Small(t("Downloads new items of RSS and Atom feeds. Feeds are updated every 30 minutes."), Modifier.padding(horizontal = 20.dp))
        }
    }
    all.find { it.getLong("id") == opened }?.let { ItemsSheet(app, it) { opened = null } }
    edited?.let { feed ->
        val id = feed.getLong("id")
        FeedDialog(feed, settings, { edited = null }, { save(all.filter { it.getLong("id") != id }) }.takeIf { id != next }) { new ->
            save(if (id == next) all + new else all.map { if (it.getLong("id") == id) new else it })
        }
    }
}

private fun nameOf(feed: JSONObject, contents: JSONObject?): String =
    shown(feed.getString("name").ifEmpty { contents?.optString("title").orEmpty() }.ifEmpty { hostOf(feed.getString("url")) })

private suspend fun read(feed: JSONObject, again: Boolean = false): JSONObject = try {
    Core.get("feed", json("id" to feed.getLong("id"), "again" to again))
} catch (e: Core.Problem) {
    json("title" to "", "items" to emptyList<Any>(), "read_at" to null, "error" to e.message)
}

@Composable
private fun FeedRow(feed: JSONObject, open: () -> Unit, edit: () -> Unit) {
    var contents by remember(feed.getString("url")) { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(feed.getString("url")) { contents = read(feed) }
    val words = feed.getString("words")
    val facts = list(
        contents?.let { n(it.getJSONArray("items").length().toLong(), "1 item", "{n} items") },
        contents?.number("read_at")?.let { t("updated {}", whenAt(it)) },
        if (!feed.getBoolean("automatic")) null else if (words.isEmpty()) t("automatic") else t("automatic: {}", shown(words)),
    )
    val error = contents?.text("error")
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            OpenRow(nameOf(feed, contents), null, facts, open)
            if (error != null) Small(t("Update failed: {e}.", "e" to shown(error)), Modifier.padding(horizontal = 16.dp).padding(bottom = 10.dp), LocalLook.current.bad)
        }
        IconButton(edit) { Glyph("edit", t("Edit")) }
    }
}

/** The items of a feed, which can be downloaded one by one */
@Composable
private fun ItemsSheet(app: App, feed: JSONObject, close: () -> Unit) {
    val look = LocalLook.current
    var contents by remember { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(feed) { contents = read(feed) }
    Sheet(close) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(nameOf(feed, contents), Modifier.weight(1f), fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
            IconButton({
                contents = null
                app.act { contents = read(feed, true) }
            }) { Glyph("again", t("Update")) }
        }
        val found = contents ?: return@Sheet Small(t("Reading page"))
        found.text("error")?.let { Small(t("Update failed: {e}.", "e" to shown(it)), color = look.bad) }
        val items = found.getJSONArray("items").objects()
        if (items.isEmpty()) Small(t("The feed is empty."))
        LazyColumn(Modifier.heightIn(max = 520.dp)) {
            items(items) { item ->
                Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(shown(item.getString("title").ifEmpty { nameIn(item.getString("url")) }), fontSize = 15.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
                        Small(list(item.number("at")?.let(::whenAt), item.number("size")?.let(::size), if (item.getBoolean("is_page")) t("Video") else null))
                    }
                    if (item.getBoolean("added")) {
                        IconButton({}, enabled = false) { Glyph("ok", t("Added to the downloads"), look.dim) }
                    } else {
                        IconButton({
                            app.act {
                                Core.tell("take_items", json("id" to feed.getLong("id"), "urls" to listOf(item.getString("url"))))
                                contents = read(feed)
                            }
                        }) { Glyph("download", t("Download")) }
                    }
                }
            }
        }
    }
}

@Composable
private fun FeedDialog(feed: JSONObject, settings: JSONObject, close: () -> Unit, remove: (() -> Unit)?, save: (JSONObject) -> Unit) {
    var url by remember { mutableStateOf(feed.getString("url")) }
    var name by remember { mutableStateOf(feed.getString("name")) }
    var words by remember { mutableStateOf(feed.getString("words")) }
    var new by remember { mutableStateOf(feed) }
    val isWeb = Regex("https?://[^\\s/]+\\S*", RegexOption.IGNORE_CASE).matches(url.trim())
    FormDialog(if (remove == null) t("Add feed") else t("Edit"), close, isWeb, remove, {
        save(new.with("url" to url.trim(), "name" to name.trim(), "words" to words.trim()))
    }) {
        Field(t("Address"), url, "https://example.org/feed.xml") { url = it }
        Field(t("Name"), name, t("Title of the feed")) { name = it }
        Check(t("Download new items automatically"), new.getBoolean("automatic")) { new = new.with("automatic" to it) }
        Small(t("Items that are already in the feed are not downloaded."))
        Field(t("Words in the title"), words, t("All items")) { words = it }
        Small(t("Only for automatic downloads. {minus} excludes items, {either} accepts either word.", "minus" to "-word", "either" to "one|two"))
        val folders = Places.all.map { it.folder } + settings.getJSONArray("categories").objects().map { it.getString("dir") }
        FolderLine(t("Folder"), new.text("dir"), t("Same as other downloads"), folders) { new = new.with("dir" to it) }
        val queues = queuesOf(settings).map { it.getLong("id") to nameOf(it) }
        if (queues.size > 1) MenuLine(t("Queue"), queues, new.getLong("queue"), "queue") { new = new.with("queue" to it) }
        val rules = rules().map { (rule, name) -> (rule.isSound to rule.height) to name }
        MenuLine(t("Quality of videos"), rules, new.getBoolean("sound") to new.number("height"), "film") { (isSound, height) -> new = new.with("sound" to isSound, "height" to height) }
    }
}
