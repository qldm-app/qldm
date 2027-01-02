package app.qldm

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.core.net.toUri
import kotlinx.coroutines.launch
import org.json.JSONObject

/** The notifications */
object Notes {
    /** The notification of all running downloads. Those of single downloads use [idOf]. */
    const val RUNNING = 1
    private const val INVITED = 2

    private const val PROGRESS = "progress"
    private const val FINISHED = "finished"
    private const val FAILED = "failed"
    private const val HELP = "help"

    private fun idOf(download: Long) = (100 + download % 1_000_000).toInt()

    /** The kinds of notifications, which the user can change one by one */
    fun channels() = listOf(PROGRESS to t("Downloads"), FINISHED to t("Download completed"), FAILED to t("Download failed"), HELP to t("Cooperative download"))

    fun prepare(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java)
        for ((id, name) in channels()) {
            val isProgress = id == PROGRESS
            val channel = NotificationChannel(id, name, if (isProgress) NotificationManager.IMPORTANCE_LOW else NotificationManager.IMPORTANCE_DEFAULT)
            channel.setShowBadge(!isProgress)
            manager.createNotificationChannel(channel)
        }
    }

    fun mayShow(context: Context) = Build.VERSION.SDK_INT < 33 ||
        ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun show(context: Context, id: Int, note: Notification) {
        if (mayShow(context)) context.getSystemService(NotificationManager::class.java).notify(id, note)
    }

    private fun opens(context: Context): PendingIntent = PendingIntent.getActivity(
        context, 0, Intent(context, MainActivity::class.java).setFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE,
    )

    private fun does(context: Context, action: String, ids: List<Long>): PendingIntent = PendingIntent.getBroadcast(
        context, 0,
        // The address distinguishes the intents, because extras do not.
        Intent(context, Actions::class.java).setAction(action).setData("qldm:${ids.joinToString(",")}".toUri()),
        PendingIntent.FLAG_IMMUTABLE,
    )

    private fun base(context: Context, channel: String) = NotificationCompat.Builder(context, channel)
        .setSmallIcon(R.drawable.note)
        .setColor(0xffec5f00.toInt())
        .setContentIntent(opens(context))

    /** The downloads that are active, with the progress of all of them */
    fun running(app: App): Notification {
        val active = Keeper.active
        val note = base(app, PROGRESS).setOngoing(true).setOnlyAlertOnce(true).setShowWhen(false)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
        val helps = Keeper.helps
        if (active.isEmpty() && helps.isNotEmpty()) {
            note.setContentTitle(t("Helping {}", helps.map { it.address }.distinct().joinToString()))
            note.setContentText(list(t("{} loaded", size(helps.sumOf { it.done })), speed(helps.sumOf { it.speed })))
            return note.addAction(0, t("Stop"), does(app, Actions.STOP_HELPING, helps.map { it.id })).build()
        }
        // Torrents that are only seeded have no progress.
        val downloads = active.filter { !it.isSeeding }
        val counted = downloads.ifEmpty { active }
        val single = counted.singleOrNull()
        note.setContentTitle(single?.let { shown(it.name) } ?: n(counted.size.toLong(), "1 download", "{n} downloads"))
        val running = active.filter { it.state == State.Running }
        val known = downloads.all { it.total != null }
        val total = downloads.sumOf { it.total ?: 0 }
        val done = downloads.sumOf { it.done }
        val waits = waiting(app.network.waitsFor.value)
        val speed = running.sumOf { it.speed }
        val left = if (known && speed > 0) (total - done).toDouble() / speed else null
        note.setContentText(
            when {
                waits != null -> waits
                downloads.isEmpty() -> list(t("Seeding"), speed(active.sumOf { it.torrent?.uploadSpeed ?: 0 }))
                running.isEmpty() -> t("Queued")
                else -> list(speed(speed), left?.let { t("{} left", duration(it)) })
            },
        )
        if (downloads.isEmpty()) note.setProgress(0, 0, false) else if (known && total > 0) note.setProgress(1000, (done * 1000.0 / total).toInt(), false) else if (waits == null) note.setProgress(0, 0, true)
        val ids = counted.map { it.id }
        note.addAction(0, if (single == null) t("Pause all") else t("Pause"), does(app, Actions.PAUSE, ids))
        if (single != null && !single.isSeeding) note.addAction(0, t("Cancel"), does(app, Actions.REMOVE, ids))
        return note.build()
    }

    fun update(app: App) = show(app, RUNNING, running(app))

    fun ended(app: App, item: Item) {
        val note = base(app, if (item.state == State.Failed) FAILED else FINISHED).setContentTitle(shown(item.name)).setAutoCancel(true)
        if (item.state == State.Done) {
            note.setContentText(list(t("Download completed"), size(item.done)))
            Files.opens(app, item)?.let { note.setContentIntent(it) }
        } else {
            note.setContentText(trouble(item.error, item.dir))
            note.addAction(0, t("Retry"), does(app, Actions.RESUME, listOf(item.id)))
        }
        show(app, idOf(item.id), note.build())
    }

    /** A known device asks for help while the app is not visible. */
    fun invited(context: Context, invitation: JSONObject?) {
        if (invitation == null) return context.getSystemService(NotificationManager::class.java).cancel(INVITED)
        val note = base(context, HELP).setContentTitle(t("{} asks for help with a download", shown(invitation.getString("host"))))
            .setContentText(shown(invitation.getString("name"))).setAutoCancel(true).setOnlyAlertOnce(true)
        show(context, INVITED, note.build())
    }

    /** Stays after pausing in the notification, so that the downloads can be continued there. */
    fun paused(app: App, ids: List<Long>) {
        val name = ids.singleOrNull()?.let { id -> app.items.value?.find { it.id == id } }?.let { shown(it.name) }
        val note = base(app, PROGRESS).setContentTitle(name ?: n(ids.size.toLong(), "1 download", "{n} downloads"))
            .setContentText(t("Paused")).setAutoCancel(true)
            .addAction(0, t("Resume"), does(app, Actions.RESUME, ids))
        show(app, ids.hashCode() or 0x40000000, note.build())
    }

    fun remove(context: Context, ids: List<Long>) {
        val manager = context.getSystemService(NotificationManager::class.java)
        manager.cancel(ids.hashCode() or 0x40000000)
        ids.forEach { manager.cancel(idOf(it)) }
    }
}

fun waiting(what: WaitsFor): String? = when (what) {
    WaitsFor.Nothing -> null
    WaitsFor.Network -> t("Waiting for a network")
    WaitsFor.Wifi -> t("Waiting for Wi-Fi")
}

/** The buttons of the notifications */
class Actions : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext as App
        val ids = intent.data?.schemeSpecificPart.orEmpty().split(',').mapNotNull { it.toLongOrNull() }
        if (ids.isEmpty()) return
        val pending = goAsync()
        app.scope.launch {
            try {
                app.started()
                Notes.remove(app, ids)
                when (intent.action) {
                    PAUSE -> {
                        Core.tell("pause", json("ids" to ids))
                        Notes.paused(app, ids)
                    }
                    RESUME -> Core.tell("resume", json("ids" to ids))
                    STOP_HELPING -> ids.forEach(app::stopHelping)
                    REMOVE -> Core.tell("remove", json("ids" to ids, "delete_file" to false))
                }
            } catch (_: Core.Problem) {
                // The download no longer exists.
            } finally {
                pending.finish()
            }
        }
    }

    companion object {
        const val PAUSE = "app.qldm.PAUSE"
        const val RESUME = "app.qldm.RESUME"
        const val REMOVE = "app.qldm.REMOVE"
        const val STOP_HELPING = "app.qldm.STOP_HELPING"
    }
}
