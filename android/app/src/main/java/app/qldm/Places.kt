package app.qldm

import android.content.Context
import android.os.Build
import android.os.Environment
import android.os.storage.StorageManager
import java.io.File
import java.io.IOException

/** The folder Download of the device or of a card */
class Place(val name: String, val folder: String)

/** Where downloads can be saved */
object Places {
    /** The folder Download of the device */
    val own: String = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS).path

    @Volatile
    private var cards: List<Place> = emptyList()

    val all get() = listOf(Place(t("Internal storage"), own)) + cards

    /** Looks for SD cards and USB drives. Older versions of Android do not let apps write to them by path. */
    fun look(context: Context) {
        if (Build.VERSION.SDK_INT < 30) return
        val volumes = context.getSystemService(StorageManager::class.java).storageVolumes
        cards = volumes.filter { !it.isPrimary && it.state == Environment.MEDIA_MOUNTED }.mapNotNull { volume ->
            volume.directory?.let { Place(volume.getDescription(context), File(it, Environment.DIRECTORY_DOWNLOADS).path) }
        }
    }

    /** The place that contains a folder */
    fun of(folder: String): Place? = all.find { folder == it.folder || folder.startsWith(it.folder + "/") }

    fun isWritable(dir: String): Boolean {
        val folder = File(dir)
        return try {
            folder.mkdirs()
            File.createTempFile("qldm", ".tmp", folder).delete()
        } catch (_: IOException) {
            false
        }
    }
}

/** The folder as it is shown in the app for files */
fun shownFolder(dir: String): String {
    val place = Places.of(dir) ?: return dir
    val inside = "Download" + dir.removePrefix(place.folder)
    return if (place.folder == Places.own) inside else "${place.name}/$inside"
}
