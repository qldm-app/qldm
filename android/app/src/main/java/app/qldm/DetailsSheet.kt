package app.qldm

import android.content.ClipData
import android.util.Base64
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.delay
import org.json.JSONObject

private class Piece(val start: Long, val end: Long, val done: Long, val helper: Int?)

@Composable
fun DetailsSheet(app: App, item: Item, close: () -> Unit) {
    val look = LocalLook.current
    val color = look.colours[item.kind.colour]
    var pieces by remember { mutableStateOf(emptyList<Piece>()) }
    var isRemoving by remember { mutableStateOf(false) }
    var isRenaming by remember { mutableStateOf(false) }
    var isDeleting by remember { mutableStateOf(false) }
    var isLimiting by remember { mutableStateOf(false) }
    var isMoving by remember { mutableStateOf(false) }
    var isSigningIn by remember { mutableStateOf(false) }
    var isUpdating by remember { mutableStateOf(false) }
    var hasMirrors by remember { mutableStateOf(false) }
    var hasPeers by remember { mutableStateOf(false) }
    var hasCrew by remember { mutableStateOf(false) }
    var helpers by remember { mutableStateOf(emptyList<Helper>()) }
    // The colors follow the one of the download, as on a computer.
    val others = look.colours.filter { it != color }
    val options = options(app)
    val queues = options.all?.let(::queuesOf).orEmpty().map { it.getLong("id") to nameOf(it) }
    LaunchedEffect(item.id, item.state) {
        while (item.state != State.Done) {
            pieces = try {
                Core.list("pieces", json("id" to item.id)).objects().map { Piece(it.getLong("start"), it.getLong("end"), it.getLong("done"), it.number("helper")?.toInt()) }
            } catch (_: Core.Problem) {
                emptyList()
            }
            helpers = if (pieces.all { it.helper == null }) emptyList() else try {
                Helper.all(Core.get("cooperate", json("id" to item.id)), others)
            } catch (_: Core.Problem) {
                emptyList()
            }
            if (item.state != State.Running) break
            delay(500)
        }
    }
    var events by remember { mutableStateOf(emptyList<Event>()) }
    LaunchedEffect(item.id, item.state, item.url) {
        try {
            events = Core.list("history", json("id" to item.id)).objects().map { Event(it.getLong("at"), it.getString("what"), it.text("detail")) }
        } catch (_: Core.Problem) {
            // It was removed.
        }
    }
    val ids = json("ids" to listOf(item.id))
    Sheet(close) {
        Text(shown(item.name), fontSize = 19.sp, fontWeight = FontWeight.SemiBold)
        Small(describe(app, item), color = if (item.state == State.Failed) look.bad else look.dim)
        if (item.state != State.Done && item.total != null) Parts(pieces, item.total, color, helpers)
        for (helper in helpers) if (helper.isShown) DeviceRow(helper.color, helper.name, helper.doing(), helper.done, maxOf(item.done, 1))
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp)) {
            val half = Modifier.weight(1f)
            when (item.state) {
                State.Done -> {
                    if (item.torrent?.isFolder != true) QuietButton(t("Share"), half) { Files.share(app, item) }
                    MainButton(t("Open"), half) { Files.open(app, item) }
                }
                State.Running, State.Queued -> MainButton(t("Pause"), half) { app.act { Core.tell("pause", ids) } }
                State.Paused -> MainButton(t("Resume"), half) { app.act { Core.tell("resume", ids) } }
                State.Failed -> {
                    if (item.needsPassword) QuietButton(t("Sign in…"), half) { isSigningIn = true }
                    MainButton(t("Retry"), half) { app.act { Core.tell("resume", ids) } }
                }
            }
        }
        if (item.state != State.Done) SpeedGraph(item, color)
        HorizontalDivider(color = look.line)
        Fact(t("Folder"), shownFolder(item.dir))
        if (item.torrent == null) Fact(t("Address"), item.url)
        if (item.state == State.Running || item.isSeeding) Fact(if (item.torrent == null) t("Connections") else t("Connected peers"), item.connections.toString())
        item.torrent?.let {
            Fact(t("Uploaded"), size(it.uploaded))
            Fact(t("Info hash"), it.hash)
        }
        item.resumable?.let { if (item.state != State.Done && item.torrent == null) Fact(t("Resumable"), if (it) t("Yes") else t("No")) }
        if (item.state != State.Done && queues.size > 1) Fact(t("Queue"), queues.firstOrNull { it.first == item.queue }?.second ?: queues[0].second)
        item.category?.let { Fact(t("Category"), shown(it)) }
        item.server?.let { Fact(t("Server"), list(shown(it.host), it.software?.let(::shown), if (it.isEncrypted) "HTTPS" else null)) }
        Fact(t("Added"), whenAt(item.addedAt))
        item.finishedAt?.let { Fact(t("Completed"), whenAt(it)) }
        // The values of a running download change several times per second, which also updates this.
        spent(events, System.currentTimeMillis() / 1000).takeIf { it > 0 }?.let { Fact(t("Time spent"), duration(it.toDouble())) }
        HorizontalDivider(color = look.line)
        if (item.torrent != null) {
            if (item.torrent.known) Act("file", t("Files")) { app.files = item.id }
            Act("server", t("Peers")) { hasPeers = true }
            if (item.state == State.Done) {
                val isOn = item.isSeeding
                Act(if (isOn) "pause" else "share", if (isOn) t("Stop seeding") else t("Start seeding")) { app.act { Core.tell("share", json("id" to item.id, "on" to !isOn)) } }
            }
        }
        if (item.state != State.Done) {
            Act("crew", t("Cooperative download…")) { hasCrew = true }
            Act("limit", if (item.rateLimit > 0) t("Speed limit: {limit}", "limit" to speed(item.rateLimit)) else t("Speed limit…")) { isLimiting = true }
            if (queues.size > 1) Act("queue", t("Move to queue")) { isMoving = true }
            OrderRow(app, item)
            if (item.isPlain) {
                Act("link", t("Update link…")) { isUpdating = true }
                Act("key", t("Sign in…")) { isSigningIn = true }
                Act("server", t("Mirrors")) { hasMirrors = true }
            }
        }
        if (item.hasContents) Act("zip", t("Contents of the archive")) { app.several = Several.Archive(item) }
        Act("copy", t("Copy link")) {
            clipboard(app).setPrimaryClip(ClipData.newPlainText("QLDM", item.url))
            Messages.show(t("Link copied."))
            close()
        }
        Act("edit", t("Rename")) { isRenaming = true }
        if (item.state == State.Done && item.torrent == null) {
            Act("again", t("Download again")) {
                add(app, item.url)
                close()
            }
        }
        Act("close", t("Remove from list")) { isRemoving = true }
        if (item.state == State.Done) Act("remove", t("Delete file")) { isDeleting = true }
        HorizontalDivider(color = look.line)
        History(events)
    }
    if (isSigningIn) SignInDialog(app, item) { isSigningIn = false }
    if (isUpdating) UpdateDialog(app, item) { isUpdating = false }
    if (hasMirrors) MirrorsDialog(app, item) { hasMirrors = false }
    if (hasCrew) CrewDialog(app, item, color, options.all, { options.change("remote" to true) }) { hasCrew = false }
    if (hasPeers) PeersDialog(item) { hasPeers = false }
    if (isDeleting) DeleteDialog(app, item, { isDeleting = false }, close)
    if (isLimiting) {
        ChoiceDialog(t("Speed limit"), limits(item.rateLimit), item.rateLimit, { isLimiting = false }) {
            app.act { Core.tell("change", json("id" to item.id, "rate_limit" to it)) }
        }
    }
    if (isMoving) {
        ChoiceDialog(t("Move to queue"), queues, item.queue, { isMoving = false }) {
            app.act { Core.tell("assign", json("ids" to listOf(item.id), "queue" to it)) }
        }
    }
    if (isRemoving) RemoveDialog(listOf(item), { isRemoving = false }) {
        app.remove(listOf(item), it)
        close()
    }
    if (isRenaming) {
        NameDialog(t("Rename"), t("Name"), item.name, { isRenaming = false }) { name ->
            app.act { Core.tell("change", json("id" to item.id, "place" to json("name" to name))) }
        }
    }
}

/** The parts of the file that are downloaded at the same time */
@Composable
private fun Parts(pieces: List<Piece>, total: Long, color: Color, helpers: List<Helper>) {
    val track = LocalLook.current.ink.copy(alpha = 0.1f)
    val isFromRight = LocalLayoutDirection.current == LayoutDirection.Rtl
    Canvas(Modifier.fillMaxWidth().height(22.dp).clip(RoundedCornerShape(7.dp))) {
        drawRect(track)
        fun part(from: Long, to: Long, shade: Color) {
            val (left, width) = size.width * from / total to size.width * (to - from) / total
            drawRect(shade, Offset(if (isFromRight) size.width - left - width else left, 0f), Size(width, size.height))
        }
        for (piece in pieces) {
            part(piece.start, piece.start + piece.done, piece.helper?.let(helpers::getOrNull)?.color ?: color)
            if (piece.start > 0) part(piece.start, piece.start + total / 400 + 1, track)
        }
    }
}

@Composable
fun Fact(name: String, value: String) {
    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
        Small(name, Modifier.widthIn(min = 96.dp))
        Text(value, Modifier.weight(1f), fontSize = 14.sp, lineHeight = 19.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
fun Act(icon: String, name: String, act: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(onClick = act).padding(vertical = 10.dp),
        Arrangement.spacedBy(14.dp), Alignment.CenterVertically,
    ) {
        Glyph(icon)
        Text(name, fontSize = 16.sp)
    }
}

/** The place of a download among the unfinished ones of its queue */
@Composable
private fun OrderRow(app: App, item: Item) {
    val all by app.items.collectAsStateWithLifecycle()
    val inside = all.orEmpty().filter { it.queue == item.queue && it.priority == item.priority && it.state != State.Done && !it.asks }.sortedBy { it.position }
    val at = inside.indexOfFirst { it.id == item.id }
    if (at < 0 || inside.size < 2) return
    fun move(id: Long, before: Long) = app.act { Core.tell("move", json("id" to id, "to" to json("before" to before))) }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(t("Position in the queue"), fontSize = 16.sp)
            Small(t("{} of {}", at + 1, inside.size))
        }
        IconButton({ move(item.id, inside[0].id) }, enabled = at > 0) { Glyph("first", t("Move to top"), ink(at > 0)) }
        IconButton({ move(item.id, inside[at - 1].id) }, enabled = at > 0) { Glyph("up", t("Move up"), ink(at > 0)) }
        val isLast = at == inside.lastIndex
        IconButton({ move(inside[at + 1].id, item.id) }, enabled = !isLast) { Glyph("down", t("Move down"), ink(!isLast)) }
        IconButton({ app.act { Core.tell("move", json("id" to item.id, "to" to "last")) } }, enabled = !isLast) { Glyph("last", t("Move to bottom"), ink(!isLast)) }
    }
}

@Composable
private fun ink(isOn: Boolean) = LocalLook.current.ink.copy(alpha = if (isOn) 1f else 0.3f)

private class Speeds(val every: Long, val values: List<Long>, val average: Long, val peak: Long)

/** The speed since the start of the download */
@Composable
private fun SpeedGraph(item: Item, color: Color) {
    var speeds by remember { mutableStateOf<Speeds?>(null) }
    LaunchedEffect(item.id, item.state) {
        while (true) {
            speeds = try {
                Core.get("speeds", json("id" to item.id)).let { all ->
                    val values = all.getJSONArray("values")
                    Speeds(all.getLong("every"), List(values.length()) { values.getLong(it) }, all.getLong("average"), all.getLong("peak"))
                }
            } catch (_: Core.Problem) {
                null
            }
            if (item.state != State.Running) break
            delay(1000)
        }
    }
    val shown = speeds?.takeIf { it.values.size > 2 && it.peak > 0 } ?: return
    val look = LocalLook.current
    val isFromRight = LocalLayoutDirection.current == LayoutDirection.Rtl
    val spoken = t("Speed graph. Average {}, highest {}", speed(shown.average), speed(shown.peak))
    Canvas(Modifier.fillMaxWidth().height(64.dp).semantics { contentDescription = spoken }) {
        val top = shown.values.max().coerceAtLeast(1)
        fun at(index: Int): Offset {
            val x = size.width * index / shown.values.lastIndex
            return Offset(if (isFromRight) size.width - x else x, size.height - (size.height - 2.dp.toPx()) * shown.values[index] / top)
        }
        val line = Path().apply {
            moveTo(at(0).x, at(0).y)
            for (index in 1..shown.values.lastIndex) lineTo(at(index).x, at(index).y)
        }
        val area = Path().apply {
            addPath(line)
            lineTo(at(shown.values.lastIndex).x, size.height)
            lineTo(at(0).x, size.height)
            close()
        }
        drawPath(area, color.copy(alpha = 0.16f))
        drawPath(line, color, style = Stroke(2.dp.toPx(), join = StrokeJoin.Round))
        drawLine(look.line, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx())
    }
    Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
        Small(t("{} ago", duration((shown.every * shown.values.size).toDouble())), color = look.faint)
        Small(list("${t("Average")} ${speed(shown.average)}", "${t("Highest")} ${speed(shown.peak)}"), color = look.faint)
    }
}

private class Event(val at: Long, val what: String, val detail: String?)

/** The time in which a download was running, without pauses, in seconds */
private fun spent(events: List<Event>, now: Long): Long {
    var since: Long? = null
    var all = 0L
    for (event in events) {
        if (event.what == "started") since = since ?: event.at
        if (event.what in listOf("paused", "interrupted", "failed", "fetched", "finished")) {
            all += event.at - (since ?: event.at)
            since = null
        }
    }
    return all + (since?.let { now - it } ?: 0)
}

@Composable
private fun History(events: List<Event>) {
    if (events.isEmpty()) return
    val look = LocalLook.current
    Text(t("History"), fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
    for (event in events.asReversed()) {
        Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
            val isBad = event.what == "failed" || event.what == "interrupted"
            Box(Modifier.padding(top = 7.dp).size(7.dp).background(if (isBad) look.warn else look.faint, CircleShape))
            Column(Modifier.weight(1f)) {
                Text(happened(event.what), fontSize = 15.sp)
                event.detail?.let { Small(shown(it), lines = 3) }
            }
            Small(whenAt(event.at))
        }
    }
}

private fun happened(what: String) = when (what) {
    "added" -> t("Added")
    "started" -> t("Started")
    "paused" -> t("Paused")
    "interrupted" -> t("Interrupted")
    "failed" -> t("Failed")
    "new_address" -> t("Link updated")
    "fetched" -> t("Transfer complete")
    "finished" -> t("Completed")
    else -> t("Changed")
}

/** The value of the header for a user name and password. Null if there is none. */
fun basic(user: String, password: String): String? =
    if (user.isEmpty() && password.isEmpty()) null else "Basic " + Base64.encodeToString("$user:$password".toByteArray(), Base64.NO_WRAP)

@Composable
private fun SignInDialog(app: App, item: Item, close: () -> Unit) {
    var user by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    val header = basic(user, password)
    val save = {
        app.act {
            Core.tell("change", json("id" to item.id, "address" to json("url" to item.url, "authorization" to header)))
            Core.tell("resume", json("ids" to listOf(item.id)))
        }
        Unit
    }
    FormDialog(t("Sign in to {site}", "site" to item.host), close, header != null, save = save, label = t("Sign in")) {
        Field(t("User name"), user) { user = it }
        Field(t("Password"), password, isSecret = true) { password = it }
        Small(t("Stored encrypted and deleted when the download completes."))
        if (!item.url.startsWith("https:")) Small(t(" Warning: this site does not use HTTPS, so the password is sent unencrypted.").trim(), color = LocalLook.current.warn)
    }
}

@Composable
private fun UpdateDialog(app: App, item: Item, close: () -> Unit) {
    var url by remember { mutableStateOf("") }
    val link = linksIn(url).singleOrNull()
    val save = {
        app.act {
            Core.tell("change", json("id" to item.id, "address" to json("url" to link)))
            Core.tell("resume", json("ids" to listOf(item.id)))
        }
        Unit
    }
    FormDialog(t("Update link"), close, link != null, save = save, label = t("Resume")) {
        Small(t("Enter a new link for {name}. The download resumes if the file is the same.", "name" to shown(item.name)))
        Field(t("Link"), url, "https://") { url = it }
    }
}

private class Mirror(val url: String, val connections: Long, val standing: Any)

/** Other servers with the same file */
@Composable
private fun MirrorsDialog(app: App, item: Item, close: () -> Unit) {
    val look = LocalLook.current
    var all by remember { mutableStateOf(emptyList<Mirror>()) }
    var new by remember { mutableStateOf("") }
    suspend fun ask(urls: List<String>?) {
        all = Core.list("mirrors", json("id" to item.id, "urls" to urls)).objects().map { Mirror(it.getString("url"), it.getLong("connections"), it.get("standing")) }
    }
    LaunchedEffect(item.id) {
        while (true) {
            try {
                ask(null)
            } catch (_: Core.Problem) {
                break
            }
            delay(1000)
        }
    }
    val link = linksIn(new).singleOrNull()?.takeIf { one -> one != item.url && all.none { it.url == one } }
    val add = {
        app.act {
            ask(all.map { it.url } + link!!)
            new = ""
        }
        Unit
    }
    FormDialog(t("Mirrors"), close, link != null, save = add, label = t("Add"), stays = true) {
        Small(t("The same file on other servers. It is downloaded from all of them at the same time after a comparison."))
        for (mirror in all) {
            val why = (mirror.standing as? JSONObject)?.text("bad")
            val (about, color) = when {
                why != null -> t("Not used: {}", shown(why)) to look.warn
                mirror.standing == "new" -> t("Checking…") to look.dim
                mirror.connections > 0 -> n(mirror.connections, "1 connection", "{n} connections") to look.dim
                else -> t("Ready") to look.dim
            }
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(hostOf(mirror.url), fontSize = 15.sp)
                    Small(about, color = color)
                }
                IconButton({ app.act { ask(all.map { it.url } - mirror.url) } }) { Glyph("close", t("Remove mirror")) }
            }
        }
        Field(t("Link to the same file on another server"), new, "https://") { new = it }
    }
}
