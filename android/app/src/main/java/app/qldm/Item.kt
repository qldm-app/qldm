package app.qldm

import android.net.Uri
import org.json.JSONObject

enum class State { Queued, Running, Paused, Done, Failed }

class Server(val host: String, val software: String?, val isEncrypted: Boolean)

fun hostOf(url: String) = Uri.parse(url).host.orEmpty().removePrefix("www.")

/** What a torrent has in addition to other downloads */
data class Torrent(
    val hash: String,
    /** The list of files is there. */
    val known: Boolean,
    val isFolder: Boolean,
    val isChecking: Boolean,
    /** The connection that it waits for: vpn or adapter */
    val waitsFor: String?,
    /** until_enough, until_stopped or paused */
    val sharing: String?,
    val uploadSpeed: Long,
    val uploaded: Long,
) {
    val isSeeding get() = sharing != null && sharing != "paused"

    companion object {
        fun of(json: JSONObject) = Torrent(
            json.getString("hash"), json.getBoolean("known"), json.getBoolean("folder"), json.getBoolean("checking"), json.text("waits_for"),
            json.text("sharing"), json.getLong("giving"), json.getLong("given"),
        )
    }
}

fun isMagnet(url: String) = url.startsWith("magnet:?", true)

private fun partOf(magnet: String, name: String): String? =
    magnet.substringAfter('?').split('&').firstOrNull { it.substringBefore('=').equals(name, true) }?.substringAfter('=')

/** The info hash of a magnet link, if it is written as 40 digits */
fun hashOf(magnet: String): String? = partOf(magnet, "xt")?.substringAfterLast(':')?.lowercase()?.takeIf { Regex("[0-9a-f]{40}").matches(it) }

/** The name that an address states */
fun nameIn(url: String): String = if (isMagnet(url)) nameInMagnet(url) else Uri.parse(url).pathSegments.lastOrNull { it.isNotEmpty() } ?: url

private fun nameInMagnet(magnet: String): String =
    partOf(magnet, "dn")?.let { Uri.decode(it.replace('+', ' ')) }?.trim()?.ifEmpty { null } ?: t("Torrent {}", hashOf(magnet).orEmpty().take(8))

/** A download of the list */
data class Item(
    val id: Long,
    val url: String,
    val name: String,
    val dir: String,
    val file: String?,
    val state: State,
    val error: String?,
    val total: Long?,
    val done: Long,
    val speed: Long,
    val connections: Int,
    val rateLimit: Long,
    val finishedAt: Long?,
    val retryAt: Long?,
    val resumable: Boolean?,
    val asks: Boolean,
    val moving: Boolean,
    val queue: Long,
    val priority: Int,
    val position: Long,
    val category: String?,
    val addedAt: Long,
    val server: Server?,
    /** Not a video or torrent, which have no address of their own that can be changed */
    val isPlain: Boolean,
    val torrent: Torrent?,
    /** What is done with a video: looking, joining or unpacking */
    val step: String?,
    val contentType: String?,
    val list: InList?,
) {
    val kind = if (torrent?.isFolder == true) Kind.Folder else Kind.of(name)

    val isSeeding get() = state == State.Done && torrent?.isSeeding == true

    val isActive get() = state == State.Running || state == State.Queued

    val progress: Float?
        get() = when {
            state == State.Done -> 1f
            total == null || total <= 0 -> null
            else -> (done.toDouble() / total).coerceIn(0.0, 1.0).toFloat()
        }

    val secondsLeft: Double?
        get() = total?.let { it - done }?.takeIf { it > 0 && speed > 0 }?.let { it.toDouble() / speed }

    val host: String
        get() = hostOf(url)

    /** A web page instead of a file */
    val isPage get() = contentType.orEmpty().trimStart().startsWith("text/html", true)

    /** Whether single files can be downloaded from the archive */
    val hasContents get() = isPlain && state != State.Done && url.startsWith("http") && extension(name) in listOf("zip", "cbz", "jar", "apk", "xpi", "whl", "nupkg", "vsix")

    /** The server has asked for a user name and password. */
    val needsPassword get() = error.orEmpty().contains("http 401", true)

    companion object {
        fun of(json: JSONObject): Item {
            val url = json.getString("url")
            val file = json.text("file")
            return Item(
                id = json.getLong("id"),
                url = url,
                name = nameOf(json, url, file),
                dir = json.optJSONObject("to")?.text("dir") ?: json.getString("dir"),
                file = file,
                state = State.valueOf(json.getString("state").replaceFirstChar(Char::uppercase)),
                error = json.text("error"),
                total = json.number("total"),
                done = json.getLong("done"),
                speed = json.getLong("speed"),
                connections = json.getInt("connections"),
                rateLimit = json.getLong("rate_limit"),
                finishedAt = json.number("finished_at"),
                retryAt = json.number("retry_at"),
                resumable = if (json.isNull("resumable")) null else json.getBoolean("resumable"),
                asks = json.optBoolean("asks"),
                moving = json.optBoolean("moving"),
                queue = json.optLong("queue"),
                priority = json.getInt("priority"),
                position = json.getLong("position"),
                category = json.text("category"),
                addedAt = json.getLong("added_at"),
                server = json.optJSONObject("server")?.let { Server(it.getString("host"), it.text("software"), it.optBoolean("encrypted")) },
                step = json.text("step"),
                contentType = json.text("content_type"),
                torrent = json.optJSONObject("torrent")?.let(Torrent::of),
                list = json.optJSONObject("list")?.let(InList::of),
                isPlain = json.isNull("video") && json.isNull("torrent"),
            )
        }

        private fun nameOf(json: JSONObject, url: String, file: String?): String {
            val own = file?.substringAfterLast('/')
            val chosen = json.optJSONObject("to")?.text("name")
            if (chosen != null) {
                val end = own?.let(::extension).orEmpty()
                return if (end.isEmpty() || extension(chosen) == end) chosen else "$chosen.$end"
            }
            if (own != null) return own
            val video = json.optJSONObject("video")
            json.text("title")?.let { title -> if (video != null) return "$title.${video.optString("ext").ifEmpty { "mp4" }}" else if (!json.isNull("torrent")) return title }
            return nameIn(url)
        }
    }
}

fun extension(name: String): String {
    val end = name.substringAfterLast('.', "").lowercase()
    val isPlain = end.length in 1..8 && end.all { it in 'a'..'z' || it in '0'..'9' }
    return if (isPlain && name.length > end.length + 1) end else ""
}

enum class Kind(val icon: String, val colour: Int, extensions: String) {
    Video("film", 0, "mp4 mkv webm avi mov wmv m4v mpg mpeg flv ts"),
    Music("note", 2, "mp3 flac wav ogg opus m4a aac wma"),
    Picture("picture", 1, "jpg jpeg png gif webp svg bmp tif tiff heic avif psd"),
    Document("doc", 4, "pdf doc docx xls xlsx ppt pptx odt ods odp txt rtf epub csv md"),
    Program("prog", 5, "exe msi msix appx apk dmg pkg deb rpm appimage"),
    Archive("zip", 3, "zip 7z rar gz tgz xz bz2 zst tar cab"),
    Disc("disc", 3, "iso img"),
    Folder("folder", 3, ""),
    Other("file", 6, "");

    private val extensions = extensions.split(' ').toSet()

    companion object {
        fun of(name: String) = extension(name).let { end -> entries.firstOrNull { end.isNotEmpty() && end in it.extensions } ?: Other }
    }
}
