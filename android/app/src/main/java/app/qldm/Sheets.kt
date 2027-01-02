package app.qldm

import android.content.ClipboardManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.mutableStateSetOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Sheet(close: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    val look = LocalLook.current
    val round = RoundedCornerShape(topStart = 32.dp, topEnd = 32.dp)
    ModalBottomSheet(
        close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), shape = round, dragHandle = null,
        containerColor = if (look.isGlass) Color.Transparent else look.sheet, contentColor = look.ink, contentWindowInsets = { WindowInsets() },
    ) {
        Column(Modifier.fillMaxWidth().glass(round, 32.dp, look.thick, 18.dp, Hidden.Bottom), horizontalAlignment = Alignment.CenterHorizontally) {
            BottomSheetDefaults.DragHandle()
            Column(
                Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 16.dp).navigationBarsPadding(),
                Arrangement.spacedBy(14.dp), content = content,
            )
        }
    }
}

fun clipboard(app: App) = app.getSystemService(ClipboardManager::class.java)

/** Asks for links. `take` receives them for another device, which has no further options. */
@Composable
fun AddSheet(app: App, start: String = "", take: ((List<String>) -> Unit)? = null, close: () -> Unit) {
    var text by rememberSaveable { mutableStateOf(start) }
    var isRead by rememberSaveable { mutableStateOf(false) }
    // The clipboard can only be read while the window has the focus.
    val hasFocus = LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(hasFocus) {
        if (!hasFocus || isRead) return@LaunchedEffect
        isRead = true
        val copied = clipboard(app).primaryClip?.getItemAt(0)?.coerceToText(app)?.toString().orEmpty()
        if (text.isEmpty()) text = linksIn(copied).joinToString("\n")
    }
    val links = linksIn(text).let { all -> all.singleOrNull()?.let(::numbered) ?: all }
    val chooseTorrent = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { from ->
        if (from != null) {
            app.act { openTorrent(app, from) }
            close()
        }
    }
    var hasMore by rememberSaveable { mutableStateOf(false) }
    val more = remember { More() }
    Sheet(close) {
        Text(t("Add download"), fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
        OutlinedTextField(text, { text = it }, Modifier.fillMaxWidth(), label = { Text(t("Link")) }, placeholder = { Text("https://") }, minLines = 2, maxLines = 6)
        if (hasMore) MoreFields(more, links.size <= 1) else if (take == null) TextButton({ hasMore = true }) { Text(t("More options"), color = LocalLook.current.key) }
        MainButton(if (links.size > 1) n(links.size.toLong(), "Download 1 file", "Download {n} files") else t("Download"), Modifier.fillMaxWidth(), links.isNotEmpty() && more.isValid) {
            if (take != null) take(links) else open(app, links) { more.fields(it, links.size == 1) }
            close()
        }
        // Few apps know the type of torrent files.
        if (text.isBlank() && take == null) TextButton({ chooseTorrent.launch(arrayOf("*/*")) }, Modifier.align(Alignment.CenterHorizontally)) { Text(t("Open torrent"), color = LocalLook.current.key) }
    }
}

/** Optional fields for a new download */
private class More {
    var user by mutableStateOf("")
    var password by mutableStateOf("")
    var sum by mutableStateOf("")
    var connections by mutableLongStateOf(0)
    var rateLimit by mutableLongStateOf(0)

    val isValid get() = sum.isBlank() || Regex("[0-9a-fA-F]{64}").matches(sum.trim())

    fun fields(link: String, isOnly: Boolean) = json(
        "url" to link, "ask" to true, "authorization" to basic(user, password), "connections" to connections, "rate_limit" to rateLimit,
        "sha256" to sum.trim().ifEmpty { null }.takeIf { isOnly },
    )
}

@Composable
private fun MoreFields(more: More, isOnly: Boolean) {
    Field(t("User name"), more.user) { more.user = it }
    Field(t("Password"), more.password, isSecret = true) { more.password = it }
    if (isOnly) {
        val problem = if (more.isValid) null else t("A SHA-256 checksum must have 64 hexadecimal characters.")
        Field(t("Checksum (SHA-256)"), more.sum, problem = problem) { more.sum = it }
    }
    MenuLine(t("Connections"), numbers(0, t("Automatic"), 1, 2, 4, 8, 16, 32), more.connections, "link") { more.connections = it }
    MenuLine(t("Speed limit"), limits(0), more.rateLimit, "limit") { more.rateLimit = it }
}

/** Name, size and folder of a new download */
@Composable
fun ConfirmSheet(app: App, item: Item) {
    var name by rememberSaveable(item.id) { mutableStateOf<String?>(null) }
    var dir by rememberSaveable(item.id) { mutableStateOf<String?>(null) }
    var folders by remember(item.id) { mutableStateOf(emptyList<String>()) }
    var exceptFor by rememberSaveable(item.id) { mutableStateOf(0) }
    val askToNotify = askToNotify(app)
    val torrent = item.torrent
    val files = torrentFiles(item)
    val chosen = remember(files) { mutableStateSetOf<Int>().apply { addAll(files.orEmpty().filter { it.isWanted }.map { it.number }) } }
    LaunchedEffect(item.id, item.name) {
        try {
            val suggested = Core.get("suggest", json("id" to item.id)).getJSONArray("folders").objects().map { it.getString("dir") }
            folders = (suggested + item.dir + Places.all.map { it.folder }).distinct()
        } catch (_: Core.Problem) {
            // The folder of the download remains.
        }
    }
    fun decide(answer: String) = app.act {
        val place = json("dir" to dir, "name" to name?.trim()?.ifEmpty { null })
        if (answer == "download" && exceptFor > 0) {
            val (site, kind) = item.host.takeIf { exceptFor != 3 } to extension(item.name).takeIf { exceptFor != 2 && it.isNotEmpty() }
            val exceptions = Core.get("settings").getJSONArray("ask_except").put(json("site" to site, "extension" to kind, "dir" to (dir ?: item.dir)))
            Core.tell("change_settings", json("ask_except" to exceptions))
        }
        val some = chosen.sorted().takeIf { answer != "cancel" && files != null && it.size < files.size }
        Core.tell("decide", json("id" to item.id, "answer" to answer, "place" to place, "files" to some))
    }
    Sheet({ decide("cancel") }) {
        Text(if (torrent == null) t("New download") else t("Download torrent"), fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
        OutlinedTextField(name ?: item.name, { name = it }, Modifier.fillMaxWidth(), label = { Text(t("Name")) }, maxLines = 3)
        if (torrent != null) TorrentFacts(app, item, files, chosen) else Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
            Small(if (item.state == State.Failed) trouble(item.error, item.dir) else item.total?.let(::size) ?: if (item.done > 0) size(item.done) else t("Starting…"))
            Small(item.host)
        }
        FolderLine(t("Save to"), dir ?: item.dir, null, folders) { dir = it }
        val end = extension(item.name)
        if (item.isPage) {
            Act("film", t("Find videos on this page")) {
                decide("cancel")
                app.page = item.url
            }
            Act("link", t("Links on {}", item.host)) {
                decide("cancel")
                app.several = Several.Page(item.url)
            }
        }
        if (item.hasContents) Act("zip", t("Contents of the archive")) { app.several = Several.Archive(item) }
        val kind = if (end.isEmpty()) t("files") else t("{e} files", "e" to end)
        val scopes = listOf(0 to t("No"), 1 to t("{files} from {site}", "files" to kind, "site" to item.host), 2 to t("all files from {site}", "site" to item.host)) +
            if (end.isEmpty()) emptyList() else listOf(3 to t("{files} from any site", "files" to kind))
        if (torrent == null) MenuLine(t("Don't ask again for"), scopes, exceptFor, "ok") { exceptFor = it }
        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), Arrangement.spacedBy(10.dp)) {
            val canStart = files.isNullOrEmpty() || chosen.isNotEmpty()
            QuietButton(t("Download later"), Modifier.weight(1f).fillMaxHeight(), canStart) { decide("later") }
            MainButton(t("Download"), Modifier.weight(1f).fillMaxHeight(), canStart) {
                decide("download")
                askToNotify()
            }
        }
    }
}

/** A folder that can be chosen from a menu. `usual` is the name of no folder, if that is possible. */
@Composable
fun FolderLine(title: String, dir: String?, usual: String?, folders: List<String>, choose: (String?) -> Unit) =
    FolderMenu(dir, usual, folders, choose) { open -> OpenLine(title, dir?.let(::shownFolder) ?: usual.orEmpty(), "folder", open) }

/** The same as a row of the settings */
@Composable
fun FolderRow(title: String, dir: String, folders: List<String>, choose: (String) -> Unit) =
    FolderMenu(dir, null, folders, { if (it != null) choose(it) }) { open -> OpenRow(title, null, shownFolder(dir), open) }

@Composable
private fun FolderMenu(dir: String?, usual: String?, folders: List<String>, choose: (String?) -> Unit, line: @Composable (open: () -> Unit) -> Unit) {
    var isChoosing by remember { mutableStateOf(false) }
    var isNaming by remember { mutableStateOf(false) }
    Box {
        line { isChoosing = true }
        Menu(isChoosing, { isChoosing = false }) {
            for (folder in listOfNotNull(usual?.let { null to it }) + folders.map { it to shownFolder(it) }) {
                DropdownMenuItem({ Text(folder.second) }, {
                    isChoosing = false
                    choose(folder.first)
                }, leadingIcon = { Glyph("folder") })
            }
            DropdownMenuItem({ Text(t("New folder…")) }, {
                isChoosing = false
                isNaming = true
            }, leadingIcon = { Glyph("add") })
        }
    }
    if (isNaming) {
        NameDialog(t("New folder"), t("Name"), "", { isNaming = false }) { new ->
            val place = dir?.let(Places::of)?.folder ?: Places.own
            choose(place + "/" + new.split('/').map { it.trim() }.filter { it.isNotEmpty() && it != "." && it != ".." }.joinToString("/"))
        }
    }
}

@Composable
fun OpenLine(title: String, value: String, icon: String? = null, open: () -> Unit) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(onClick = open).padding(vertical = 8.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        if (icon != null) Glyph(icon)
        Column(Modifier.weight(1f)) {
            Small(title)
            Text(value, maxLines = 2, overflow = TextOverflow.MiddleEllipsis)
        }
        Glyph("down", color = look.dim)
    }
}
