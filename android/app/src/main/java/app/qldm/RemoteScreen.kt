package app.qldm

import android.content.ActivityNotFoundException
import android.content.Intent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.FilterChip
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import java.io.IOException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

private fun unreachable() = t("QLDM cannot be reached. Is it open, and are both devices in the same network?")

/** What went wrong when another device was asked */
fun why(e: IOException) = (e as? Remote.Refused)?.let { trouble(it.message) } ?: unreachable()

/** The downloads of another device */
@Composable
fun RemoteScreen(app: App, device: Remote, below: PaddingValues) {
    val look = LocalLook.current
    var listed by remember(device.address) { mutableStateOf<Listed?>(null) }
    var problem by remember(device.address) { mutableStateOf<String?>(null) }
    var isUnknown by remember(device) { mutableStateOf(false) }
    var round by remember { mutableIntStateOf(0) }
    var isDone by rememberSaveable { mutableStateOf(false) }
    var open by rememberSaveable { mutableStateOf(emptyList<String>()) }
    var opened by rememberSaveable { mutableLongStateOf(0) }
    var isAdding by rememberSaveable { mutableStateOf(false) }
    var isLimiting by remember { mutableStateOf(false) }
    var isConnecting by remember { mutableStateOf(false) }
    var page by rememberSaveable { mutableStateOf<String?>(null) }
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(device, round) {
        owner.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (!isUnknown) {
                try {
                    val now = device.items()
                    listed = now
                    problem = null
                    if (now.name != null && now.name != device.name) app.keep(device.copy(name = now.name))
                } catch (e: Remote.Refused) {
                    isUnknown = e.status == 401
                    problem = if (isUnknown) t("This device is no longer connected.") else why(e)
                } catch (_: IOException) {
                    problem = unreachable()
                }
                delay(if (problem == null) 1000 else 4000)
            }
        }
    }
    fun tell(what: String, order: JSONObject) = app.reach {
        device.ask(what, order)
        round++
        if (what == "add") isDone = false
    }
    val acts = Acts(false, { what, ids -> tell(what, json("ids" to ids)) }) { opened = it.id }
    val all = listed?.items.orEmpty()
    val shown = lines(all.map { it.item }, { (it.state == State.Done) == isDone }) { it in open }
    BackHandler { app.remote = null }
    Screen(
        below,
        header = {
            val isActive = all.any { it.item.isActive }
            Row(Modifier.fillMaxWidth().heightIn(min = 76.dp).padding(start = 6.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                IconButton({ app.remote = null }) { Glyph("back", t("Back")) }
                Column(Modifier.weight(1f)) {
                    Title(shown(device.title), lines = 1)
                    val speed = listed?.speed?.takeIf { it > 0 }?.let(::speed)
                    if (problem == null && speed != null) Small(speed)
                }
                if (listed == null || problem != null) return@Row
                IconButton({ isLimiting = true }) { Glyph("limit", t("Speed limit")) }
                if (isActive) IconButton({ tell("pause", json("all" to true)) }) { Glyph("pause", t("Pause all")) }
                else if (all.any { it.item.state == State.Paused }) IconButton({ tell("resume", json("all" to true)) }) { Glyph("play", t("Resume all")) }
            }
            Row(Modifier.padding(horizontal = 16.dp), Arrangement.spacedBy(8.dp)) {
                for ((value, name) in listOf(false to t("Active"), true to t("Completed"))) {
                    FilterChip(isDone == value, { isDone = value }, { Text(name) }, shape = look.capsule(8))
                }
            }
        },
        button = { if (listed != null && problem == null) AddButton { isAdding = true } },
    ) { space ->
        when {
            problem != null -> Column(Modifier.fillMaxSize().padding(32.dp), Arrangement.spacedBy(20.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
                Text(problem!!, color = look.dim)
                if (isUnknown) MainButton(t("Connect")) { isConnecting = true }
            }
            listed == null -> Center(t("Connecting…"))
            shown.isEmpty() -> Center(if (isDone) t("No completed downloads") else t("No active downloads"))
            else -> LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = space.calculateTopPadding() + 6.dp, bottom = space.calculateBottomPadding() + 96.dp)) {
                items(shown, { it.key }) { line ->
                    when (line) {
                        is Line.One -> DownloadRow(app, line.item, false, line.isInside, { opened = line.item.id }, { opened = line.item.id }, acts)
                        is Line.Season -> SeasonRow(line)
                        is Line.Head -> {
                            fun toggle() {
                                open = if (line.isOpen) open - line.group.url else open + line.group.url
                            }
                            GroupRow(app, line.group, line.isOpen, false, ::toggle, ::toggle, acts)
                        }
                    }
                }
            }
        }
    }
    if (isLimiting) ChoiceDialog(t("Speed limit"), limits(listed?.limit ?: 0), listed?.limit ?: 0, { isLimiting = false }) { tell("limit", json("limit" to it)) }
    if (isConnecting) ConnectDialog(app, device.address) { isConnecting = false }
    if (isAdding) {
        AddSheet(app, take = { links ->
            val (pages, files) = links.partition(Core::isVideoPage)
            files.forEach { tell("add", json("url" to it)) }
            if (pages.size == 1) page = pages[0] else pages.forEach { tell("add", json("url" to it, "video" to app.prefs.video.wish())) }
        }) { isAdding = false }
    }
    page?.let { url -> RemoteVideoSheet(app, device, url, ::tell) { page = null } }
    all.find { it.item.id == opened }?.let { RemoteSheet(app, it, ::tell) { opened = 0 } }
}

/** What can be done with a download of another device */
@Composable
private fun RemoteSheet(app: App, one: RemoteItem, tell: (String, JSONObject) -> Unit, close: () -> Unit) {
    var isDeleting by remember { mutableStateOf(false) }
    var isRemoving by remember { mutableStateOf(false) }
    val item = one.item
    val ids = json("ids" to listOf(item.id))
    Sheet(close) {
        Heading(shown(item.name), describe(app, item, false))
        fun act(what: () -> Unit) = {
            what()
            close()
        }
        if (one.play != null) Act("play", t("Play"), act { play(app, one.play, item.name) })
        if (one.save != null) Act("received", t("Save to this device"), act {
            app.act {
                Core.tell("add", json("url" to one.save, "name" to item.name))
                Messages.show(t("Download added."))
            }
        })
        when {
            item.isActive -> Act("pause", t("Pause"), act { tell("pause", ids) })
            item.state != State.Done -> Act("play", t("Resume"), act { tell("resume", ids) })
        }
        Act("close", t("Remove from list")) { isRemoving = true }
        if (item.state == State.Done) Act("remove", t("Delete file")) { isDeleting = true }
    }
    if (isRemoving) RemoveDialog(listOf(item), { isRemoving = false }) {
        tell("remove", json("ids" to listOf(item.id), "file" to it))
        close()
    }
    if (isDeleting) SureDialog(t("Delete {name}?", "name" to shown(item.name)), size(item.done), t("Delete"), { isDeleting = false }) {
        tell("remove", json("ids" to listOf(item.id), "file" to true))
        close()
    }
}

/** Opens a file of another device in an app that plays it. */
private fun play(app: App, address: String, name: String) {
    val intent = Intent(Intent.ACTION_VIEW).setDataAndType(address.toUri(), Files.typeOf(name)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    try {
        app.startActivity(intent)
    } catch (_: ActivityNotFoundException) {
        Messages.show(t("No app can open this file."))
    }
}

/** The qualities of a video that another device will download */
@Composable
private fun RemoteVideoSheet(app: App, device: Remote, url: String, tell: (String, JSONObject) -> Unit, close: () -> Unit) {
    var found by remember { mutableStateOf<JSONObject?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(url) {
        try {
            val answer = device.ask("look", json("url" to url), 180)
            when {
                answer.getJSONArray("entries").length() > 0 -> problem = t("Playlists can only be added with QLDM on the device itself.")
                answer.getJSONArray("choices").length() == 0 -> problem = t("No video found on this page.")
                else -> found = answer
            }
        } catch (e: IOException) {
            problem = why(e)
        }
    }
    Sheet(close) {
        val video = found
        when {
            problem != null -> {
                Heading(t("No video found"), hostOf(url))
                Text(problem!!)
            }
            video == null -> {
                Heading(t("Searching for videos…"), hostOf(url))
                LinearProgressIndicator(Modifier.fillMaxWidth().padding(vertical = 12.dp))
            }
            else -> {
                val title = video.getString("title")
                Heading(shown(title), hostOf(url))
                for (choice in video.getJSONArray("choices").objects().map(::Choice).filter { !it.isMore }) {
                    Act(if (choice.isSound) "note" else "film", choice.name) {
                        tell("add", json("url" to video.getString("url"), "video" to choice.wish(title)))
                        close()
                    }
                }
            }
        }
    }
}

/** Connects with QLDM on another device, which shows a PIN for it. */
@Composable
fun ConnectDialog(app: App, known: String = "", close: () -> Unit) {
    var text by rememberSaveable { mutableStateOf(known.substringAfter("://")) }
    var request by rememberSaveable { mutableStateOf<String?>(null) }
    var pin by rememberSaveable { mutableStateOf("") }
    var problem by remember { mutableStateOf<String?>(null) }
    var isBusy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val address = Remote.addressOf(text)
    fun connect(to: String? = address) {
        val device = Remote(to ?: return, "")
        isBusy = true
        problem = null
        scope.launch {
            try {
                val asked = request
                if (asked == null) {
                    request = device.ask("ask", json()).getString("request")
                } else {
                    val new = device.copy(key = device.ask("connect", json("request" to asked, "pin" to pin.filter(Char::isDigit))).getString("key"))
                    app.keep(new)
                    app.remote = new
                    close()
                }
            } catch (e: Remote.Refused) {
                problem = when (e.status) {
                    403 -> t("The PIN is wrong.")
                    410 -> t("The PIN is no longer valid. Select Connect to get a new one.")
                    429 -> t("QLDM does not accept requests from this device at the moment. Try again later.")
                    else -> unreachable()
                }
                if (e.status != 403) request = null
                pin = ""
            } catch (_: IOException) {
                problem = unreachable()
            }
            isBusy = false
        }
    }
    var isScanning by rememberSaveable { mutableStateOf(false) }
    val scan = rememberScan({ isScanning = true }) { problem = t("QLDM may not use the camera. Allow it in the settings of the system, or enter the address.") }
    if (isScanning) {
        Scanner({ isScanning = false }) { code ->
            if (Help.isInvitation(code)) {
                app.invite(code)
                close()
                return@Scanner true
            }
            val found = Remote.addressOf(code) ?: return@Scanner false
            isScanning = false
            text = found.substringAfter("://")
            // With a known address, this dialog is there to connect again.
            if (known.isEmpty() && app.opens(found)) close() else connect(found)
            true
        }
    }
    val canConnect = !isBusy && address != null && (request == null || pin.count(Char::isDigit) == 6)
    FormDialog(t("Control another device"), close, canConnect, save = { connect() }, label = t("Connect"), stays = true) {
        if (request == null) {
            Small(t("Turn on Control from other devices in QLDM on the other device. Then scan the QR code that it shows, or enter the address."))
            if (scan != null) QuietButton(t("Scan QR code"), Modifier.fillMaxWidth(), !isBusy, scan)
            Field(t("Address"), text, "192.168.1.20:8130", problem) { text = it }
        } else {
            Small(t("Enter the PIN that QLDM shows."))
            Field("PIN", pin, problem = problem, isNumber = true) { pin = it }
        }
    }
}
