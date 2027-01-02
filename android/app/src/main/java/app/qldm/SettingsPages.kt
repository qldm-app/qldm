package app.qldm

import android.content.ClipData
import android.net.Uri
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.IconButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.unit.dp
import java.io.File
import java.io.IOException
import java.time.LocalDate
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

private const val WEBSITE = "https://qldm-app.github.io"
private const val MB = 1L shl 20

/** The categories of `usual_categories` in crates/ipc/src/lib.rs */
private fun usualCategories(folder: String): List<JSONObject> = listOf(
    t("Videos") to "mp4 mkv webm avi mov wmv m4v mpg mpeg flv",
    t("Music") to "mp3 flac wav ogg opus m4a aac wma",
    t("Images") to "jpg jpeg png gif webp svg bmp tif tiff heic avif psd",
    t("Documents") to "pdf doc docx xls xlsx ppt pptx odt ods odp txt rtf epub csv md",
    t("Programs") to "exe msi msix appx apk",
    t("Archives") to "zip 7z rar gz tgz xz bz2 zst tar cab iso img",
    t("Torrents") to "torrent",
).map { (name, extensions) -> category(name, "$folder/$name", extensions.split(' ')) }

private fun category(name: String, dir: String, extensions: List<String>) = json("name" to name, "dir" to dir, "extensions" to extensions)

private fun JSONObject.texts(name: String): List<String> = optJSONArray(name)?.let { all -> List(all.length()) { all.getString(it) } }.orEmpty()

private fun JSONObject.list(name: String): List<JSONObject> = getJSONArray(name).objects()

private fun List<JSONObject>.without(at: Int) = JSONArray(filterIndexed { index, _ -> index != at })

/** Replaces the entry at a position, or adds it at the end. */
private fun List<JSONObject>.put(at: Int, value: JSONObject) = JSONArray(toMutableList().also { if (at < it.size) it[at] = value else it += value })

/** Folders to choose from: those of the devices and of the categories */
private fun folders(settings: JSONObject): List<String> = Places.all.map { it.folder } + settings.list("categories").map { it.getString("dir") }

@Composable
fun GeneralPage(app: App, options: Options, settings: JSONObject) {
    val usual = settings.text("download_dir") ?: Places.own
    val prefs = app.prefs
    Gap()
    Group(null) {
        FolderRow(t("Default folder"), usual, folders(settings).filter { it == usual || Places.all.any { place -> place.folder == it } }) { chosen ->
            app.act {
                if (withContext(Dispatchers.IO) { Places.isWritable(chosen) }) {
                    options.change("download_dir" to chosen.takeIf { it != Places.own })
                } else {
                    Messages.show(t("Cannot write to the folder. Choose another one."))
                }
            }
        }
        val active = settings.getLong("max_active")
        ChoiceRow(t("Active at the same time"), null, numbers(active, "", 1, 2, 3, 4, 5, 8, 10, 20), active) { options.change("max_active" to it) }
        SwitchRow(t("Download only over Wi-Fi"), t("Downloads wait while only mobile data is available."), prefs.onlyWifi) {
            prefs.onlyWifi = it
            app.network.decide()
            Keeper.renew(app)
        }
    }
    Categories(options, settings, usual)
    Backup(app, options)
}

@Composable
private fun Categories(options: Options, settings: JSONObject, usual: String) {
    val all = settings.list("categories")
    var edited by rememberSaveable { mutableIntStateOf(-1) }
    Group(t("Categories")) {
        SwitchRow(t("Save files to category folders"), t("The folder can be changed for each download."), all.isNotEmpty()) {
            options.change("categories" to if (it) usualCategories(usual) else emptyList<JSONObject>())
        }
        all.forEachIndexed { index, one ->
            OpenRow(one.getString("name"), null, list(shownFolder(one.getString("dir")), one.texts("extensions").joinToString(" "))) { edited = index }
        }
        if (all.isNotEmpty()) OpenRow(t("Add category"), null) { edited = all.size }
    }
    if (edited < 0) return
    val old = all.getOrNull(edited)
    var name by remember { mutableStateOf(old?.getString("name").orEmpty()) }
    var extensions by remember { mutableStateOf(old?.texts("extensions").orEmpty().joinToString(" ")) }
    var dir by remember { mutableStateOf(old?.getString("dir") ?: usual) }
    val close = { edited = -1 }
    FormDialog(
        if (old == null) t("Add category") else t("Edit category"), close, name.isNotBlank(),
        remove = old?.let { { options.change("categories" to all.without(edited)) } },
        save = {
            val ends = extensions.lowercase().split(Regex("[\\s,;.]+")).filter { it.isNotEmpty() }
            options.change("categories" to all.put(edited, category(name.trim(), dir, ends)))
        },
    ) {
        Field(t("Category name"), name) { name = it }
        Field(t("File extensions"), extensions, "mp4 mkv webm") { extensions = it }
        FolderLine(t("Folder"), dir, null, (folders(settings) + dir).distinct()) { dir = it ?: usual }
    }
}

@Composable
private fun Backup(app: App, options: Options) {
    var links by rememberSaveable { mutableStateOf<String?>(null) }
    val copy = File(app.cacheDir, "backup.json")
    val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { to ->
        if (to == null) return@rememberLauncherForActivityResult
        app.act({ Messages.show(t("Export failed: {e}.", "e" to it)) }) {
            val count = withContext(Dispatchers.IO) {
                try {
                    (Core.ask("export", json("path" to copy.path, "prefs" to app.prefs.saved())) as Number).toLong().also {
                        app.contentResolver.openOutputStream(to, "wt").use { out -> copy.inputStream().use { it.copyTo(out ?: throw IOException()) } }
                    }
                } catch (e: IOException) {
                    throw Core.Problem("failed", e.message ?: t("Unknown error"))
                } finally {
                    copy.delete()
                }
            }
            Messages.show(n(count, "Settings and 1 download exported.", "Settings and {n} downloads exported."))
        }
    }
    val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { from ->
        if (from == null) return@rememberLauncherForActivityResult
        app.act({ Messages.show(t("Import failed: {e}.", "e" to it)) }) {
            val found = withContext(Dispatchers.IO) { linksOrBackup(app, from, copy) }
            if (found != null) {
                if (found.isEmpty()) Messages.show(t("No links found.")) else links = found.joinToString("\n")
                return@act
            }
            val imported = try {
                Core.get("import", copy.path)
            } finally {
                copy.delete()
            }
            imported.optJSONObject("prefs")?.let(app.prefs::take)
            options.read()
            Messages.show(n(imported.getLong("added"), "Settings and 1 download imported.", "Settings and {n} downloads imported."))
        }
    }
    Group(t("Backup")) {
        OpenRow(t("Export…"), null, t("Settings and list")) { save.launch("QLDM ${LocalDate.now()}.json") }
        OpenRow(t("Import…"), null, t("Passwords and cookies are not exported. Links can also be imported from text files and from IDM (.ef2).")) { open.launch(arrayOf("*/*")) }
    }
    links?.let { AddSheet(app, it) { links = null } }
}

/** The links of a text file. Null for a backup, which is copied to `copy`. */
private fun linksOrBackup(app: App, from: Uri, copy: File): List<String>? = try {
    app.contentResolver.openInputStream(from).use { input -> copy.outputStream().use { (input ?: throw IOException()).copyTo(it) } }
    if (copy.length() > 256 * MB) throw IOException()
    val start = copy.inputStream().use { it.readNBytesOf(512) }
    if (start.decodeToString().trimStart('\uFEFF', ' ', '\n', '\r', '\t').startsWith("{")) {
        null
    } else {
        val isWide = start.size > 1 && (start[0].toInt() and 0xff) + (start[1].toInt() and 0xff) == 0x1fd
        val links = if (copy.length() > 16 * MB) emptyList() else linksIn(copy.readText(if (isWide) Charsets.UTF_16 else Charsets.UTF_8))
        copy.delete()
        links
    }
} catch (e: IOException) {
    copy.delete()
    throw Core.Problem("failed", e.message ?: t("Unknown error"))
}

private fun java.io.InputStream.readNBytesOf(most: Int): ByteArray {
    val bytes = ByteArray(most)
    var size = 0
    while (size < most) size += read(bytes, size, most - size).takeIf { it > 0 } ?: break
    return bytes.copyOf(size)
}

@Composable
fun ConfirmationPage(options: Options, settings: JSONObject) {
    val ask = settings.getString("ask")
    val kinds = listOf(
        Triple("always", t("Always"), t("Confirm the name and folder of every download.")),
        Triple("new", t("New sites and file types only"), t("Known combinations are saved to the previously selected folder.")),
        Triple("large", t("Large files only"), t("Smaller files are saved to the default folder.")),
        Triple("never", t("Never"), t("All files are saved to the default or category folder.")),
    )
    Group(t("Confirm name and folder")) {
        for ((kind, title, about) in kinds) RadioRow(title, about, ask == kind) { options.change("ask" to kind) }
    }
    Gap()
    Group(null) {
        if (ask == "large") {
            val above = settings.getLong("ask_above")
            val sizes = (listOf(MB, 10 * MB, 50 * MB, 100 * MB, 500 * MB, 1024 * MB) + above).distinct().sorted().map { it to size(it) }
            ChoiceRow(t("Size threshold"), t("Files of unknown size also require confirmation."), sizes, above) { options.change("ask_above" to it) }
        }
        SwitchRow(
            t("Download while waiting for confirmation"), t("Keeps one-time links from expiring. Pauses at 256 MB until you confirm."),
            settings.getLong("fetch_while_asking") > 0,
        ) { options.change("fetch_while_asking" to if (it) 256 * MB else 0) }
    }
    val exceptions = settings.list("ask_except")
    Group(t("Exceptions")) {
        if (exceptions.isEmpty()) Small(t("Select “Don't ask again for” when confirming a download to add an exception."), Modifier.padding(16.dp))
        exceptions.forEachIndexed { index, one ->
            val files = one.text("extension")?.let { t("{end} files", "end" to it) } ?: t("All files")
            val from = one.text("site")?.let(::shown) ?: t("any site")
            val to = one.text("dir")?.let { t("Save to {}", shownFolder(it)) } ?: t("Save to the default folder")
            ActionsRow(t("{files} from {from}", "files" to files, "from" to from), to) {
                IconButton({ options.change("ask_except" to exceptions.without(index)) }) { Glyph("close", t("Remove")) }
            }
        }
    }
}

@Composable
fun StoragePage(app: App, options: Options, settings: JSONObject) {
    var leftovers by remember { mutableStateOf<List<JSONObject>?>(null) }
    var round by remember { mutableIntStateOf(0) }
    var isDeleting by remember { mutableStateOf(false) }
    LaunchedEffect(round) { app.act { leftovers = Core.list("leftovers").objects() } }
    fun clean(method: String, params: Any) = app.act {
        Core.tell(method, params)
        round++
    }
    Gap()
    Group(null) {
        for (place in Places.all) {
            val room = remember(place.folder, round) { File(place.folder).parentFile }
            if (room != null && room.totalSpace > 0) OpenRow(place.name, null, t("{} in use, {} free", size(room.totalSpace - room.usableSpace), size(room.usableSpace)))
        }
    }
    Group(t("Leftover files")) {
        val days = settings.getLong("keep_leftovers")
        val choices = listOf(0L, 7, 30, 90, days).distinct().sorted().map { it to if (it == 0L) t("Always") else n(it, "1 day", "{n} days") }
        ChoiceRow(t("Keep leftover files"), t("Files of downloads that are still in the list are never deleted."), choices, days) { options.change("keep_leftovers" to it) }
        val all = leftovers ?: return@Group
        val total = size(all.sumOf { it.getLong("size") })
        OpenRow(t("Leftover files"), null, if (all.isEmpty()) t("None.") else n(all.size.toLong(), "1 item, {}.", "{n} items, {}.", total))
        for (one in all) {
            val folder = one.getString("folder")
            ActionsRow(shown(one.getString("name")), list(size(one.getLong("size")), whenAt(one.getLong("since")))) {
                IconButton({ clean("adopt", folder) }) { Glyph("again", t("Restore to list")) }
                IconButton({ clean("remove_leftovers", JSONArray(listOf(folder))) }) { Glyph("remove", t("Delete")) }
            }
        }
        if (all.size > 1) OpenRow(t("Delete all"), null) { isDeleting = true }
    }
    val all = leftovers.orEmpty()
    if (isDeleting) {
        SureDialog(t("Delete all"), n(all.size.toLong(), "1 item, {}.", "{n} items, {}.", size(all.sumOf { it.getLong("size") })), t("Delete"), { isDeleting = false }) {
            clean("remove_leftovers", JSONArray(all.map { it.getString("folder") }))
        }
    }
}

@Composable
fun NetworkPage(app: App, options: Options, settings: JSONObject) {
    val none = t("No limit")
    Gap()
    Group(null) {
        val limit = settings.getLong("rate_limit")
        ChoiceRow(t("Speed limit"), t("Applies to all downloads combined."), limits(limit), limit) { options.change("rate_limit" to it) }
        val connections = settings.getLong("connections")
        ChoiceRow(
            t("Connections per download"), t("Automatic adjusts the number while downloading."),
            numbers(connections, t("Automatic"), 0, 1, 2, 4, 8, 16, 32), connections,
        ) { options.change("connections" to it) }
        val perHost = settings.getLong("connections_per_host")
        ChoiceRow(
            t("Connections per server"), t("Applies to all downloads combined. Some servers reject too many connections."),
            numbers(perHost, none, 0, 4, 8, 16, 32, 64), perHost,
        ) { options.change("connections_per_host" to it) }
        val retries = settings.getLong("retries")
        ChoiceRow(t("Retries after a connection error"), t("The delay increases with each retry."), numbers(retries, t("None"), 0, 1, 3, 5, 10, 50), retries) {
            options.change("retries" to it)
        }
    }
    Proxy(options, settings)
    Sites(options, settings)
}

private val ADDRESS = Regex("""(\[[0-9a-fA-F:.]+]|[^\s/:@\[\]]+):(\d{1,5})""")

fun isHostAndPort(address: String) = ADDRESS.matchEntire(address)?.let { it.groupValues[2].toInt() in 1..65535 } ?: false

@Composable
private fun Proxy(options: Options, settings: JSONObject) {
    val now = settings.getString("proxy")
    var kind by rememberSaveable { mutableStateOf<String?>(null) }
    val kinds = listOf("system" to t("System settings"), "none" to t("No proxy"), "http" to t("HTTP proxy"), "socks" to t("SOCKS5 proxy"))
    val about = t("For files and videos. Torrents have their own proxy setting.")
    Group(t("Proxy")) {
        ChoiceRow(t("Proxy"), about, kinds, now) { if (it == "http" || it == "socks") kind = it else options.change("proxy" to it) }
        if (now == "http" || now == "socks") OpenRow(t("Proxy address"), shown(settings.getString("proxy_address"))) { kind = now }
    }
    val chosen = kind ?: return
    var address by remember { mutableStateOf(settings.getString("proxy_address")) }
    var user by remember { mutableStateOf(settings.getString("proxy_user")) }
    var password by remember { mutableStateOf(settings.getString("proxy_password")) }
    val typed = address.trim().substringAfter("://").trimEnd('/')
    FormDialog(kinds.first { it.first == chosen }.second, { kind = null }, isHostAndPort(typed), save = {
        options.change("proxy" to chosen, "proxy_address" to typed, "proxy_user" to user.trim(), "proxy_password" to password)
    }) {
        Field(t("Proxy address"), address, "127.0.0.1:1080", t("Enter the proxy as host and port, such as 127.0.0.1:1080.").takeIf { typed.isNotEmpty() && !isHostAndPort(typed) }) { address = it }
        Field(t("User name"), user) { user = it }
        Field(t("Password"), password, isSecret = true) { password = it }
    }
}

/** The host in the typed text, such as `example.org` for `https://www.example.org/files` */
private fun siteIn(typed: String): String? {
    val host = typed.trim().lowercase().substringAfter("://").split('/', '?', '#', ':').first().removePrefix("*.").removePrefix("www.")
    return host.takeIf { it.isNotEmpty() && it.none { c -> c.isWhitespace() || c == '@' } }
}

@Composable
private fun Sites(options: Options, settings: JSONObject) {
    val all = settings.list("sites")
    val queues = queuesOf(settings)
    var edited by rememberSaveable { mutableIntStateOf(-1) }
    Group(t("Sites")) {
        Small(t("Use other settings for downloads from a site and its subdomains."), Modifier.padding(16.dp, 12.dp))
        all.forEachIndexed { index, rule ->
            val connections = rule.getLong("connections")
            val limit = rule.getLong("rate_limit")
            val facts = list(
                rule.text("dir")?.let(::shownFolder),
                rule.number("queue")?.let { id -> queues.find { it.getLong("id") == id } }?.let(::nameOf),
                if (connections > 0) n(connections, "1 connection", "{n} connections") else null,
                if (limit > 0) t("up to {}", speed(limit)) else null,
                rule.text("user_agent")?.let { t("Own user agent") },
            )
            OpenRow(shown(rule.getString("site")), null, facts.ifEmpty { t("No changes") }) { edited = index }
        }
        OpenRow(t("Add site"), null) { edited = all.size }
    }
    if (edited < 0) return
    val old = all.getOrNull(edited) ?: json("site" to "", "dir" to null, "queue" to null, "connections" to 0, "rate_limit" to 0, "user_agent" to null)
    var site by remember { mutableStateOf(old.getString("site")) }
    var agent by remember { mutableStateOf(old.text("user_agent").orEmpty()) }
    var rule by remember { mutableStateOf(old) }
    FormDialog(
        if (edited < all.size) t("Edit site") else t("Add site"), { edited = -1 }, siteIn(site) != null,
        remove = if (edited < all.size) ({ options.change("sites" to all.without(edited)) }) else null,
        save = { options.change("sites" to all.put(edited, rule.with("site" to siteIn(site), "user_agent" to agent.trim().ifEmpty { null }))) },
    ) {
        Field(t("Site"), site, "example.org") { site = it }
        FolderLine(t("Folder"), rule.text("dir"), t("Same as other downloads"), folders(settings).distinct()) { rule = rule.with("dir" to it) }
        if (queues.size > 1) {
            MenuLine(t("Queue"), queues.map { (it.getLong("id").takeIf { id -> id != 0L }) to nameOf(it) }, rule.number("queue")) { rule = rule.with("queue" to it) }
        }
        val connections = rule.getLong("connections")
        MenuLine(t("Connections per download"), numbers(connections, t("Automatic"), 0, 1, 2, 4, 8, 16, 32), connections) { rule = rule.with("connections" to it) }
        val limit = rule.getLong("rate_limit")
        MenuLine(t("Speed limit per download"), limits(limit), limit) { rule = rule.with("rate_limit" to it) }
        Field(t("User agent"), agent, t("Automatic")) { agent = it }
    }
}

fun versionNotice(newer: JSONObject) = t("Version {} is available", shown(newer.getString("version")))

@Composable
fun VersionRow(newer: JSONObject) {
    val browser = LocalUriHandler.current
    OpenRow(versionNotice(newer), null, t("Download the new package from the website.")) { browser.openUri(newer.getString("page")) }
}

@Composable
fun AboutPage(app: App, options: Options, settings: JSONObject) {
    val context = LocalContext.current
    val browser = LocalUriHandler.current
    val version = remember { context.packageManager.getPackageInfo(context.packageName, 0).versionName.orEmpty() }
    var isReading by rememberSaveable { mutableStateOf(false) }
    var release by remember { mutableStateOf<JSONObject?>(null) }
    var components by remember { mutableStateOf(emptyList<JSONObject>()) }
    LaunchedEffect(Unit) {
        app.act { components = Core.list("components").objects() }
        while (true) {
            try {
                release = Core.get("status").optJSONObject("release")
            } catch (_: Core.Problem) {
                // The rows for updates are hidden.
            }
            delay(1000)
        }
    }
    Gap()
    Group(null) {
        OpenRow("QaisLaib Download Manager (QLDM)", version)
        release?.takeIf { it.getBoolean("can_look") }?.let { now ->
            val newer = now.optJSONObject("newer")
            if (newer != null) VersionRow(newer)
            val lookedAt = now.number("looked_at")
            val isLooking = !now.isNull("step")
            val error = now.text("error")
            val about = when {
                isLooking -> t("Checking for updates…")
                error != null -> "${t("Update check failed")}: ${shown(error)}"
                lookedAt != null && newer == null -> t("Up to date. Last checked: {}.", whenAt(lookedAt))
                else -> null
            }
            OpenRow(t("Check for updates"), null, about) { if (!isLooking) app.act { Core.tell("look_for_release") } }
            SwitchRow(t("Check for updates automatically"), t("Once a day. Updates are installed only after you confirm."), settings.getBoolean("look_for_releases")) {
                options.change("look_for_releases" to it)
            }
        }
    }
    Gap()
    Group(null) {
        OpenRow(t("Website"), null, "qldm-app.github.io") { browser.openUri(WEBSITE) }
        OpenRow(t("Licenses"), null, t("Free software under the MIT License.")) { isReading = true }
        for (part in components) OpenRow(part.getString("name"), part.getString("version")) { browser.openUri(part.getString("site")) }
        OpenRow(t("Log file"), null, t("For troubleshooting.")) { Files.shareLog(app) }
        OpenRow(t("Diagnostic report"), null, t("Version, settings and errors. Contains no file names, folders or addresses.")) {
            clipboard(app).setPrimaryClip(ClipData.newPlainText("QLDM", report(app, version, settings)))
            Messages.show(t("Report copied."))
        }
    }
    if (isReading) LicensesDialog(app) { isReading = false }
}

private fun report(app: App, version: String, settings: JSONObject): String {
    val all = app.items.value.orEmpty()
    fun count(state: State) = all.count { it.state == state }
    val errors = all.mapNotNull { it.error }.distinct().filter { '/' !in it && '\\' !in it }.take(10)
    return listOf(
        t("QLDM {} on {} {}", version, "Android ${Build.VERSION.RELEASE}", Build.SUPPORTED_ABIS.first()),
        t(
            "Downloads: {} running, {} queued, {} paused, {} failed, {} completed",
            count(State.Running), count(State.Queued), count(State.Paused), count(State.Failed), count(State.Done),
        ),
        t(
            "Active {}, connections {}, per server {}, limit {}, temp folder {:?}, confirmation {:?}", settings.getLong("max_active"), settings.getLong("connections"),
            settings.getLong("connections_per_host"), settings.getLong("rate_limit"), settings.getString("work"), settings.getString("ask"),
        ),
    ).plus(errors.map { t("Error: {e}", "e" to it) }).joinToString("\n")
}
