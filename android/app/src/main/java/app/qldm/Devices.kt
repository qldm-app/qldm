package app.qldm

import android.content.ClipData
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import java.net.Inet4Address
import java.net.NetworkInterface
import java.net.SocketException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** The address of this device in the local network. That of mobile data can also be private, but nobody else reaches it. */
private fun ownAddress(): String? = try {
    NetworkInterface.getNetworkInterfaces()?.toList().orEmpty()
        .filter { it.isUp && Regex("(wlan|swlan|ap|eth|rndis|usb|bt-pan)\\S*").matches(it.name) }
        .flatMap { it.inetAddresses.toList() }
        .firstOrNull { it is Inet4Address && it.isSiteLocalAddress }?.hostAddress
} catch (_: SocketException) {
    null
}

/** Control from other devices */
@Composable
fun DevicesPage(app: App, options: Options, settings: JSONObject) {
    val look = LocalLook.current
    val waits by app.network.waitsFor.collectAsStateWithLifecycle()
    val isOn = settings.getBoolean("remote")
    val port = settings.getLong("remote_port")
    var address by remember { mutableStateOf<String?>(null) }
    var devices by remember { mutableStateOf(emptyList<JSONObject>()) }
    var round by remember { mutableIntStateOf(0) }
    LaunchedEffect(isOn, waits, round) {
        while (isOn) {
            address = withContext(Dispatchers.IO) { ownAddress() }
            try {
                devices = Core.list("devices").objects()
            } catch (_: Core.Problem) {
                // The list stays as it is.
            }
            delay(2000)
        }
    }
    var isConnecting by rememberSaveable { mutableStateOf(false) }
    Gap()
    Group(null) {
        OpenRow(t("Control another device"), null, t("Shows and adds the downloads of QLDM on a computer, phone or tablet in the same network.")) { isConnecting = true }
        for (device in app.prefs.remotes) {
            key(device.address) {
                DeviceRow(device.title, device.host.takeIf { it != device.title }, t("Remove"), { app.keep(device.copy(ownName = it)) }) {
                    app.prefs.remotes -= device
                    if (app.remote?.address == device.address) app.remote = null
                }
            }
        }
    }
    if (isConnecting) ConnectDialog(app) { isConnecting = false }
    Gap()
    Group(null) {
        SwitchRow(
            t("Control from other devices"), t("Phones, tablets and computers in the same network can add, control and play downloads in the browser."), isOn,
        ) { options.change("remote" to it) }
        if (!isOn) return@Group
        app.remoteProblem?.let { Small(t("Other devices cannot connect: {why}.", "why" to shown(it)), Modifier.padding(16.dp, 10.dp), look.bad) }
        val link = address?.let { "http://$it:$port" } ?: return@Group Small(t("Not connected to a local network."), Modifier.padding(16.dp, 10.dp), look.warn)
        Column(Modifier.fillMaxWidth().padding(16.dp), Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
            Small(t("Open this address in the browser of the other device:"))
            Text(link, color = look.key, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
            Code(link)
            Small(t("Select Connect there, and enter the PIN that QLDM then shows here."))
            TextButton({
                clipboard(app).setPrimaryClip(ClipData.newPlainText("QLDM", link))
                Messages.show(t("Link copied."))
            }) { Text(t("Copy link"), color = look.key) }
            Small(t("Works while QLDM is open or downloading."))
            Small(t("The connection is not encrypted. Use it only in networks that you trust."))
        }
    }
    if (!isOn) return
    Group(t("Connected devices")) {
        if (devices.isEmpty()) Small(t("No devices are connected."), Modifier.padding(16.dp))
        fun tell(what: String, order: JSONObject) = app.act {
            Core.tell(what, order)
            round++
        }
        for (device in devices) {
            val id = device.getLong("id")
            key(id) {
                DeviceRow(device.getString("name"), t("Last used: {}", whenAt(device.getLong("seen_at"))), t("Disconnect"), { tell("rename_device", json("id" to id, "name" to it)) }) {
                    tell("disconnect", json("id" to id))
                }
            }
        }
        if (devices.size > 1) OpenRow(t("Disconnect all"), null, t("Each device needs a new PIN to connect again.")) { tell("disconnect", json()) }
    }
    Group(t("Connection")) {
        ChoiceRow(t("Port"), t("Change it if another program uses it."), numbers(port, "", 8130, 8080, 9000), port) { options.change("remote_port" to it) }
    }
}

/** A device with buttons to rename and to remove it */
@Composable
private fun DeviceRow(name: String, about: String?, label: String, rename: (String) -> Unit, remove: () -> Unit) {
    var isRenaming by rememberSaveable { mutableStateOf(false) }
    ActionsRow(shown(name.ifEmpty { t("Unknown device") }), about) {
        IconButton({ isRenaming = true }) { Glyph("edit", t("Rename")) }
        IconButton(remove) { Glyph("close", label) }
    }
    if (isRenaming) NameDialog(t("Rename"), t("Name"), name, { isRenaming = false }, rename)
}

/** The QR code of a text, black on white in every theme, because some cameras cannot read others */
@Composable
private fun Code(text: String) {
    val rows = remember(text) { Core.code(text).split('\n') }
    val name = t("QR code")
    Canvas(Modifier.widthIn(max = 200.dp).fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(10.dp)).semantics { contentDescription = name }) {
        drawRect(Color.White)
        // The standard requires a margin of four modules.
        val module = size.width / (rows.size + 8)
        rows.forEachIndexed { y, row ->
            row.forEachIndexed { x, dark -> if (dark == '1') drawRect(Color.Black, Offset((x + 4) * module, (y + 4) * module), Size(module + 0.5f, module + 0.5f)) }
        }
    }
}

/** The PIN for a device that wants to connect */
@Composable
fun VisitorDialog(app: App, visitor: JSONObject) {
    val id = visitor.getLong("id")
    var left by remember(id) { mutableStateOf(visitor.getLong("until") - System.currentTimeMillis() / 1000) }
    var isHidden by remember(id) { mutableStateOf(false) }
    LaunchedEffect(id) {
        while (left > 0) {
            delay(1000)
            left = visitor.getLong("until") - System.currentTimeMillis() / 1000
        }
    }
    if (isHidden || left <= 0) return
    val reject = {
        app.act { Core.tell("reject", json("id" to id)) }
        isHidden = true
    }
    InfoDialog(t("A device wants to connect"), { isHidden = true }, t("Reject"), reject) {
        Small(list(shown(visitor.getString("name").ifEmpty { t("Unknown device") }), visitor.getString("address")))
        Text(t("Enter this PIN on the device:"))
        Text(visitor.getString("pin").chunked(3).joinToString(" "), fontSize = 40.sp, lineHeight = 48.sp, fontWeight = FontWeight.SemiBold)
        Small(t("Valid for {left}", "left" to "%d:%02d".format(java.util.Locale.ROOT, left / 60, left % 60)))
        Small(t("If this is not your device, reject the request and do not tell anyone the PIN."))
    }
}
