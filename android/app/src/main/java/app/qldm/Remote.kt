package app.qldm

import java.io.IOException
import java.net.HttpURLConnection
import java.net.Proxy
import java.net.URL
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

/**
 * QLDM on another device, which this app controls. The requests are those of the page that QLDM offers to browsers
 * (crates/daemon/src/web.rs). `key` is what this device received for the PIN, `name` is what the other device calls itself,
 * and `ownName` was entered in this app. `partner` is its number among the devices for cooperative downloads, see `App.meet`.
 */
data class Remote(val address: String, val key: String, val name: String? = null, val ownName: String? = null, val partner: Long? = null) {
    val host get() = address.substringAfter("://")
    val title get() = ownName ?: name ?: host

    /** The device has answered, but not with what was asked. */
    class Refused(val status: Int, message: String) : IOException(message)

    suspend fun ask(what: String, order: JSONObject? = null, seconds: Int = 15): JSONObject = withContext(Dispatchers.IO) {
        // Without a proxy or another address to go on to, the key only reaches this device.
        val line = URL("$address/api/$what").openConnection(Proxy.NO_PROXY) as HttpURLConnection
        try {
            line.instanceFollowRedirects = false
            line.connectTimeout = 5_000
            line.readTimeout = seconds * 1000
            line.setRequestProperty("User-Agent", "QLDM (Android)")
            line.setRequestProperty("Authorization", "Bearer $key")
            if (order != null) {
                line.doOutput = true
                line.outputStream.use { it.write(order.toString().toByteArray()) }
            }
            val status = line.responseCode
            val answer = (if (status < 400) line.inputStream else line.errorStream)?.use { from ->
                java.io.ByteArrayOutputStream().also { copyUpTo(LARGEST, from, it) }.toString("UTF-8")
            }
            val json = JSONObject(answer.orEmpty())
            if (status != 200) throw Refused(status, json.optString("error"))
            json
        } catch (e: JSONException) {
            throw IOException(e)
        } finally {
            line.disconnect()
        }
    }

    suspend fun items(): Listed {
        val answer = ask("list")
        return Listed(answer.getJSONArray("items").objects().map { RemoteItem.of(it, this) }, answer.getLong("speed"), answer.getLong("limit"), answer.text("name"))
    }

    fun saved() = json("address" to address, "key" to key, "name" to name, "own_name" to ownName, "partner" to partner)

    companion object {
        private const val LARGEST = 8L shl 20
        private const val PORT = 8130

        /** The address in the form http://host:port, or null if the text is none. */
        fun addressOf(text: String): String? {
            val (host, port) = Regex("""(?i)(?:http://)?([a-z0-9](?:[a-z0-9.-]*[a-z0-9])?)(?::(\d{1,5}))?/?""").matchEntire(text.trim())?.destructured ?: return null
            val number = port.ifEmpty { "$PORT" }.toInt()
            return "http://${host.lowercase()}:$number".takeIf { number in 1..65535 }
        }

        fun read(saved: String): List<Remote> = try {
            JSONArray(saved).objects().map { Remote(it.getString("address"), it.getString("key"), it.text("name"), it.text("own_name"), it.number("partner")) }
        } catch (_: JSONException) {
            emptyList()
        }
    }
}

/** What another device answers. `limit` is its speed limit, and `name` is unknown before version 0.8.0. */
class Listed(val items: List<RemoteItem>, val speed: Long, val limit: Long, val name: String?)

/** A download of another device, with the addresses to play and to save its file */
class RemoteItem(val item: Item, val play: String?, val save: String?) {
    companion object {
        fun of(json: JSONObject, device: Remote): RemoteItem {
            // Only files of this device
            fun address(name: String) = json.text(name)?.takeIf { it.startsWith("/play/") }?.let { device.address + it }
            val item = Item(
                id = json.getLong("id"),
                url = "http://${json.optString("host")}/",
                name = json.getString("name"),
                dir = "",
                file = null,
                state = State.valueOf(json.getString("state").replaceFirstChar(Char::uppercase)),
                error = json.text("error"),
                total = json.number("total"),
                done = json.getLong("done"),
                speed = json.getLong("speed"),
                connections = 0,
                rateLimit = 0,
                finishedAt = json.number("at"),
                retryAt = null,
                resumable = null,
                asks = false,
                moving = false,
                queue = 0,
                priority = 0,
                position = 0,
                category = null,
                addedAt = 0,
                server = null,
                isPlain = false,
                torrent = null,
                step = json.text("step"),
                contentType = null,
                list = json.optJSONObject("list")?.let(InList::of),
            )
            return RemoteItem(item, address("play"), address("get"))
        }
    }
}
