package app.qldm

import android.content.ClipData
import android.content.pm.PackageManager
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** The download of another device with which this one helps. Its parts are passed on and not saved here. */
data class Help(val id: Long, val name: String, val address: String, val isActive: Boolean, val problem: String?, val done: Long, val speed: Long, val isMobile: Boolean) {
    companion object {
        fun isInvitation(text: String) = text.startsWith("qldm://") && "/help/" in text

        /** The name of the other device in the network */
        fun hostOf(link: String) = link.substringAfter("://").substringBefore('/').substringBeforeLast(':')

        /** [before] has the bytes that were passed on a second ago. */
        fun of(json: JSONObject, before: Map<Long, Long>): Help {
            val (id, done, state) = Triple(json.getLong("id"), json.getLong("done"), json.get("state"))
            val isActive = state == "connecting" || state == "active"
            return Help(
                id, json.getString("name"), hostOf(json.getString("address")), isActive,
                (state as? JSONObject)?.text("failed"), done, if (isActive) done - (before[id] ?: done) else 0, json.getBoolean("mobile"),
            )
        }
    }
}

/** Asks before this device helps, because a link can come from any page. Only known devices tell the [name] of the file. */
@Composable
fun HelpDialog(app: App, link: String, host: String, name: String?, close: () -> Unit) {
    var isMobile by remember { mutableStateOf(false) }
    val hasMobile = remember { app.packageManager.hasSystemFeature(PackageManager.FEATURE_TELEPHONY) }
    FormDialog(t("Help with a download?"), close, true, save = { app.help(link, isMobile) }, label = t("Start"), isMain = true) {
        name?.let { Text(shown(it), fontWeight = FontWeight.SemiBold) }
        Text(t("This device loads parts of a file for {} and passes them on. It saves nothing.", shown(host)))
        if (hasMobile) {
            SwitchRow(t("Use mobile data"), t("Loads the parts over mobile data and passes them on over Wi-Fi"), isMobile) { isMobile = it }
        }
        Small(t("The parts count towards the data usage of this device. Only help devices that you know."))
    }
}

/** Invites other devices to load parts of a download, and shows those that help. */
@Composable
fun CrewDialog(app: App, item: Item, color: Color, settings: JSONObject?, turnOn: () -> Unit, close: () -> Unit) {
    val look = LocalLook.current
    val isOn = settings?.optBoolean("remote") == true
    val isRunning = item.state == State.Running
    val refused = when {
        !item.isPlain -> t("Videos and torrents cannot be downloaded together with other devices yet.")
        item.resumable == false -> t("The server does not support partial downloads.")
        else -> null
    }
    var invitation by remember { mutableStateOf<String?>(null) }
    var problem by remember { mutableStateOf<String?>(null) }
    var known by remember { mutableStateOf(emptyList<JSONObject>()) }
    var helpers by remember { mutableStateOf(emptyList<Helper>()) }
    var adds by remember { mutableStateOf(false) }
    val others = look.colours.filter { it != color }
    var invited by remember { mutableStateOf(emptySet<Long>()) }
    val address by produceState<String?>(null) { value = withContext(Dispatchers.IO) { ownAddress() } }
    val isOpen = refused == null && isOn && isRunning
    LaunchedEffect(isOpen) {
        while (isOpen) {
            try {
                val now = Core.get("cooperate", json("id" to item.id, "on" to true))
                invitation = now.text("invitation")
                helpers = Helper.all(now, others)
                known = Core.list("partners").objects()
                problem = null
            } catch (e: Core.Problem) {
                problem = e.message
            }
            delay(1000)
        }
    }
    InfoDialog(t("Cooperative download"), close) {
        Small(t("Other devices load parts of the file. Only this device saves it."))
        when {
            item.state == State.Done -> return@InfoDialog Text(t("Download completed"))
            refused != null -> return@InfoDialog Text(refused)
            !isRunning -> {
                Text(t("The download is not active."))
                return@InfoDialog MainButton(t("Resume")) { app.act { Core.tell("resume", json("ids" to listOf(item.id))) } }
            }
            !isOn -> {
                Text(t("Other devices can only connect if Control from other devices is turned on."))
                return@InfoDialog MainButton(t("Turn on"), act = turnOn)
            }
            problem != null -> return@InfoDialog Text(shown(problem.orEmpty()), color = look.bad)
        }
        // Each device once: this one, the known ones, and those that have loaded something before they were removed
        val loaded = maxOf(item.done, 1)
        val own = (item.done - helpers.sumOf { it.done }).coerceAtLeast(0)
        DeviceRow(color, t("This device"), speed((item.speed - helpers.sumOf { it.speed }).coerceAtLeast(0)), own, loaded)
        for (partner in known) {
            val id = partner.getLong("id")
            val name = shown(partner.getString("name").ifEmpty { t("Unknown device") })
            val helper = helpers.find { it.partner == id }
            val isHelping = partner.getJSONArray("helps").let { all -> (0 until all.length()).any { all.getLong(it) == item.id } }
            val isOnline = partner.getBoolean("online")
            val state = when {
                isHelping -> helper?.doing() ?: t("Connecting…")
                id in invited -> if (isOnline) t("Invited") else t("Invited. Open QLDM there.")
                isOnline -> t("Connected")
                else -> t("Not connected")
            }
            val shade = helper?.color.takeIf { isHelping || (helper?.done ?: 0) > 0 }
            DeviceRow(shade, name, state, helper?.done ?: 0, loaded, isDim = !isHelping && !isOnline) {
                if (!isHelping && id !in invited) TextButton({
                    app.act { Core.tell("invite", json("id" to item.id, "partners" to listOf(id))) }
                    invited = invited + id
                }) { Text(t("Invite"), color = look.key) }
                IconButton({
                    app.act { Core.tell("forget_partner", json("id" to id)) }
                    known = known.filter { it != partner }
                }) { Glyph("close", t("Remove"), size = 20) }
            }
        }
        for (helper in helpers) if (helper.done > 0 && known.none { it.getLong("id") == helper.partner }) {
            DeviceRow(helper.color, helper.name, helper.doing(), helper.done, loaded, isDim = true)
        }
        val link = address?.let { host -> invitation?.let { "qldm://$host:${settings?.getLong("remote_port")}$it" } }
        when {
            address == null -> Text(t("Not connected to a local network."), color = look.warn)
            link == null -> {}
            known.isNotEmpty() && !adds -> TextButton({ adds = true }) { Text(t("Add new device"), color = look.key) }
            else -> {
                Code(link)
                Small(t("Scan the code with the QLDM app."))
                Small(t("Copy the link, and paste it into QLDM on the other computer."))
                TextButton({
                    clipboard(app).setPrimaryClip(ClipData.newPlainText("QLDM", link))
                    Messages.show(t("Link copied."))
                }) { Text(t("Copy link"), color = look.key) }
            }
        }
        TextButton({
            app.act { Core.tell("cooperate", json("id" to item.id, "on" to false)) }
            close()
        }) { Text(t("End cooperative download"), color = look.bad) }
    }
}

/** A device that helps, and its color in the bar. [problem] is why it cannot. */
class Helper(
    val name: String, val partner: Long?, val color: Color, val done: Long, val speed: Long, val isGone: Boolean, private val noGain: Boolean,
    private val connections: Long, private val isNew: Boolean, private val problem: String?,
) {
    /** A device that did not load anything is not of interest, unless it is about to. */
    val isShown = done > 0 || !isGone && problem == null

    fun doing() = when {
        isGone -> t("Not connected")
        problem != null -> t("Cannot help: {}", shown(problem))
        isNew -> t("Connecting…")
        noGain -> list(speed(speed), t("adds no extra speed in this network"))
        speed > 0 || connections > 0 -> speed(speed)
        else -> t("Not connected")
    }

    companion object {
        /** The parts of a file refer to the positions in this list. */
        fun all(cooperation: JSONObject, colors: List<Color>) = cooperation.getJSONArray("helpers").objects().mapIndexed { i, it ->
            val standing = it.get("standing")
            Helper(
                shown(it.getString("name").ifEmpty { t("Unknown device") }), it.number("partner"), colors[i % colors.size], it.getLong("done"), it.getLong("speed"),
                it.getBoolean("is_gone"), it.getBoolean("no_gain"), it.getLong("connections"), standing == "new", (standing as? JSONObject)?.text("bad"),
            )
        }
    }
}

/** One device of a cooperative download, with its share of the [loaded] bytes */
@Composable
fun DeviceRow(color: Color?, name: String, state: String, done: Long, loaded: Long, isDim: Boolean = false, buttons: @Composable RowScope.() -> Unit = {}) {
    val look = LocalLook.current
    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
        Box(Modifier.size(10.dp).then(if (color != null) Modifier.background(color, CircleShape) else Modifier.border(1.dp, look.dim, CircleShape)))
        Column(Modifier.weight(1f)) {
            Text(name, color = if (isDim) look.dim else look.ink, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Small(list(state, if (done > 0) "${done * 100 / loaded} %" else null, if (done > 0) size(done) else null))
        }
        buttons()
    }
}

@Composable
fun HelpRows(app: App) {
    Column(Modifier.padding(horizontal = 12.dp, vertical = 4.dp), Arrangement.spacedBy(8.dp)) {
        for (help in app.helps) {
            Group(null) {
                val name = shown(help.name.ifEmpty { help.address })
                val about = when {
                    help.problem != null -> shown(help.problem)
                    !help.isActive -> t("Completed. {} loaded.", size(help.done))
                    else -> list(t("{} loaded for {}", size(help.done), help.address), speed(help.speed), if (help.isMobile) t("Mobile data") else null)
                }
                ActionsRow(name, about) {
                    IconButton({ app.stopHelping(help.id) }) { Glyph("close", if (help.isActive) t("Stop") else t("Remove")) }
                }
            }
        }
    }
}
