package app.qldm

import android.content.Intent
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

/** The speed limits to choose from, and the one that is set */
fun limits(now: Long): List<Pair<Long, String>> {
    val usual = listOf(256L shl 10, 512L shl 10, 1L shl 20, 2L shl 20, 5L shl 20, 10L shl 20)
    return listOf(0L to t("No limit")) + (usual + now).filter { it > 0 }.distinct().sorted().map { it to speed(it) }
}

/** Numbers to choose from with the one that is set. `zero` is the name of 0. */
fun numbers(now: Long, zero: String, vararg usual: Long): List<Pair<Long, String>> =
    (usual.toList() + now).distinct().sorted().map { it to if (it == 0L) zero else it.toString() }

private enum class Section(val icon: String) {
    General("settings"), Confirmation("ok"), Storage("folder"), Statistics("chart"), Network("link"), Torrents("share"), Devices("server"), Appearance("look"), Notifications("bell"), About("info");

    val title
        get() = when (this) {
            General -> t("General")
            Confirmation -> t("Confirmation")
            Storage -> t("Storage")
            Statistics -> t("Statistics")
            Network -> t("Network")
            Torrents -> t("Torrents")
            Devices -> t("Other devices")
            Appearance -> t("Appearance")
            Notifications -> t("Notifications")
            About -> t("About")
        }

    val about
        get() = when (this) {
            Network -> t("Speed, connections, proxy and rules for sites.")
            Torrents -> t("Seeding and connections.")
            Devices -> t("Control from other devices")
            About -> t("Version, updates, licenses and support.")
            else -> null
        }
}

@Composable
fun SettingsScreen(app: App, below: PaddingValues) {
    var section by rememberSaveable { mutableStateOf<Section?>(null) }
    val options = options(app)
    BackHandler(section != null) { section = null }
    remember { Places.look(app) }
    key(section) {
        val shown = section
        val header: @Composable ColumnScope.() -> Unit = { if (shown == null) TitleBar(t("Settings")) else BackBar(shown.title) { section = null } }
        Screen(below, header) { space ->
            val settings = options.all ?: return@Screen
            Column(Modifier.verticalScroll(rememberScrollState()).padding(space).padding(bottom = 24.dp)) {
                when (shown) {
                    null -> {
                        Gap()
                        app.newer?.let {
                            Group(null) { VersionRow(it) }
                            Gap()
                        }
                        Group(null) { Section.entries.forEach { SectionRow(it) { section = it } } }
                    }
                    Section.General -> GeneralPage(app, options, settings)
                    Section.Confirmation -> ConfirmationPage(options, settings)
                    Section.Storage -> StoragePage(app, options, settings)
                    Section.Statistics -> StatisticsPage(app)
                    Section.Network -> NetworkPage(app, options, settings)
                    Section.Torrents -> TorrentsPage(app, options, settings)
                    Section.Devices -> DevicesPage(app, options, settings)
                    Section.Appearance -> AppearancePage(app)
                    Section.Notifications -> NotificationsPage()
                    Section.About -> AboutPage(app, options, settings)
                }
            }
        }
    }
}

@Composable
fun BackBar(title: String, back: () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = 6.dp, end = 20.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
        IconButton(back) { Glyph("back", t("Back")) }
        Title(title)
    }
}

@Composable
private fun SectionRow(section: Section, open: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = open).heightIn(min = 62.dp).padding(horizontal = 16.dp, vertical = 10.dp),
        Arrangement.spacedBy(16.dp), Alignment.CenterVertically,
    ) {
        Glyph(section.icon, color = LocalLook.current.key)
        Column(Modifier.weight(1f)) {
            Text(section.title, fontSize = 16.sp)
            section.about?.let { Small(it) }
        }
        Glyph("next", color = LocalLook.current.faint, size = 20)
    }
}

@Composable
private fun AppearancePage(app: App) {
    val prefs = app.prefs
    Gap()
    Group(null) {
        val themes = listOf(
            Theme.System to t("System default"), Theme.Light to t("Light"), Theme.Paper to t("Paper|a warm light theme"),
            Theme.Dark to t("Dark"), Theme.Midnight to t("Midnight|a dark blue theme"), Theme.Black to t("Black"),
        )
        ChoiceRow(t("Theme"), null, themes, prefs.theme) { prefs.theme = it }
        val accents = listOf(
            Accent.Orange to t("Orange"), Accent.Yellow to t("Yellow"), Accent.Red to t("Red"), Accent.Pink to t("Pink"),
            Accent.Violet to t("Violet"), Accent.Blue to t("Blue"), Accent.Teal to t("Teal"), Accent.Green to t("Green"),
        )
        ChoiceRow(t("Accent color"), t("The color of buttons and switches."), accents, prefs.accent) { prefs.accent = it }
        SwitchRow(t("Glass effect"), null, prefs.isGlass) { prefs.isGlass = it }
        if (prefs.isGlass && canBlur) {
            SliderRow(t("Transparency"), t("Lower values make the glass more solid. Above 50 %, text can be hard to read on some backgrounds."), prefs.transparency) {
                prefs.transparency = it
            }
        }
        SwitchRow(t("Compact rows"), t("Shows more downloads at once."), prefs.isCompact) { prefs.isCompact = it }
    }
    Gap()
    Group(null) {
        val languages = listOf<Pair<String?, String>>(null to t("System default")) + Words.ALL.map { it.code to it.name }
        ChoiceRow(t("Language"), t("Translated by machine. Corrections are welcome on GitHub."), languages, prefs.language) { app.act { app.chooseLanguage(it) } }
    }
}

/** Android has its own settings for the kinds of notifications and their sounds. */
@Composable
private fun NotificationsPage() {
    val context = LocalContext.current
    fun open(channel: String?) {
        val intent = if (channel == null) Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS) else Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_CHANNEL_ID, channel)
        context.startActivity(intent.putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName))
    }
    Gap()
    Group(null) {
        Notes.channels().forEach { (id, name) -> OpenRow(name, null) { open(id) } }
        OpenRow(t("System settings"), null) { open(null) }
    }
}

/** A copy of this object with other values */
fun JSONObject.with(vararg fields: Pair<String, Any?>): JSONObject {
    val changed = json(*fields)
    return JSONObject(toString()).also { copy -> changed.keys().forEach { copy.put(it, changed.get(it)) } }
}
