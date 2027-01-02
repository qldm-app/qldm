package app.qldm

import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import org.json.JSONObject

/** The playlist, series or archive that a download belongs to */
data class InList(val url: String, val title: String, val number: Int, val season: Int?) {
    companion object {
        fun of(json: JSONObject) = InList(json.getString("url"), json.getString("title"), json.getInt("number"), json.number("season")?.toInt())
    }
}

/** The downloads of a playlist, which the list shows as one row */
class Group(val title: String, val url: String, val all: List<Item>, val shown: List<Item>) {
    val done = all.count { it.state == State.Done }
    val failed = all.count { it.state == State.Failed }
    val running = all.count { it.state == State.Running }
    val isActive = all.any { it.isActive }
    val isDone = done == all.size
    val speed = all.sumOf { it.speed }

    /** Known once the sizes of all downloads are known */
    val secondsLeft = all.filter { it.state != State.Done }.takeIf { rest -> speed > 0 && rest.all { it.total != null } }
        ?.sumOf { it.total!! - it.done }?.let { it.toDouble() / speed }

    /** Each download counts the same, because the sizes are not known before they start. */
    val progress = all.sumOf { (it.progress ?: 0f).toDouble() }.toFloat() / all.size
}

/** A row of the list of downloads */
sealed class Line(val key: Any) {
    class One(val item: Item, val isInside: Boolean) : Line(item.id)

    class Head(val group: Group, val isOpen: Boolean) : Line("list ${group.url}")

    class Season(val number: Int, url: String) : Line("season $number $url")
}

/** Puts the downloads of a playlist together, in the place of the newest one. */
fun lines(all: List<Item>, fits: (Item) -> Boolean, isOpen: (String) -> Boolean): List<Line> {
    val groups = all.filter { it.list != null }.groupBy { it.list!!.url }.filterValues { it.size > 1 }
    val added = mutableSetOf<String>()
    return buildList {
        for (item in all) {
            val url = item.list?.url
            val members = groups[url]
            if (url == null || members == null) {
                if (fits(item)) add(Line.One(item, false))
                continue
            }
            if (!added.add(url)) continue
            val shown = members.filter(fits).sortedWith(compareBy({ it.list!!.season ?: 0 }, { it.list!!.number }))
            if (shown.isEmpty()) continue
            val open = isOpen(url)
            add(Line.Head(Group(item.list.title.ifEmpty { hostOf(url) }, url, members, shown), open))
            if (!open) continue
            val hasSeasons = members.distinctBy { it.list!!.season }.size > 1
            var last: Int? = null
            for (one in shown) {
                val season = one.list!!.season
                if (hasSeasons && season != null && season != last) add(Line.Season(season, url))
                last = season
                add(Line.One(one, true))
            }
        }
    }
}

@Composable
fun GroupRow(app: App, group: Group, isOpen: Boolean, isSelected: Boolean, open: () -> Unit, select: () -> Unit, acts: Acts) {
    val look = LocalLook.current
    val network by app.network.waitsFor.collectAsStateWithLifecycle()
    val waits = if (acts.isHere) network else WaitsFor.Nothing
    val color = look.colours[Kind.Folder.colour]
    val isCompact = app.prefs.isCompact
    val space = if (isCompact) 5.dp else 10.dp
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 2.dp).clip(RoundedCornerShape(18.dp))
            .background(if (isSelected) look.up3 else Color.Transparent)
            .combinedClickable(onLongClick = select, role = Role.Button, onClick = open)
            .padding(start = 10.dp, top = space, bottom = space, end = 4.dp),
        Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
    ) {
        Box(Modifier.size(if (isCompact) 38.dp else 46.dp).background(color.copy(alpha = 0.17f), RoundedCornerShape(if (isCompact) 12.dp else 14.dp)), Alignment.Center) {
            Glyph(if (isSelected) "ok" else Kind.Folder.icon, null, color, if (isCompact) 20 else 24)
        }
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    shown(group.title), Modifier.weight(1f, false), maxLines = 1, overflow = TextOverflow.Ellipsis,
                    fontSize = if (isCompact) 15.sp else 16.sp, fontWeight = FontWeight.Medium,
                )
                Glyph(if (isOpen) "up" else "down", if (isOpen) t("Hide") else t("Show"), look.dim, 20)
            }
            if (!group.isDone) {
                Spacer(Modifier.height(if (isCompact) 5.dp else 7.dp))
                Bar(group.progress, if (group.running > 0) color else look.faint, Modifier.height(5.dp))
            }
            if (!isCompact) Spacer(Modifier.height(4.dp))
            val state = when {
                group.isDone -> size(group.all.sumOf { it.done })
                !group.isActive -> if (group.done + group.failed < group.all.size) t("Paused") else null
                waits != WaitsFor.Nothing -> waiting(waits)
                group.running > 0 -> if (group.speed > 0) speed(group.speed) else t("Starting…")
                else -> t("Queued")
            }
            val failed = group.failed.takeIf { it > 0 }?.let { t("{n} failed", "n" to it) }
            val hasNumbers = !isCompact && waits == WaitsFor.Nothing && group.speed > 0
            WithPercent(
                list(t("{} of {} completed", group.done, group.all.size), failed, state.takeIf { !hasNumbers }),
                group.progress.takeIf { !isCompact && !group.isDone && it > 0 }, if (group.failed > 0) look.bad else look.dim,
            )
            if (hasNumbers) Numbers(group.speed, null, group.secondsLeft)
        }
        fun act(what: String, which: (Item) -> Boolean) = acts.tell(what, group.all.filter(which).map { it.id })
        when {
            group.isActive -> RoundButton("pause", t("Pause")) { act("pause") { it.isActive } }
            !group.isDone -> RoundButton("play", t("Resume"), true) { act("resume") { it.state != State.Done } }
        }
    }
}
