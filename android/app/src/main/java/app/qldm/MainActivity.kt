package app.qldm

import android.Manifest
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.content.IntentCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.json.JSONObject

private val LINK = Regex("""(?i)\b(?:(?:https?|ftps?)://|magnet:\?)[^\s<>"]+""")

fun linksIn(text: String): List<String> = LINK.findAll(text).map { it.value.trimEnd('.', ',', ')', ';') }.distinct().toList()

class MainActivity : ComponentActivity() {
    /** Shared links that are not in the list yet */
    private val shared = mutableStateListOf<String>()

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        if (state == null) take(intent)
        val app = application as App
        setContent {
            val isDark = app.prefs.theme.isDark(isSystemInDarkTheme())
            LaunchedEffect(isDark) {
                val clear = android.graphics.Color.TRANSPARENT
                val style = if (isDark) SystemBarStyle.dark(clear) else SystemBarStyle.light(clear, clear)
                enableEdgeToEdge(style, style)
            }
            QldmTheme(app.prefs) { Main(app, shared) }
        }
    }

    override fun onStart() {
        super.onStart()
        (application as App).isVisible = true
    }

    override fun onStop() {
        super.onStop()
        (application as App).isVisible = false
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        take(intent)
    }

    private fun take(intent: Intent) {
        val isSent = intent.action == Intent.ACTION_SEND
        if (!isSent && intent.action != Intent.ACTION_VIEW) return
        if (!isSent && intent.data?.scheme == "qldm") {
            val isHelp = Help.isInvitation(intent.dataString.orEmpty())
            return (application as App).invite((if (isHelp) intent.dataString else intent.data?.encodedAuthority).orEmpty())
        }
        val file = if (isSent) IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java) else intent.data?.takeIf { it.scheme == "content" }
        if (file != null) return (application as App).run { act { openTorrent(this, file) { shared += it } } }
        val links = linksIn((if (isSent) intent.getStringExtra(Intent.EXTRA_TEXT) else intent.dataString).orEmpty())
        if (links.isEmpty()) Messages.show(t("No links found.")) else shared += links
    }
}

@Composable
private fun Main(app: App, shared: SnapshotStateList<String>) {
    Surface(Modifier.fillMaxSize()) {
        var mayWrite by remember { mutableStateOf(mayWrite(app)) }
        if (!mayWrite) {
            AskForFolder {
                mayWrite = mayWrite(app)
                app.start()
            }
            return@Surface
        }
        val items by app.items.collectAsStateWithLifecycle()
        val all = items
        when {
            app.problem != null -> Center(t("QLDM could not start.\n\n{e}", "e" to app.problem!!))
            all == null -> Box(Modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }
            else -> Screens(app, all, shared)
        }
    }
}

@Composable
private fun Screens(app: App, all: List<Item>, shared: SnapshotStateList<String>) {
    var screen by rememberSaveable { mutableIntStateOf(0) }
    val messages = remember { SnackbarHostState() }
    val message by Messages.shown.collectAsStateWithLifecycle()
    LaunchedEffect(message) {
        message?.let {
            messages.showSnackbar(it)
            Messages.shown.compareAndSet(it, null)
        }
    }
    LaunchedEffect(shared.size) {
        if (shared.isNotEmpty()) {
            screen = 0
            app.remote = null
        }
        val links = shared.toList()
        shared.clear()
        if (links.isNotEmpty()) open(app, links)
    }
    LaunchedEffect(app.remote?.address, app.opened) { if (app.remote != null) screen = 0 }
    androidx.activity.compose.BackHandler(screen != 0) { screen = 0 }
    CompositionLocalProvider(LocalBehind provides rememberBehind()) {
        Scaffold(
            snackbarHost = { SnackbarHost(messages) { Note(it.visuals.message) } },
            bottomBar = {
                TabBar(listOf(Tab("download", t("Downloads")), Tab("queue", t("Queues")), Tab("settings", t("Settings"), app.newer?.let(::versionNotice))), screen) { screen = it }
            },
        ) { space ->
            when (screen) {
                0 -> app.remote?.let { RemoteScreen(app, it, space) } ?: DownloadsScreen(app, all, space)
                1 -> QueuesScreen(app, all, space)
                else -> SettingsScreen(app, space)
            }
        }
        val files = all.find { it.id == app.files }
        if (files != null) FilesSheet(app, files) { app.files = null }
        val page = app.page
        if (page != null) VideoSheet(app, page) { app.page = null }
        else if (app.several != null) SeveralSheet(app, app.several!!) { app.several = null }
        else all.lastOrNull { it.asks }?.let { ConfirmSheet(app, it) }
        app.visitor?.let { VisitorDialog(app, it) }
        app.asksForHelp?.let { HelpDialog(app, it, Help.hostOf(it), null) { app.asksForHelp = null } }
        app.invitation?.let {
            key(it.getLong("id")) { HelpDialog(app, it.getString("link"), it.getString("host"), it.getString("name")) { app.decline(it) } }
        }
        app.invited?.let { key(it) { ConnectDialog(app, it) { app.invited = null } } }
    }
}

/** Shows the videos of a page, adds a link as a download, or shows several links for a selection. The videos of several pages get the quality that was used last. */
fun open(app: App, links: List<String>, more: (String) -> JSONObject = { json("url" to it, "ask" to true) }) {
    val torrents = app.items.value.orEmpty().mapNotNull { it.torrent?.hash }
    val (known, new) = links.partition { isMagnet(it) && hashOf(it) in torrents }
    if (known.isNotEmpty()) Messages.show(t("Already in the list"))
    val (pages, files) = new.partition(Core::isVideoPage)
    if (pages.size == 1) app.page = pages[0] else pages.forEach { page -> app.act { Core.tell("add", json("url" to page, "video" to app.prefs.video.wish())) } }
    if (files.size > 1) app.several = Several.Links(files, more) else files.forEach { file -> app.act { Core.tell("add", more(file)) } }
}

/** Adds a link, which then asks for the confirmation. */
fun add(app: App, link: String) = app.act {
    Core.tell("add", json("url" to link, "ask" to true))
}

@Composable
fun Center(text: String) {
    Box(Modifier.fillMaxSize().padding(32.dp), Alignment.Center) { Text(text, textAlign = TextAlign.Center, color = LocalLook.current.dim) }
}

@Composable
private fun AskForFolder(done: () -> Unit) {
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { done() }
    Column(Modifier.fillMaxSize().padding(32.dp), Arrangement.spacedBy(20.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
        Glyph("folder", size = 56)
        Text(t("QLDM saves files to the Download folder of this device."), textAlign = TextAlign.Center)
        MainButton(t("Allow access")) {
            ask.launch(arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE, Manifest.permission.READ_EXTERNAL_STORAGE))
        }
    }
}

/** Returns a function that asks once for the permission to show notifications. */
@Composable
fun askToNotify(app: App): () -> Unit {
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { }
    return {
        if (Build.VERSION.SDK_INT >= 33 && !app.prefs.askedToNotify && !Notes.mayShow(app)) {
            app.prefs.askedToNotify = true
            ask.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
}
