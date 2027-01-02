package app.qldm

import android.net.Uri
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateSet
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import java.io.File
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** The size at which the queue refuses torrent files */
private const val LARGEST = 64L shl 20

/** Adds the torrent of a file. */
suspend fun openTorrent(app: App, file: File, take: (String) -> Unit = { open(app, listOf(it)) }) {
    app.started()
    val contents = try {
        Core.get("read_torrent", file.path)
    } catch (e: Core.Problem) {
        throw Core.Problem(e.code, t("Invalid torrent file: {e}.", "e" to e.message.orEmpty()))
    }
    take(contents.getString("link"))
}

/** The same for a file of another app */
suspend fun openTorrent(app: App, from: Uri, take: (String) -> Unit = { open(app, listOf(it)) }) {
    val copy = withContext(Dispatchers.IO) { File.createTempFile("open", ".torrent", app.cacheDir) }
    try {
        withContext(Dispatchers.IO) {
            try {
                app.contentResolver.openInputStream(from).use { input -> copy.outputStream().use { copyUpTo(LARGEST, input ?: throw IOException(), it) } }
            } catch (e: IOException) {
                throw Core.Problem("failed", t("Invalid torrent file: {e}.", "e" to e.message.orEmpty()))
            } catch (_: SecurityException) {
                // The other app has not given access.
                throw Core.Problem("failed", t("Moved or deleted"))
            }
        }
        openTorrent(app, copy, take)
    } finally {
        copy.delete()
    }
}

fun copyUpTo(most: Long, from: java.io.InputStream, to: java.io.OutputStream) {
    val part = ByteArray(1 shl 16)
    var size = 0L
    while (size <= most) {
        val count = from.read(part)
        if (count < 0) return
        to.write(part, 0, count)
        size += count
    }
}

class TorrentFile(json: JSONObject) {
    val number = json.getInt("number")
    val path: String = json.getString("path")
    val size = json.getLong("size")
    val done = json.getLong("done")
    val isWanted = json.getBoolean("wanted")
}

/** The files of a torrent. Null until its list of files is there. */
@Composable
fun torrentFiles(item: Item): List<TorrentFile>? {
    var files by remember(item.id) { mutableStateOf<List<TorrentFile>?>(null) }
    val isKnown = item.torrent?.known == true
    LaunchedEffect(item.id, isKnown, item.state) {
        while (isKnown) {
            try {
                files = Core.get("contents", json("id" to item.id)).getJSONArray("files").objects().map(::TorrentFile)
            } catch (_: Core.Problem) {
                // The list of files is not there yet.
            }
            if (files != null && item.state != State.Running) break
            delay(2000)
        }
    }
    return files
}

/** The state and the files of a torrent that is not confirmed yet */
@Composable
fun TorrentFacts(app: App, item: Item, files: List<TorrentFile>?, chosen: SnapshotStateSet<Int>) {
    val look = LocalLook.current
    val settings = options(app).all
    val others = if (settings?.getBoolean("torrent_vpn") == true) t("Only with VPN") else t("Your IP address is visible to other peers.")
    val isBad = item.state == State.Failed
    Small(
        when {
            isBad -> trouble(item.error, item.dir)
            item.torrent?.waitsFor == "vpn" -> t("The file list is fetched when a VPN is connected.")
            item.torrent?.known != true -> t("Fetching the file list. {others}", "others" to others)
            else -> list(size(files?.filter { it.number in chosen }?.sumOf { it.size } ?: item.total ?: 0), t("Torrent"))
        },
        color = if (isBad) look.bad else look.dim,
    )
    if (files == null) return
    if (!isBad && item.torrent?.known == true) Small(others)
    if (files.size < 2) return
    val isAll = chosen.size == files.size
    val count = files.size.toLong()
    val title = if (isAll) n(count, "The only file", "All {n} files") else n(count, "{chosen} of 1 file", "{chosen} of {n} files", "chosen" to chosen.size)
    Column {
        Check(title, isAll, isStrong = true) { on -> if (on) chosen += files.map { it.number } else chosen.clear() }
        HorizontalDivider(color = look.line)
        // Torrents can have thousands of files.
        LazyColumn(Modifier.heightIn(max = 300.dp)) {
            items(files, { it.number }) { file ->
                Check(shown(file.path), file.number in chosen, size(file.size)) { on -> if (on) chosen += file.number else chosen -= file.number }
            }
        }
        HorizontalDivider(color = look.line)
    }
}

/** The files of a torrent in the list, which can be opened when they are completed */
@Composable
fun FilesSheet(app: App, item: Item, close: () -> Unit) {
    val look = LocalLook.current
    val files = torrentFiles(item)
    Sheet(close) {
        Text(shown(item.name), fontSize = 19.sp, fontWeight = FontWeight.SemiBold)
        if (files == null) return@Sheet Small(t("Starting…"))
        LazyColumn(Modifier.heightIn(max = 520.dp)) {
            items(files, { it.number }) { file ->
                val path = item.file?.let { if (item.torrent?.isFolder == true) "$it/${file.path}" else it }
                val canOpen = item.state == State.Done && file.isWanted && path != null
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(canOpen) { Files.open(app, path!!) }.padding(vertical = 9.dp),
                    Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
                ) {
                    val kind = Kind.of(file.path)
                    Glyph(kind.icon, color = if (file.isWanted) look.colours[kind.colour] else look.faint)
                    Column(Modifier.weight(1f)) {
                        Text(shown(file.path), color = if (file.isWanted) look.ink else look.dim, fontSize = 15.sp, maxLines = 2, overflow = TextOverflow.MiddleEllipsis)
                        Small(
                            when {
                                !file.isWanted -> list(t("Not selected"), size(file.size))
                                file.done >= file.size -> size(file.size)
                                else -> partOf(file.done, file.size)
                            },
                        )
                    }
                }
            }
        }
    }
}

/** The peers and trackers of a torrent */
@Composable
fun PeersDialog(item: Item, close: () -> Unit) {
    val look = LocalLook.current
    var swarm by remember { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(item.id) {
        while (true) {
            swarm = try {
                Core.get("swarm", json("id" to item.id))
            } catch (_: Core.Problem) {
                null
            }
            delay(2000)
        }
    }
    InfoDialog(t("Peers"), close) {
        val peers = swarm?.getJSONArray("peers")?.objects().orEmpty()
        val trackers = swarm?.getJSONArray("trackers")?.objects().orEmpty()
        Fact(t("Connected"), (swarm?.getInt("connected") ?: 0).toString())
        Fact(t("Seeders"), (swarm?.getInt("seeders") ?: 0).toString())
        Text(t("Trackers"), fontWeight = FontWeight.SemiBold)
        if (trackers.isEmpty()) Small(t("No trackers. Peers are found through DHT."))
        for (one in trackers) {
            val problem = one.text("error")
            val (seeders, leechers) = one.number("seeders") to one.number("leechers")
            Text(shown(one.getString("name")), fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            Small(
                when {
                    problem != null -> shown(problem.replaceFirstChar(Char::uppercase))
                    seeders != null && leechers != null -> list(n(seeders, "1 seeder", "{n} seeders"), n(leechers, "1 leecher", "{n} leechers"))
                    else -> t("Not contacted yet")
                },
                color = if (problem != null) look.warn else look.dim,
            )
        }
        Text(t("Connected peers"), fontWeight = FontWeight.SemiBold)
        if (peers.isEmpty()) {
            val isOn = item.state == State.Running || item.isSeeding
            Small(if (isOn) t("No peers connected.") else t("Peers are shown while the torrent is downloading or seeding."))
        }
        for (one in peers.take(30)) {
            Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp)) {
                Column(Modifier.weight(1f)) {
                    Text(shown(one.getString("address")), fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                    Small(one.text("client")?.let(::shown) ?: t("Unknown client"), lines = 1)
                }
                Column(horizontalAlignment = Alignment.End) {
                    for ((name, field) in listOf(t("down|speed") to "down", t("up|speed") to "up")) one.getLong(field).takeIf { it > 0 }?.let { Small("${speed(it)} $name") }
                }
            }
        }
        val more = (swarm?.getInt("connected") ?: 0) - peers.take(30).size
        if (more > 0) Small(t("{} more", more))
    }
}

@Composable
fun TorrentsPage(app: App, options: Options, settings: JSONObject) {
    val vpn by app.network.vpn.collectAsStateWithLifecycle()
    Gap()
    Group(null) {
        Small(
            t("Torrents upload data to other peers while downloading. As with every torrent client, other peers can see your IP address. To hide it, use a VPN or a proxy."),
            Modifier.padding(16.dp, 12.dp),
        )
        val needsVpn = settings.getBoolean("torrent_vpn")
        val state = when {
            !needsVpn -> t("Torrents wait until a VPN is connected, and stop when it is disconnected. Other downloads are not affected.")
            vpn != null -> t("Connected: {}", shown(vpn!!))
            else -> t("No VPN is connected. Torrents wait.")
        }
        SwitchRow(t("Only with VPN"), state, needsVpn) { options.change("torrent_vpn" to it, "torrent_adapter" to null) }
    }
    Group(t("Seeding")) {
        val share = settings.getBoolean("share")
        SwitchRow(t("Seed completed torrents"), t("Seeding can also be started or stopped for each torrent."), share) { options.change("share" to it) }
        if (share) {
            val ratio = settings.getDouble("share_ratio")
            val ratios = (listOf(0.0, 0.5, 1.0, 1.5, 2.0, 3.0) + ratio).distinct().sorted().map { it to if (it == 0.0) t("No limit") else it.toString() }
            ChoiceRow(t("Seed ratio limit"), t("Seeding stops when uploaded data reaches this multiple of the torrent size."), ratios, ratio) { options.change("share_ratio" to it) }
        }
        val upload = settings.getLong("upload_limit")
        val limits = (limits(upload) + listOf(100L shl 10).map { it to speed(it) }).distinct().sortedBy { it.first }
        ChoiceRow(t("Upload limit"), t("Applies to all torrents combined."), limits, upload) { options.change("upload_limit" to it) }
    }
    Group(t("Connections")) {
        SwitchRow(
            t("Encrypt connections"), t("Avoids throttling by some networks. Falls back to unencrypted if a peer does not support it."),
            settings.getBoolean("encrypt"),
        ) { options.change("encrypt" to it) }
        val proxy = settings.text("torrent_proxy")
        val isIn = settings.getBoolean("let_in")
        val about = if (proxy != null) t("Not possible while a proxy is used.") else t("Improves the connection to peers. If a firewall is active, it must allow the port.")
        SwitchRow(t("Allow incoming connections"), about, isIn) { options.change("let_in" to it) }
        if (isIn) {
            val port = settings.getLong("torrent_port")
            ChoiceRow(t("Port"), t("Needed only for manual port forwarding."), numbers(port, t("Automatic"), 0, 6881, 51413), port) { options.change("torrent_port" to it) }
        }
        TorrentProxy(options, settings, proxy)
    }
}

@Composable
private fun TorrentProxy(options: Options, settings: JSONObject, proxy: String?) {
    var isOpen by rememberSaveable { mutableStateOf(false) }
    OpenRow(t("SOCKS5 proxy"), proxy?.let(::shown) ?: t("None"), t("Torrents connect only through this proxy.")) { isOpen = true }
    if (!isOpen) return
    var address by remember { mutableStateOf(proxy.orEmpty()) }
    var user by remember { mutableStateOf(settings.getString("torrent_proxy_user")) }
    var password by remember { mutableStateOf(settings.getString("torrent_proxy_password")) }
    val typed = address.trim().substringAfter("://").trimEnd('/')
    fun set(address: String?, user: String, password: String) = options.change("torrent_proxy" to address, "torrent_proxy_user" to user, "torrent_proxy_password" to password)
    FormDialog(
        t("SOCKS5 proxy"), { isOpen = false }, isHostAndPort(typed),
        remove = proxy?.let { { set(null, "", "") } }, save = { set(typed, user.trim(), password) },
    ) {
        Field(t("Proxy address"), address, "127.0.0.1:1080", t("Enter the proxy as host and port, such as 127.0.0.1:1080.").takeIf { typed.isNotEmpty() && !isHostAndPort(typed) }) { address = it }
        Field(t("User name"), user) { user = it }
        Field(t("Password"), password, isSecret = true) { password = it }
    }
}
