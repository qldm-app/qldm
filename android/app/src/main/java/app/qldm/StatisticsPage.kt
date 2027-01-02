package app.qldm

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.LocalDate
import java.time.YearMonth
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Locale

private enum class Range { Week, Month, Year, All }

/** What was downloaded on a day from a site */
private class Traffic(val day: LocalDate, val site: String, val kind: Kind, val bytes: Long, val files: Long)

private class Period(val name: String, val bytes: Long, val files: Long)

private const val SITES = 8
private const val MOST_MONTHS = 36L

@Composable
fun StatisticsPage(app: App) {
    var all by remember { mutableStateOf<List<Traffic>?>(null) }
    var range by rememberSaveable { mutableStateOf(Range.Month) }
    LaunchedEffect(Unit) {
        app.act {
            all = Core.list("traffic", json("since" to 0)).objects().map {
                val kind = Kind.of("x.${it.getString("extension")}")
                Traffic(LocalDate.ofEpochDay(it.getLong("day")), it.getString("site"), if (kind == Kind.Disc) Kind.Archive else kind, it.getLong("bytes"), it.getLong("files"))
            }
        }
    }
    val names = listOf(t("7 days"), t("30 days"), t("12 months"), t("All time"))
    Row(Modifier.horizontalScroll(rememberScrollState()).padding(16.dp, 10.dp), Arrangement.spacedBy(8.dp)) {
        Range.entries.forEachIndexed { index, one -> FilterChip(range == one, { range = one }, { Text(names[index]) }, shape = LocalLook.current.capsule(8)) }
    }
    val today = LocalDate.now()
    val since = when (range) {
        Range.Week -> today.minusDays(6)
        Range.Month -> today.minusDays(29)
        Range.Year -> today.withDayOfMonth(1).minusMonths(11)
        Range.All -> LocalDate.EPOCH
    }
    val some = (all ?: return).filter { it.day in since..today }
    val bytes = some.sumOf { it.bytes }
    val days = some.groupBy { it.day }.mapValues { (_, one) -> one.sumOf { it.bytes } }
    val locale = Locale.forLanguageTag(Words.language.code)
    Group(null) {
        Column(Modifier.padding(16.dp), Arrangement.spacedBy(12.dp)) {
            val isMonths = range == Range.Year || range == Range.All
            Chart(if (isMonths) months(some, range, locale) else daysOf(some, since, today, locale), if (isMonths) t("Per month") else t("Per day"))
        }
        OpenRow(t("Downloaded"), size(bytes))
        OpenRow(t("Files"), some.sumOf { it.files }.toString())
        OpenRow(t("Average per active day"), size(if (days.isEmpty()) 0 else bytes / days.size))
        days.maxByOrNull { it.value }?.let { (day, most) -> OpenRow(t("Busiest day"), list(day.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale)), size(most))) }
    }
    val sites = some.groupBy { it.site }.map { (site, one) -> site.ifEmpty { t("Other") } to one.sumOf { it.bytes } }.sortedByDescending { it.second }
    val shown = if (sites.size <= SITES) sites else sites.take(SITES - 1) + (t("Other") to sites.drop(SITES - 1).sumOf { it.second })
    Ranking(t("Sources"), shown.map { (name, size) -> Triple(shown(name), null, size) })
    Ranking(t("File types"), some.groupBy { it.kind }.map { (kind, one) -> Triple(nameOf(kind), kind.icon, one.sumOf { it.bytes }) }.sortedByDescending { it.third })
    Small(t("What you downloaded. The numbers stay on this device."), Modifier.padding(20.dp, 14.dp))
}

fun nameOf(kind: Kind) = when (kind) {
    Kind.Video -> t("Videos")
    Kind.Music -> t("Music")
    Kind.Picture -> t("Images")
    Kind.Document -> t("Documents")
    Kind.Program -> t("Programs")
    Kind.Archive, Kind.Disc -> t("Archives")
    Kind.Folder, Kind.Other -> t("Other")
}

private fun daysOf(all: List<Traffic>, since: LocalDate, today: LocalDate, locale: Locale): List<Period> {
    val format = DateTimeFormatter.ofPattern("d MMM", locale)
    val sums = all.groupBy { it.day }
    return generateSequence(since) { it.plusDays(1) }.takeWhile { it <= today }.map { day -> period(day.format(format), sums[day]) }.toList()
}

private fun months(all: List<Traffic>, range: Range, locale: Locale): List<Period> {
    val format = DateTimeFormatter.ofPattern("LLL yyyy", locale)
    val last = YearMonth.now()
    val sums = all.groupBy { YearMonth.from(it.day) }
    val first = if (range == Range.Year) last.minusMonths(11) else minOf(maxOf(sums.keys.minOrNull() ?: last, last.minusMonths(MOST_MONTHS - 1)), last.minusMonths(5))
    return generateSequence(first) { it.plusMonths(1) }.takeWhile { it <= last }.map { month -> period(month.format(format), sums[month]) }.toList()
}

private fun period(name: String, all: List<Traffic>?) = Period(name, all.orEmpty().sumOf { it.bytes }, all.orEmpty().sumOf { it.files })

/** Columns for the periods. A tap on one shows its numbers. */
@Composable
private fun Chart(periods: List<Period>, title: String) {
    val look = LocalLook.current
    val key = MaterialTheme.colorScheme.primary
    val isFromRight = LocalLayoutDirection.current == LayoutDirection.Rtl
    var chosen by remember(periods.size) { mutableIntStateOf(-1) }
    val most = periods.maxOf { it.bytes }
    val one = periods.getOrNull(chosen)
    Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
        Small(one?.name ?: title)
        Small(if (one == null) t("Highest: {}", size(most)) else list(size(one.bytes), n(one.files, "1 file", "{n} files")))
    }
    val spoken = periods.filter { it.bytes > 0 }.joinToString("; ") { "${it.name}: ${size(it.bytes)}" }
    Canvas(
        Modifier.fillMaxWidth().height(130.dp).semantics { contentDescription = spoken }.pointerInput(periods.size) {
            detectTapGestures { at ->
                val index = (at.x / size.width * periods.size).toInt().coerceIn(periods.indices).let { if (isFromRight) periods.lastIndex - it else it }
                chosen = if (chosen == index) -1 else index
            }
        },
    ) {
        val step = size.width / periods.size
        val gap = minOf(2.dp.toPx(), step / 4)
        val wide = minOf(step - gap, 26.dp.toPx())
        val round = CornerRadius(minOf(4.dp.toPx(), wide / 2))
        drawLine(look.line, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx())
        periods.forEachIndexed { index, period ->
            if (period.bytes == 0L) return@forEachIndexed
            val high = maxOf(size.height * period.bytes / most, 3.dp.toPx())
            val at = if (isFromRight) periods.lastIndex - index else index
            val left = step * at + (step - wide) / 2
            val color = if (chosen < 0 || chosen == index) key else key.copy(alpha = 0.4f)
            // Only the top is round.
            drawRoundRect(color, Offset(left, size.height - high), Size(wide, high), round)
            if (high > round.y) drawRect(color, Offset(left, size.height - round.y.coerceAtMost(high)), Size(wide, round.y.coerceAtMost(high)))
        }
    }
    Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
        Small(periods.first().name, color = look.faint)
        Small(periods.last().name, color = look.faint)
    }
}

@Composable
private fun Ranking(title: String, rows: List<Triple<String, String?, Long>>) {
    if (rows.isEmpty()) return
    val look = LocalLook.current
    val most = rows.maxOf { it.third }.coerceAtLeast(1)
    Group(title) {
        Column(Modifier.padding(16.dp), Arrangement.spacedBy(14.dp)) {
            for ((name, icon, bytes) in rows) {
                Column {
                    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(10.dp)) {
                        if (icon != null) Glyph(icon, size = 20)
                        Text(name, Modifier.weight(1f), fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Small(size(bytes), color = look.dim)
                    }
                    Spacer(Modifier.height(5.dp))
                    Bar(bytes.toFloat() / most, MaterialTheme.colorScheme.primary, Modifier.height(4.dp))
                }
            }
        }
    }
}
