package app.qldm

import android.app.Application
import android.media.MediaScannerConnection
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

class App : Application() {
    val scope: CoroutineScope = MainScope()

    lateinit var prefs: Prefs
        private set

    lateinit var network: Network
        private set

    private val list = MutableStateFlow<List<Item>?>(null)

    /** The downloads, the newest first. Null until the queue has started. */
    val items: StateFlow<List<Item>?> = list

    /** Why the queue could not start */
    var problem by mutableStateOf<String?>(null)
        private set

    /** The web page whose videos are shown */
    var page by mutableStateOf<String?>(null)

    /** The torrent whose files are shown */
    var files by mutableStateOf<Long?>(null)

    /** The links that are shown for a selection */
    var several by mutableStateOf<Several?>(null)

    /** The device that wants to control the downloads */
    var visitor by mutableStateOf<JSONObject?>(null)
        private set

    /** The other device whose downloads are shown instead of those of this one */
    var remote by mutableStateOf<Remote?>(null)

    /** Increases each time a known device is opened, also if it is the one that is already shown. */
    var opened by mutableIntStateOf(0)
        private set

    /** The address of a device to connect with, from a link of its page */
    var invited by mutableStateOf<String?>(null)

    /** Why other devices cannot connect */
    var remoteProblem by mutableStateOf<String?>(null)
        private set

    /** The new version, if there is one */
    var newer by mutableStateOf<JSONObject?>(null)
        private set

    private var hasStarted = false

    override fun onCreate() {
        super.onCreate()
        prefs = Prefs(this)
        Words.choose(assets, prefs.language)
        network = Network(this)
        Notes.prepare(this)
        start()
    }

    /** Starts the queue. Older versions of Android need the permission for the folder first. */
    fun start() {
        if (hasStarted || !mayWrite(this)) return
        hasStarted = true
        Places.look(this)
        Thread({
            val error = Core.start(this, filesDir.resolve("queue").path, Places.own, applicationInfo.nativeLibraryDir)
            if (error.isEmpty()) {
                network.watch()
                follow()
            } else {
                problem = error
            }
        }, "changes").start()
    }

    /** Waits for changes of the list for as long as the app runs. */
    private fun follow() {
        var revision = 0L
        val known = HashMap<Long, Item>()
        while (true) {
            val changes = try {
                Core.ask("changes", json("since" to revision, "wait_ms" to 30_000, "progress" to true)) as JSONObject
            } catch (e: Core.Problem) {
                problem = e.message
                return
            }
            val isFirst = revision == 0L
            revision = changes.getLong("revision")
            if (changes.getBoolean("all")) known.clear()
            changes.getJSONArray("removed").let { removed -> repeat(removed.length()) { known.remove(removed.getLong(it)) } }
            for (item in changes.getJSONArray("items").objects().map(Item::of)) {
                val before = known.put(item.id, item)
                if (!isFirst) ended(before, item)
            }
            changes.optJSONObject("status")?.let {
                visitor = it.optJSONObject("visitor")
                remoteProblem = it.text("remote_error")
                newer = it.optJSONObject("release")?.optJSONObject("newer")
            }
            if (changes.getBoolean("more")) continue
            if (isFirst) Plan.take(this, Core.ask("settings") as JSONObject)
            val all = known.values.sortedByDescending { it.id }
            list.value = all
            Keeper.update(this, all)
        }
    }

    private fun ended(before: Item?, item: Item) {
        if (item.state == before?.state) return
        when (item.state) {
            State.Done -> {
                // Shows the file in the gallery and in other apps.
                item.file?.let { file -> MediaScannerConnection.scanFile(this, File(file).walk().filter { it.isFile }.take(2000).map { it.path }.toList().toTypedArray(), null, null) }
                if (before != null) Notes.ended(this, item)
            }
            State.Failed -> Notes.ended(this, item)
            else -> {}
        }
    }

    /** Runs a request for the interface. Problems are shown as a message. */
    fun act(failed: (String) -> Unit = { Messages.show(it) }, what: suspend () -> Unit) {
        scope.launch {
            try {
                what()
            } catch (e: Core.Problem) {
                failed(trouble(e.message))
            }
        }
    }

    /** The same for requests to another device */
    fun reach(what: suspend () -> Unit) = act {
        try {
            what()
        } catch (e: IOException) {
            Messages.show(why(e))
        }
    }

    /** Saves another device, in place of an older entry with its address. */
    fun keep(device: Remote) {
        val all = prefs.remotes
        val old = all.find { it.address == device.address }
        val new = device.copy(ownName = device.ownName ?: old?.ownName)
        prefs.remotes = if (old == null) all + new else all.map { if (it == old) new else it }
        if (remote?.address == new.address) remote = new
    }

    /** Shows the downloads of another device that is already connected. */
    fun opens(address: String): Boolean {
        remote = prefs.remotes.find { it.address == address } ?: return false
        opened++
        return true
    }

    /** Opens a device from a link. A page can contain any address, so a new one is only filled in. */
    fun invite(text: String) {
        val address = Remote.addressOf(text) ?: return Messages.show(t("No links found."))
        if (!opens(address)) invited = address
    }

    suspend fun started() {
        items.first { it != null }
    }

    suspend fun chooseLanguage(code: String?) {
        prefs.language = code
        withContext(Dispatchers.Default) { Words.choose(assets, code) }
        Notes.prepare(this)
    }
}

/** Short messages at the bottom of the screen */
object Messages {
    val shown = MutableStateFlow<String?>(null)

    fun show(text: String) {
        shown.value = text
    }
}
