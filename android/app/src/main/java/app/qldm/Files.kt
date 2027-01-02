package app.qldm

import android.Manifest
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.webkit.MimeTypeMap
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import java.io.File

/** Since Android 11, apps can create files in the folder Download without permission. */
val needsPermission = Build.VERSION.SDK_INT < 30

fun mayWrite(context: Context) = !needsPermission ||
    ContextCompat.checkSelfPermission(context, Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED

/** Gives finished files to other apps. */
object Files {
    private fun address(context: Context, path: String): Uri? {
        val file = File(path).takeIf { it.isFile } ?: return null
        return try {
            FileProvider.getUriForFile(context, "${context.packageName}.files", file)
        } catch (_: IllegalArgumentException) {
            null
        }
    }

    fun typeOf(path: String) = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension(path.substringAfterLast('/'))) ?: "application/octet-stream"

    private fun intent(context: Context, path: String, action: String): Intent? {
        val address = address(context, path) ?: return null
        val intent = Intent(action).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        if (action == Intent.ACTION_SEND) intent.setType(typeOf(path)).putExtra(Intent.EXTRA_STREAM, address)
        else intent.setDataAndType(address, typeOf(path))
        return intent
    }

    private fun pathOf(item: Item) = item.file?.takeIf { item.state == State.Done }

    fun opens(context: Context, item: Item): PendingIntent? = pathOf(item)?.let { intent(context, it, Intent.ACTION_VIEW) }?.let {
        PendingIntent.getActivity(context, item.id.toInt(), it, PendingIntent.FLAG_IMMUTABLE)
    }

    fun shareLog(context: Context) {
        val log = File(context.filesDir, "queue/qldmd.log")
        if (!log.isFile) return Messages.show(t("None."))
        val address = FileProvider.getUriForFile(context, "${context.packageName}.files", log)
        val intent = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_STREAM, address).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        context.startActivity(Intent.createChooser(intent, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    /** Opens the file. Folders are shown in the app, which also downloads what a torrent file describes. */
    fun open(app: App, item: Item) {
        val path = pathOf(item)
        when {
            path == null -> Messages.show(t("Moved or deleted"))
            item.torrent?.isFolder == true -> app.files = item.id
            item.torrent == null && extension(item.name) == "torrent" -> app.act { openTorrent(app, File(path)) }
            else -> open(app, path)
        }
    }

    fun open(context: Context, path: String) = use(context, path, Intent.ACTION_VIEW)

    fun share(context: Context, item: Item) = use(context, pathOf(item).orEmpty(), Intent.ACTION_SEND)

    private fun use(context: Context, path: String, action: String) {
        val intent = intent(context, path, action) ?: return Messages.show(t("Moved or deleted"))
        val shown = if (action == Intent.ACTION_SEND) Intent.createChooser(intent, null) else intent
        try {
            // The flag is required, because the context is that of the app and not of its window.
            context.startActivity(shown.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (_: ActivityNotFoundException) {
            Messages.show(t("No app can open this file."))
        } catch (_: SecurityException) {
            // The other app does not accept files from here.
            Messages.show(t("No app can open this file."))
        }
    }
}
