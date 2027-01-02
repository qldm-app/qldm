package app.qldm

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import org.json.JSONArray
import org.json.JSONObject

/** The settings of the queue, which are changed by single fields */
class Options(private val app: App) {
    var all by mutableStateOf<JSONObject?>(null)
        private set

    suspend fun read() {
        take(Core.get("settings"))
    }

    fun change(vararg fields: Pair<String, Any?>) = app.act { take(Core.get("change_settings", json(*fields))) }

    private fun take(settings: JSONObject) {
        all = settings
        Plan.take(app, settings)
        Feeds.plan(app, settings)
    }
}

@Composable
fun options(app: App): Options {
    val options = remember { Options(app) }
    LaunchedEffect(Unit) { app.act { options.read() } }
    return options
}

private const val MAIN = 0L

/** The queues with the main queue first */
fun queuesOf(settings: JSONObject): List<JSONObject> {
    val own = settings.getJSONArray("queues").objects()
    val main = own.find { it.getLong("id") == MAIN } ?: json("id" to MAIN, "name" to "", "max_active" to 0, "stopped" to false)
    return listOf(main) + own.filter { it.getLong("id") != MAIN }
}

fun nameOf(queue: JSONObject): String = if (queue.getLong("id") == MAIN) t("Main queue") else queue.getString("name")

@Composable
fun QueuesScreen(app: App, all: List<Item>, below: PaddingValues) {
    val options = options(app)
    var isScheduling by rememberSaveable { mutableStateOf(false) }
    var hasFeeds by rememberSaveable { mutableStateOf(false) }
    val settings = options.all
    if (isScheduling && settings != null) ScheduleScreen(options, settings, below) { isScheduling = false }
    else if (hasFeeds && settings != null) FeedsScreen(app, options, settings, below) { hasFeeds = false }
    else Screen(below, { TitleBar(t("Queues")) }) { space -> if (settings != null) Queues(options, settings, all, space, { isScheduling = true }) { hasFeeds = true } }
}

@Composable
private fun Queues(options: Options, settings: JSONObject, all: List<Item>, space: PaddingValues, schedule: () -> Unit, feeds: () -> Unit) {
    val queues = queuesOf(settings)
    val rules = settings.getJSONArray("schedule").objects()
    var isAdding by remember { mutableStateOf(false) }

    fun save(queues: List<JSONObject>) = options.change("queues" to JSONArray(queues))
    fun change(id: Long, name: String, value: Any) =
        save(queues.map { if (it.getLong("id") == id) JSONObject(it.toString()).put(name, value) else it })

    Column(Modifier.verticalScroll(rememberScrollState()).padding(space).padding(top = 12.dp, bottom = 24.dp)) {
        for (queue in queues) {
            val id = queue.getLong("id")
            val inside = all.filter { it.queue == id && !it.asks && it.state != State.Done }
            QueueCard(queue, inside, rules.any { it.getBoolean("on") && it.getJSONObject("does").optLong("run", -1) == id }, { name, value -> change(id, name, value) }) { save(queues.filter { it !== queue }) }
        }
        Group(null) {
            OpenRow(t("Schedule"), if (rules.isEmpty()) null else rules.size.toString(), t("Rules for the times of the week."), schedule)
            val count = settings.getJSONArray("feeds").length()
            OpenRow(t("Feeds"), if (count == 0) null else count.toString(), t("Downloads new items of RSS and Atom feeds. Feeds are updated every 30 minutes."), feeds)
        }
        QuietButton(t("New queue"), Modifier.padding(16.dp).fillMaxWidth()) { isAdding = true }
        Small(t("Downloads wait in a queue until it is their turn."), Modifier.padding(horizontal = 20.dp))
    }
    if (isAdding) {
        NameDialog(t("New queue"), t("Name of the queue"), "", { isAdding = false }) { name ->
            val id = queues.maxOf { it.getLong("id") } + 1
            save(queues + json("id" to id, "name" to name, "max_active" to 0, "stopped" to false))
        }
    }
}

@Composable
private fun QueueCard(queue: JSONObject, inside: List<Item>, isTimed: Boolean, change: (String, Any) -> Unit, remove: () -> Unit) {
    var isRenaming by remember { mutableStateOf(false) }
    val isMain = queue.getLong("id") == MAIN
    val name = nameOf(queue)
    val running = inside.count { it.state == State.Running }.toLong()
    val isOn = !queue.getBoolean("stopped")
    val count = when {
        inside.isEmpty() -> t("No downloads")
        else -> n(inside.size.toLong(), "1 download, {running} active", "{n} downloads, {running} active", "running" to running)
    }
    Group(null) {
        SwitchRow(name, list(if (!isOn) t("Stopped") else if (isTimed) t("Runs at the scheduled times") else null, count), isOn) { change("stopped", !it) }
        val numbers = listOf(0L to t("No limit")) + listOf(1L, 2, 3, 4, 5, 8, 10).map { it to it.toString() }
        ChoiceRow(t("Active at the same time"), null, numbers, queue.getLong("max_active")) { change("max_active", it) }
        if (!isMain) {
            OpenRow(t("Rename queue"), null) { isRenaming = true }
            OpenRow(t("Remove queue"), null, open = remove)
        }
    }
    Spacer(Modifier.height(14.dp))
    if (isRenaming) NameDialog(t("Rename queue"), t("Name of the queue"), name, { isRenaming = false }) { change("name", it) }
}
