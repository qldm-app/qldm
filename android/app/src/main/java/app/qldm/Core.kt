package app.qldm

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/** The download queue, written in Rust (crates/android). The requests are described in docs/PROTOCOL.md. */
object Core {
    init {
        System.loadLibrary("qldm")
    }

    @JvmStatic
    external fun start(context: Context, data: String, downloads: String, programs: String): String

    @JvmStatic
    external fun call(request: String): String

    /** Whether the address is that of a page with a video on a known site */
    @JvmStatic
    external fun isVideoPage(url: String): Boolean

    /** The QR code of a text: a line for each row, with 1 for a dark module */
    @JvmStatic
    external fun code(text: String): String

    /** The text of a QR code in a picture with one byte for the brightness of each pixel, or null if there is none */
    @JvmStatic
    external fun scan(picture: ByteArray, width: Int): String?

    /** Each line has the handle of a network, whether it is a VPN, whether it is mobile data, and its interface. */
    @JvmStatic
    external fun setNetworks(networks: String)

    @JvmStatic
    external fun hold(on: Boolean)

    /** Whether known devices can invite this one to help. They reach it through a connection that stays open. */
    @JvmStatic
    external fun listen(on: Boolean)

    class Problem(val code: String, message: String) : Exception(message)

    /** The value of the answer: a [JSONObject], a [JSONArray] or nothing */
    fun ask(method: String, params: Any? = null): Any? {
        val request = JSONObject().put("id", 1).put("method", method)
        if (params != null) request.put("params", params)
        val answer = JSONObject(call(request.toString()).ifEmpty { throw Problem("internal", "QLDM has not started") })
        answer.optJSONObject("error")?.let { throw Problem(it.optString("code"), it.optString("message")) }
        return answer.optJSONObject("ok")?.opt("value")
    }

    suspend fun get(method: String, params: Any? = null): JSONObject =
        withContext(Dispatchers.IO) { ask(method, params) as? JSONObject ?: JSONObject() }

    suspend fun list(method: String, params: Any? = null): JSONArray =
        withContext(Dispatchers.IO) { ask(method, params) as? JSONArray ?: JSONArray() }

    suspend fun tell(method: String, params: Any? = null) {
        withContext(Dispatchers.IO) { ask(method, params) }
    }
}

fun json(vararg fields: Pair<String, Any?>): JSONObject {
    val json = JSONObject()
    for ((name, value) in fields) {
        json.put(name, if (value is Collection<*>) JSONArray(value) else value ?: JSONObject.NULL)
    }
    return json
}

fun JSONArray.objects(): List<JSONObject> = List(length()) { getJSONObject(it) }

/** `optString` returns "null" for a null. */
fun JSONObject.text(name: String): String? = if (isNull(name)) null else getString(name)

fun JSONObject.number(name: String): Long? = if (isNull(name)) null else getLong(name)
