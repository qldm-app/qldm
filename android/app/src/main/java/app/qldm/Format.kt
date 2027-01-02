package app.qldm

import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Locale
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.roundToLong

private val UNITS = listOf("B", "KB", "MB", "GB", "TB")

private fun unitOf(bytes: Long): Int {
    var (value, unit) = bytes.toDouble() to 0
    while (value >= 1000 && unit < UNITS.lastIndex) {
        value /= 1024
        unit++
    }
    return unit
}

private fun fixed(value: Double, digits: Int) = String.format(Locale.ROOT, "%.${digits}f", value)

private fun digits(bytes: Long, unit: Int): String {
    val value = bytes / 1024.0.pow(unit)
    return fixed(value, if (unit == 0 || value >= 99.95) 0 else if (value < 9.995) 2 else 1)
}

/** Keeps the number before its unit in languages from the right. */
private fun inOrder(text: String) = if (Words.language.isFromRight) "\u2066$text\u2069" else text

fun size(bytes: Long): String = unitOf(bytes).let { inOrder("${digits(bytes, it)} ${UNITS[it]}") }

fun partOf(done: Long, total: Long): String {
    val unit = unitOf(total)
    val isSame = unitOf(done) == unit || done == 0L
    return t("{} of {}", if (isSame) digits(done, unit) else size(done), size(total))
}

fun speed(bytes: Long): String {
    val unit = max(unitOf(bytes), 1)
    val value = bytes / 1024.0.pow(unit)
    return inOrder("${fixed(value, if (value < 9.95) 1 else 0)} ${UNITS[unit]}/s")
}

fun percent(part: Float): String = inOrder("${(part * 100).toInt()} %")

fun duration(seconds: Double): String = when {
    seconds < 59.5 -> t("{:.0} s", max(seconds, 1.0).roundToLong())
    seconds < 3570 -> t("{:.0} min", (seconds / 60).roundToLong())
    seconds < 86400 -> {
        val minutes = (seconds / 60).roundToLong()
        if (minutes % 60 == 0L) t("{} h", minutes / 60) else t("{} h {m} min", minutes / 60, "m" to minutes % 60)
    }
    else -> n(max((seconds / 86400).roundToLong(), 2), "1 day", "{n} days")
}

fun list(vararg parts: String?): String =
    parts.filterNot { it.isNullOrEmpty() }.reduceOrNull { all, part -> t("{all}, {part}", "all" to all!!, "part" to part!!) }.orEmpty()

/** The time, and the day if it was not today */
fun whenAt(seconds: Long): String {
    val at = Instant.ofEpochSecond(seconds).atZone(ZoneId.systemDefault())
    val time = at.format(DateTimeFormatter.ofPattern("HH:mm", Locale.ROOT))
    val locale = Locale.forLanguageTag(Words.language.code)
    val today = LocalDate.now()
    return when (at.toLocalDate()) {
        today -> time
        today.minusDays(1) -> t("yesterday {}", time)
        else -> "${at.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale))} $time"
    }
}

/** Names from servers can contain marks that reverse the order of the letters. */
fun shown(name: String): String =
    "\u200e" + name.filterNot { it.isISOControl() || it in "\u200e\u200f\u061c" || it in '\u202a'..'\u202e' || it in '\u2066'..'\u2069' }

private val NOT_THERE = Regex("os error (2|5|13|19|30)\\)")

/** What went wrong, from the English message of the queue. `dir` is the folder of the download. */
fun trouble(error: String?, dir: String = Places.own): String {
    val low = error.orEmpty().lowercase()
    val code = Regex("http (\\d{3})").find(low)?.groupValues?.get(1)
    return when {
        code == "401" -> t("The site requires a user name and password.")
        code == "404" -> t("File not found on the server.")
        code == "403" || code == "410" || "web page instead" in low ->
            t("The link may have expired, or you need to sign in.")
        // A card that was removed
        NOT_THERE in low && Places.of(dir)?.folder != Places.own -> t("The folder or drive is not available. Reconnect it or choose another folder.")
        "os error 28)" in low || "not enough" in low -> t("Not enough disk space. Free up space or choose another folder.")
        error.isNullOrEmpty() -> t("Unknown error")
        "automated requests" in low -> t("The site is blocking automated requests. Try again later.")
        "requires a sign-in" in low -> t("This video requires you to sign in, which is only possible with QLDM on a computer.")
        listOf("host not found", "no such host", "failed to lookup", "resolve").any { it in low } -> t("Server not found. Check the address and your internet connection.")
        "sha-256" in low -> t("Checksum mismatch. The file was deleted.")
        listOf("os error 5)", "os error 13)", "permission denied").any { it in low } -> t("Cannot write to the folder. Choose another one.")
        listOf("timed out", "timeout", "connection", "os error 104").any { it in low } -> t("Connection lost{at}.", "at" to "")
        else -> error.replaceFirstChar(Char::uppercase).let { if (it.last() in ".!?") it else "$it." }
    }
}
