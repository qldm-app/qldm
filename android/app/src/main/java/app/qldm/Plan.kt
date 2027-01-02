package app.qldm

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.Intent
import android.os.Build
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.ZoneId
import org.json.JSONObject

/** When the queues run, from the settings. The queue itself follows the same rules, see crates/daemon/src/plan.rs. */
object Plan {
    const val WAKE = "app.qldm.WAKE"

    private var wakesAt: Long? = null

    @Volatile
    private var settings: JSONObject? = null

    fun take(app: App, changed: JSONObject) {
        settings = changed
        app.items.value?.let { Keeper.update(app, it) }
    }

    private fun rules(queue: Long): List<JSONObject> =
        settings?.getJSONArray("schedule")?.objects().orEmpty().filter { it.getBoolean("on") && it.getJSONObject("does").optLong("run", -1) == queue }

    private fun line(queue: Long) = settings?.let { all -> queuesOf(all).let { queues -> queues.find { it.getLong("id") == queue } ?: queues[0] } }

    private fun applies(rule: JSONObject, at: LocalDateTime): Boolean {
        val days = rule.getJSONArray("days")
        val minute = at.hour * 60 + at.minute
        val (from, to) = rule.getInt("from") to rule.getInt("to")
        val day = at.dayOfWeek.value - 1
        // A rule can go on after midnight.
        return if (to <= from) minute >= from && days.getBoolean(day) || minute < to && days.getBoolean((day + 6) % 7)
        else minute in from until to && days.getBoolean(day)
    }

    fun isStopped(queue: Long) = line(queue)?.getBoolean("stopped") ?: false

    fun isOpen(queue: Long, at: LocalDateTime = LocalDateTime.now()): Boolean {
        val line = line(queue) ?: return true
        val rules = rules(line.getLong("id"))
        return !line.getBoolean("stopped") && (rules.isEmpty() || rules.any { applies(it, at) })
    }

    /** The next time at which one of the queues opens */
    private fun nextOpening(queues: Set<Long>): LocalDateTime? {
        val now = LocalDateTime.now()
        val starts = queues.filterNot(::isStopped).flatMap { queue ->
            rules(line(queue)?.getLong("id") ?: queue).flatMap { rule ->
                (0L..7L).map { now.toLocalDate().plusDays(it).atTime(LocalTime.ofSecondOfDay(rule.getLong("from") % 1440 * 60)) }.filter { applies(rule, it) }
            }
        }
        return starts.filter { it > now }.minOrNull()
    }

    /** Lets the system start the app when a queue with waiting downloads opens. */
    fun wake(app: App, waiting: Set<Long>) {
        val alarms = app.getSystemService(AlarmManager::class.java)
        val starts = PendingIntent.getBroadcast(app, 0, Intent(app, Restart::class.java).setAction(WAKE), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val at = nextOpening(waiting)?.atZone(ZoneId.systemDefault())?.toInstant()?.toEpochMilli()
        if (at == wakesAt) return
        wakesAt = at
        if (at == null) return alarms.cancel(starts)
        // Only an exact alarm may start the service for downloads in the background.
        if (Build.VERSION.SDK_INT < 31 || alarms.canScheduleExactAlarms()) alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, starts)
        else alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, starts)
    }
}
