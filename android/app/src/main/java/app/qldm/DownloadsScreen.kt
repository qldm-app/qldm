package app.qldm

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.FloatingActionButtonDefaults
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle

private val filters = listOf<(Item) -> Boolean>(
    { true },
    { it.state != State.Done && it.state != State.Failed },
    { it.state == State.Done },
    { it.state == State.Failed },
)

@Composable
fun DownloadsScreen(app: App, all: List<Item>, below: PaddingValues) {
    var filter by rememberSaveable { mutableIntStateOf(0) }
    var search by rememberSaveable { mutableStateOf<String?>(null) }
    var opened by rememberSaveable { mutableLongStateOf(0) }
    var isAdding by rememberSaveable { mutableStateOf(false) }
    var selected by rememberSaveable { mutableStateOf(emptyList<Long>()) }
    // A search opens the playlists with matches, and other playlists are closed at first.
    val wanted = search.orEmpty().trim()
    var open by rememberSaveable { mutableStateOf(emptyList<String>()) }
    var closed by rememberSaveable(wanted) { mutableStateOf(emptyList<String>()) }
    fun isOpen(url: String) = if (wanted.isEmpty()) url in open else url !in closed
    fun fits(item: Item) = filters[filter](item) && (wanted.isEmpty() || item.name.contains(wanted, true) || item.list?.title.orEmpty().contains(wanted, true))
    val shown = lines(all.filter { !it.asks }, ::fits, ::isOpen)
    val chosen = all.filter { it.id in selected }
    val acts = Acts(true, { what, ids -> app.act { Core.tell(what, json("ids" to ids)) } }) { Files.open(app, it) }
    val list = rememberLazyListState()
    val known = remember { mutableSetOf<Long>() }
    val ids = all.filter { !it.asks }.map { it.id }

    // The list keeps its place when something is added above it, which would hide new downloads.
    LaunchedEffect(ids) {
        val isNew = known.isNotEmpty() && ids.any { it !in known }
        known += ids
        if (isNew) list.animateScrollToItem(0)
    }
    // The downloads of other devices are at the top.
    LaunchedEffect(app.helps.map { it.id }) { if (app.helps.any { it.isActive }) list.animateScrollToItem(0) }
    BackHandler(selected.isNotEmpty() || search != null) { if (selected.isNotEmpty()) selected = emptyList() else search = null }
    Screen(
        below,
        header = {
            if (chosen.isEmpty()) Top(app, all, search) { search = it } else Selection(app, chosen) { selected = emptyList() }
            Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp), Arrangement.spacedBy(8.dp)) {
                listOf(t("All"), t("Downloading"), t("Completed"), t("Failed")).forEachIndexed { index, name ->
                    val count = all.count { !it.asks && filters[index](it) }
                    FilterChip(filter == index, { filter = index }, { Text(if (index == 0 || count == 0) name else "$name  $count") }, shape = LocalLook.current.capsule(8))
                }
            }
        },
        button = { if (chosen.isEmpty()) AddButton { isAdding = true } },
    ) { space ->
        if (shown.isEmpty()) {
            Center(if (all.any { !it.asks }) t("No downloads match the filter.") else t("Downloads appear here. Tap + to paste a link, or share a link from your browser with QLDM."))
        }
        LazyColumn(Modifier.fillMaxSize(), list, contentPadding = PaddingValues(top = space.calculateTopPadding() + 6.dp, bottom = space.calculateBottomPadding() + 96.dp)) {
            if (app.helps.isNotEmpty()) item("helps") { HelpRows(app) }
            items(shown, { it.key }) { line ->
                when (line) {
                    is Line.One -> {
                        val item = line.item
                        val isSelected = item.id in selected
                        fun select() {
                            selected = if (isSelected) selected - item.id else selected + item.id
                        }
                        DownloadRow(app, item, isSelected, line.isInside, { if (selected.isEmpty()) opened = item.id else select() }, ::select, acts)
                    }
                    is Line.Season -> SeasonRow(line)
                    is Line.Head -> {
                        val ids = line.group.shown.map { it.id }
                        val isSelected = selected.containsAll(ids)
                        fun select() {
                            selected = if (isSelected) selected - ids.toSet() else (selected + ids).distinct()
                        }
                        fun toggle() {
                            val url = line.group.url
                            if (wanted.isNotEmpty()) closed = if (line.isOpen) closed + url else closed - url
                            else open = if (line.isOpen) open - url else open + url
                        }
                        GroupRow(app, line.group, line.isOpen, isSelected, { if (selected.isEmpty()) toggle() else select() }, ::select, acts)
                    }
                }
            }
        }
    }
    if (isAdding) AddSheet(app) { isAdding = false }
    all.find { it.id == opened }?.let { DetailsSheet(app, it) { opened = 0 } }
}

/** What the buttons in the rows do, for this device or another one */
class Acts(val isHere: Boolean, val tell: (what: String, ids: List<Long>) -> Unit, val open: (Item) -> Unit)

@Composable
fun SeasonRow(line: Line.Season) = Small(t("Season {season}", "season" to line.number), Modifier.padding(start = 46.dp, top = 8.dp, bottom = 2.dp))

/** The button for the menu with the other devices that this app controls */
@Composable
private fun DevicesButton(app: App) {
    val all = app.prefs.remotes
    if (all.isEmpty()) return
    var isOpen by remember { mutableStateOf(false) }
    Box {
        IconButton({ isOpen = true }) { Glyph("server", t("Other devices")) }
        Menu(isOpen, { isOpen = false }) {
            for (device in all) {
                DropdownMenuItem({ Text(shown(device.title)) }, {
                    isOpen = false
                    app.remote = device
                })
            }
        }
    }
}

@Composable
fun AddButton(act: () -> Unit) {
    val look = LocalLook.current
    val key = MaterialTheme.colorScheme.primary
    val shape = look.capsule(18)
    FloatingActionButton(
        act, Modifier.glass(shape, 28.dp, key.copy(alpha = 0.82f)), shape,
        containerColor = if (look.isGlass) Color.Transparent else key, contentColor = MaterialTheme.colorScheme.onPrimary,
        elevation = if (look.isGlass) FloatingActionButtonDefaults.elevation(0.dp, 0.dp, 0.dp, 0.dp) else FloatingActionButtonDefaults.elevation(),
    ) { Glyph("add", t("Add download"), LocalContentColor.current) }
}

@Composable
private fun Top(app: App, all: List<Item>, search: String?, change: (String?) -> Unit) {
    val look = LocalLook.current
    val waits by app.network.waitsFor.collectAsStateWithLifecycle()
    Row(Modifier.fillMaxWidth().heightIn(min = 76.dp).padding(start = 20.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        if (search != null) {
            OutlinedTextField(search, change, Modifier.weight(1f), singleLine = true, placeholder = { Text(t("Search the downloads")) })
            IconButton({ change(null) }) { Glyph("close", t("Close")) }
            return
        }
        val active = all.filter { it.isActive && !it.asks }
        val seeding = all.filter { it.isSeeding }
        Column(Modifier.weight(1f)) {
            Title(t("Downloads"))
            val running = active.filter { it.state == State.Running }
            val text = when {
                (active.isNotEmpty() || seeding.isNotEmpty()) && waits != WaitsFor.Nothing -> waiting(waits)
                running.isNotEmpty() -> list(n(running.size.toLong(), "1 active", "{n} active"), speed(running.sumOf { it.speed }))
                seeding.isNotEmpty() -> list(t("Seeding"), speed(seeding.sumOf { it.torrent?.uploadSpeed ?: 0 }))
                else -> null
            }
            if (text != null) Small(text, color = if (waits == WaitsFor.Nothing) look.dim else look.warn)
        }
        DevicesButton(app)
        IconButton({ change("") }) { Glyph("find", t("Search")) }
        if (active.isNotEmpty() || seeding.isNotEmpty()) {
            IconButton({ app.act { Core.tell("pause", "all") } }) { Glyph("pause", t("Pause all")) }
        } else if (all.any { it.state == State.Paused && !it.asks }) {
            IconButton({ app.act { Core.tell("resume", "all") } }) { Glyph("play", t("Resume all")) }
        }
    }
}

/** The actions for the selected downloads */
@Composable
private fun Selection(app: App, chosen: List<Item>, close: () -> Unit) {
    var isRemoving by remember { mutableStateOf(false) }
    val ids = chosen.map { it.id }
    Row(Modifier.fillMaxWidth().heightIn(min = 76.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton(close) { Glyph("close", t("Close")) }
        Text(n(ids.size.toLong(), "1 download", "{n} downloads"), Modifier.weight(1f).padding(start = 8.dp), fontSize = 18.sp)
        if (chosen.any { it.isActive || it.isSeeding }) {
            IconButton({
                app.act { Core.tell("pause", json("ids" to ids)) }
                close()
            }) { Glyph("pause", t("Pause")) }
        }
        if (chosen.any { it.state == State.Paused || it.state == State.Failed }) {
            IconButton({
                app.act { Core.tell("resume", json("ids" to ids)) }
                close()
            }) { Glyph("play", t("Resume")) }
        }
        IconButton({ isRemoving = true }) { Glyph("remove", t("Remove from list")) }
    }
    if (isRemoving) RemoveDialog(chosen, { isRemoving = false }) {
        app.remove(chosen, it)
        close()
    }
}

@Composable
fun RemoveDialog(chosen: List<Item>, close: () -> Unit, remove: (Boolean) -> Unit) {
    var hasFiles by remember { mutableStateOf(false) }
    val isDone = chosen.any { it.state == State.Done }
    val name = chosen.singleOrNull()?.let { shown(it.name) } ?: n(chosen.size.toLong(), "1 download", "{n} downloads")
    val lost = chosen.filter { it.state != State.Done }.sumOf { it.done }
    val about = list(
        if (lost > 0) t("{} of downloaded data will be deleted.", size(lost)) else null,
        if (isDone && !hasFiles) t("Completed files are not deleted.") else null,
        if (hasFiles) t("Completed files are deleted from the disk.") else null,
    )
    SureDialog(t("Remove {name}?", "name" to name), about, t("Remove"), close, {
        if (isDone) Check(t("Also delete from the disk"), hasFiles) { hasFiles = it }
    }) { remove(hasFiles) }
}

/** Removes downloads of this device from the list. */
fun App.remove(chosen: List<Item>, hasFiles: Boolean) = act { Core.tell("remove", json("ids" to chosen.map { it.id }, "delete_file" to hasFiles)) }

/** Deletes a completed file together with its entry. */
@Composable
fun DeleteDialog(app: App, item: Item, close: () -> Unit, deleted: () -> Unit) {
    SureDialog(t("Delete {name}?", "name" to shown(item.name)), size(item.done), t("Delete"), close) {
        app.remove(listOf(item), true)
        deleted()
    }
}

@Composable
fun DownloadRow(app: App, item: Item, isSelected: Boolean, isInside: Boolean, open: () -> Unit, select: () -> Unit, acts: Acts) {
    val look = LocalLook.current
    val color = look.colours[item.kind.colour]
    val isCompact = app.prefs.isCompact
    val space = if (isCompact) 5.dp else 10.dp
    Row(
        Modifier.fillMaxWidth().padding(start = if (isInside) 32.dp else 8.dp, end = 8.dp, top = 2.dp, bottom = 2.dp).clip(RoundedCornerShape(18.dp))
            .background(if (isSelected) look.up3 else Color.Transparent)
            .combinedClickable(onLongClick = select, role = Role.Button, onClick = open)
            .padding(start = 10.dp, top = space, bottom = space, end = 4.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Box(Modifier.size(if (isCompact) 38.dp else 46.dp).background(color.copy(alpha = 0.17f), RoundedCornerShape(if (isCompact) 12.dp else 14.dp)), Alignment.Center) {
            Glyph(if (isSelected) "ok" else item.kind.icon, null, color, if (isCompact) 20 else 24)
        }
        Column(Modifier.weight(1f)) {
            Text(shown(item.name), maxLines = 1, overflow = TextOverflow.MiddleEllipsis, fontSize = if (isCompact) 15.sp else 16.sp, fontWeight = FontWeight.Medium)
            if (item.state != State.Done) {
                Spacer(Modifier.height(if (isCompact) 5.dp else 7.dp))
                Bar(item.progress, if (item.state == State.Running) color else look.faint, Modifier.height(5.dp))
            }
            if (!isCompact) Spacer(Modifier.height(4.dp))
            val hasNumbers = !isCompact && item.state == State.Running && item.speed > 0 && item.step == null && item.torrent?.isChecking != true
            if (hasNumbers) {
                WithPercent(amountOf(item).orEmpty(), item.progress)
                Numbers(item.speed, item.torrent?.uploadSpeed, item.secondsLeft)
            } else if (item.state == State.Failed) {
                Small(describe(app, item, acts.isHere), color = look.bad, lines = 2)
            } else {
                WithPercent(describe(app, item, acts.isHere), item.progress.takeIf { !isCompact && item.state != State.Done && item.done > 0 })
            }
        }
        StateButton(item, acts)
    }
}

/** The button that fits to the state of a download */
@Composable
private fun StateButton(item: Item, acts: Acts) {
    fun tell(what: String) = acts.tell(what, listOf(item.id))
    when (item.state) {
        State.Running, State.Queued -> RoundButton("pause", t("Pause")) { tell("pause") }
        State.Paused -> RoundButton("play", t("Resume"), true) { tell("resume") }
        State.Failed -> RoundButton("again", t("Retry"), true) { tell("resume") }
        State.Done -> if (acts.isHere) RoundButton("open", t("Open")) { acts.open(item) } else RoundButton("more", t("More")) { acts.open(item) }
    }
}

/** A line of text with the progress at its end */
@Composable
fun WithPercent(text: String, progress: Float?, color: Color = LocalLook.current.dim) {
    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp)) {
        Small(text, Modifier.weight(1f), color, 1)
        if (progress != null) Small(percent(progress), lines = 1)
    }
}

/** The speeds and the time left of a running download. `up` is null if nothing can be uploaded. */
@Composable
fun Numbers(down: Long, up: Long?, left: Double?) {
    FlowRow(Modifier.padding(top = 2.dp), Arrangement.spacedBy(14.dp)) {
        Number("received", t("Speed (down)"), speed(down))
        if (up != null) Number("sent", t("Speed (up)"), speed(up))
        if (left != null) Number("clock", t("Time left"), duration(left))
    }
}

@Composable
private fun Number(icon: String, name: String, value: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(3.dp), verticalAlignment = Alignment.CenterVertically) {
        Glyph(icon, name, LocalLook.current.dim, 14)
        Small(value, color = LocalLook.current.ink, lines = 1)
    }
}

private fun amountOf(item: Item) = item.total?.let { partOf(item.done, it) } ?: if (item.done > 0) size(item.done) else null

@Composable
fun describe(app: App, item: Item, isHere: Boolean = true): String {
    val network by app.network.waitsFor.collectAsStateWithLifecycle()
    val waits = if (isHere) network else WaitsFor.Nothing
    val amount = amountOf(item)
    return when (item.state) {
        State.Done -> when {
            item.isSeeding && waits != WaitsFor.Nothing -> list(t("Seeding"), waiting(waits))
            item.isSeeding -> list(t("Seeding"), item.torrent?.uploadSpeed?.takeIf { it > 0 }?.let(::speed), t("{} uploaded", size(item.torrent?.uploaded ?: 0)))
            else -> list(size(item.done), item.finishedAt?.let(::whenAt))
        }
        State.Failed -> trouble(item.error, item.dir)
        State.Paused -> list(t("Paused"), amount)
        State.Queued -> list(waiting(waits) ?: when {
            item.torrent?.waitsFor == "vpn" -> t("Waiting for VPN")
            item.torrent?.waitsFor != null -> t("Waiting for the network adapter")
            item.retryAt != null -> t("Retrying")
            !isHere -> t("Queued")
            Plan.isStopped(item.queue) -> t("Queue stopped")
            !Plan.isOpen(item.queue) -> t("Waiting for the scheduled time")
            else -> t("Queued")
        }, amount)
        State.Running -> when {
            item.step == "looking" -> t("Reading page")
            item.step == "joining" -> t("Merging")
            item.step == "unpacking" -> t("Unpacking")
            item.torrent?.isChecking == true -> list(t("checking files").replaceFirstChar(Char::uppercase), amount)
            item.speed > 0 -> list(amount, speed(item.speed), item.secondsLeft?.let { t("{} left", duration(it)) })
            item.torrent != null && (!item.torrent.known || item.connections == 0) -> list(t("Searching for peers…"), amount)
            else -> list(t("Starting…"), amount)
        }
    }
}
