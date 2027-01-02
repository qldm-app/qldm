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
fun ownAddress(): String? = try {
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
    LaunchedEffect(isOn, waits) {
        while (isOn) {
            address = withContext(Dispatchers.IO) { ownAddress() }
            delay(2000)
        }
    }
    var isConnecting by rememberSaveable { mutableStateOf(false) }
    Gap()
    Group(null) {
        OpenRow(t("Control another device"), null, t("Shows and adds the downloads of QLDM on a computer, phone or tablet in the same network.")) { isConnecting = true }
    }
    if (isConnecting) ConnectDialog(app) { isConnecting = false }
    KnownDevices(app)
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
    Group(t("Connection")) {
        ChoiceRow(t("Port"), t("Change it if another program uses it."), numbers(port, "", 8130, 8080, 9000), port) { options.change("remote_port" to it) }
    }
}

/** Another device: one that this app controls, one that can control this device, one for cooperative downloads, or all of it */
private class Known(val remote: Remote?, val device: JSONObject?, val partner: JSONObject?) {
    val name = remote?.title ?: (device ?: partner)?.getString("name").orEmpty()
    val key = listOf(remote?.address, device?.getLong("id"), partner?.getLong("id"))

    fun about() = list(
        remote?.host?.takeIf { it != name },
        remote?.let { t("Controlled from this device") },
        device?.let { t("Can control this device") },
        partner?.let { t("Cooperative download") },
        if (partner?.getBoolean("online") == true) t("Connected") else (device ?: partner)?.let { t("Last used: {}", whenAt(it.getLong("seen_at"))) },
    )

    fun remove(app: App) {
        if (remote != null) {
            app.prefs.remotes = app.prefs.remotes.filter { it.address != remote.address }
            if (app.remote?.address == remote.address) app.remote = null
        }
        // The service ends the access of a device that it forgets.
        if (partner != null) app.act { Core.tell("forget_partner", json("id" to partner.getLong("id"))) }
        else if (device != null) app.act { Core.tell("disconnect", json("id" to device.getLong("id"))) }
    }

    fun rename(app: App, name: String) {
        remote?.let { app.keep(it.copy(ownName = name)) }
        if (partner != null) app.act { Core.tell("rename_partner", json("id" to partner.getLong("id"), "name" to name)) }
        else if (device != null) app.act { Core.tell("rename_device", json("id" to device.getLong("id"), "name" to name)) }
    }
}

/** Each known device once */
@Composable
private fun KnownDevices(app: App) {
    var devices by remember { mutableStateOf(emptyList<JSONObject>()) }
    var partners by remember { mutableStateOf(emptyList<JSONObject>()) }
    var round by remember { mutableIntStateOf(0) }
    LaunchedEffect(round) {
        while (true) {
            try {
                devices = Core.list("devices").objects()
                partners = Core.list("partners").objects()
            } catch (_: Core.Problem) {
                // The list stays as it is.
            }
            delay(1000)
        }
    }
    val remotes = app.prefs.remotes
    val known = partners.map { p -> Known(remotes.find { it.partner == p.getLong("id") }, devices.find { it.getLong("id") == p.number("device") }, p) }
    val all = known + remotes.filter { r -> known.none { it.remote == r } }.map { Known(it, null, null) } +
        devices.filter { d -> known.none { it.device == d } }.map { Known(null, it, null) }
    Group(t("Known devices")) {
        if (all.isEmpty()) Small(t("No devices are connected."), Modifier.padding(16.dp))
        for (one in all) key(one.key) {
            var isRenaming by rememberSaveable { mutableStateOf(false) }
            ActionsRow(shown(one.name.ifEmpty { t("Unknown device") }), one.about()) {
                IconButton({ isRenaming = true }) { Glyph("edit", t("Rename")) }
                IconButton({
                    one.remove(app)
                    round++
                }) { Glyph("close", t("Remove")) }
            }
            if (isRenaming) NameDialog(t("Rename"), t("Name"), one.name, { isRenaming = false }) {
                one.rename(app, it)
                round++
            }
        }
    }
}

/** The QR code of a text, black on white in every theme, because some cameras cannot read others */
@Composable
fun Code(text: String) {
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
