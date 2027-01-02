package app.qldm

import android.app.Service
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import androidx.annotation.RequiresApi
import androidx.core.app.ServiceCompat
import kotlinx.coroutines.launch

/**
 * Keeps the app running while there are downloads: with a user-initiated job since Android 14, where services for
 * transfers have a time limit, and with a foreground service on older versions. Such a job cannot start at a time of the
 * schedule while the app is closed, so the service is used then on all versions.
 */
object Keeper {
    private const val JOB = 1

    /** The active downloads and the torrents that are seeded, for the notification */
    @Volatile
    var active: List<Item> = emptyList()
        private set

    /** The downloads of other devices with which this one helps */
    @Volatile
    var helps: List<Help> = emptyList()
        private set

    val isNeeded get() = active.isNotEmpty() || helps.isNotEmpty()

    val isOn get() = KeepService.isOn || Build.VERSION.SDK_INT >= 34 && KeepJob.current != null

    private var isWanted = false
    private var shownAt = 0L
    private var shownWith = emptyMap<Long, State>()

    /** Called after each change of the list or the settings, and by the alarm of the schedule. */
    @Synchronized
    fun update(app: App, all: List<Item>, isByAlarm: Boolean = false) {
        val (now, later) = all.filter { it.isActive && !it.asks }.partition { it.state == State.Running || Plan.isOpen(it.queue) }
        active = now + all.filter { it.isSeeding }
        Plan.wake(app, later.map { it.queue }.toSet())
        keep(app, isByAlarm)
    }

    @Synchronized
    fun help(app: App, all: List<Help>) {
        helps = all.filter { it.isActive }
        keep(app)
    }

    private fun keep(app: App, isByAlarm: Boolean = false) {
        if (isNeeded && (!isWanted || isByAlarm && !isOn)) begin(app, isByAlarm)
        if (!isNeeded && isWanted) end(app)
        if (isWanted != isNeeded) app.listen()
        isWanted = isNeeded
        val states = active.associate { it.id to it.state }
        val time = SystemClock.elapsedRealtime()
        if (isNeeded && isOn && (time - shownAt >= 1000 || states != shownWith)) {
            Notes.update(app)
            shownAt = time
            shownWith = states
        }
    }

    /** The job has to be replaced when the networks that it may use change. */
    @Synchronized
    fun renew(app: App) {
        if (isWanted && Build.VERSION.SDK_INT >= 34) schedule(app)
    }

    private fun begin(app: App, isByAlarm: Boolean) {
        if (Build.VERSION.SDK_INT >= 34) {
            schedule(app)
            if (!isByAlarm || app.network.waitsFor.value != WaitsFor.Nothing) return
        }
        try {
            app.startForegroundService(Intent(app, KeepService::class.java))
        } catch (_: IllegalStateException) {
            // Not allowed from the background. The downloads continue for as long as the system keeps the app.
        }
    }

    private fun end(app: App) {
        if (Build.VERSION.SDK_INT >= 34) {
            KeepJob.current?.end()
            app.getSystemService(JobScheduler::class.java).cancel(JOB)
        }
        app.stopService(Intent(app, KeepService::class.java))
    }

    @RequiresApi(34)
    private fun schedule(app: App) {
        // A VPN counts as well, which requests exclude by default.
        val network = NetworkRequest.Builder().addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
        if (app.prefs.onlyWifi) network.addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
        fun job(isByUser: Boolean) = JobInfo.Builder(JOB, ComponentName(app, KeepJob::class.java))
            .setRequiredNetwork(network.build())
            .setPersisted(true)
            .setUserInitiated(isByUser)
            .build()
        val jobs = app.getSystemService(JobScheduler::class.java)
        // Only possible while the app is visible or after a tap on a notification.
        if (jobs.schedule(job(true)) != JobScheduler.RESULT_SUCCESS) jobs.schedule(job(false))
    }
}

@RequiresApi(34)
class KeepJob : JobService() {
    private var running: JobParameters? = null

    override fun onStartJob(job: JobParameters): Boolean {
        val app = application as App
        running = job
        current = this
        if (job.isUserInitiatedJob) stopService(Intent(app, KeepService::class.java))
        if (job.isUserInitiatedJob || !KeepService.isOn) {
            setNotification(job, Notes.RUNNING, Notes.running(app), JOB_END_NOTIFICATION_POLICY_REMOVE)
        }
        app.scope.launch {
            // After a restart, the list has to be read first.
            app.started()
            if (!Keeper.isNeeded) end()
        }
        return true
    }

    override fun onStopJob(job: JobParameters): Boolean {
        forget()
        return Keeper.isNeeded
    }

    fun end() {
        running?.let { jobFinished(it, false) }
        forget()
    }

    private fun forget() {
        running = null
        if (current === this) current = null
    }

    companion object {
        @Volatile
        var current: KeepJob? = null
    }
}

class KeepService : Service() {
    private var awake: PowerManager.WakeLock? = null
    private var wifi: WifiManager.WifiLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val app = application as App
        ServiceCompat.startForeground(this, Notes.RUNNING, Notes.running(app), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        isOn = true
        if (awake == null) {
            awake = getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "qldm:downloads").apply { acquire() }
            @Suppress("DEPRECATION")
            val mode = WifiManager.WIFI_MODE_FULL_HIGH_PERF
            wifi = (applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager).createWifiLock(mode, "qldm:downloads").apply { acquire() }
        }
        app.scope.launch {
            app.started()
            if (!Keeper.isNeeded) stopSelf()
        }
        // Since Android 14, the job starts the app again.
        return if (Build.VERSION.SDK_INT >= 34) START_NOT_STICKY else START_STICKY
    }

    /** After six hours, the job has to go on alone. */
    override fun onTimeout(startId: Int, fgsType: Int) = stopSelf()

    override fun onDestroy() {
        isOn = false
        awake?.release()
        wifi?.release()
    }

    companion object {
        @Volatile
        var isOn = false
            private set
    }
}

/** Continues the downloads after the device has started, after an update of the app, and at the times of the schedule. */
class Restart : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext as App
        val pending = goAsync()
        app.scope.launch {
            kotlinx.coroutines.withTimeoutOrNull(8000) {
                app.started()
                Keeper.update(app, app.items.value.orEmpty(), intent.action == Plan.WAKE)
            }
            pending.finish()
        }
    }
}
