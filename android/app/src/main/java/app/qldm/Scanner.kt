package app.qldm

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.hardware.camera2.CameraAccessException
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.Image
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.util.Size
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties

/** Returns a function that opens the scanner, after asking for the camera if needed, or null if the device has no camera. */
@Composable
fun rememberScan(open: () -> Unit, refused: () -> Unit): (() -> Unit)? {
    val context = LocalContext.current
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { if (it) open() else refused() }
    if (!context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)) return null
    return { ask.launch(Manifest.permission.CAMERA) }
}

/** Shows the picture of the camera until `found` accepts the text of a QR code. */
@Composable
fun Scanner(close: () -> Unit, found: (String) -> Boolean) {
    val context = LocalContext.current
    val take by rememberUpdatedState(found)
    var isWrong by remember { mutableStateOf(false) }
    var isBroken by remember { mutableStateOf(false) }
    val camera = remember { Camera(context, { if (!take(it)) isWrong = true }, { isBroken = true }) }
    val isUpright = LocalConfiguration.current.run { screenHeightDp > screenWidthDp }
    Dialog(close, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Box(Modifier.fillMaxSize().background(Color.Black), Alignment.Center) {
            val size = camera.size
            if (size != null && !isBroken) {
                val shape = if (isUpright) Modifier.fillMaxWidth().aspectRatio(size.height.toFloat() / size.width) else Modifier.aspectRatio(size.width.toFloat() / size.height, true)
                AndroidView({ SurfaceView(it).apply { holder.addCallback(camera) } }, shape)
            }
            Column(Modifier.fillMaxSize().safeDrawingPadding().padding(20.dp), Arrangement.SpaceBetween, Alignment.CenterHorizontally) {
                val text = when {
                    size == null || isBroken -> t("The camera cannot be used at the moment.")
                    isWrong -> t("This is not the QR code of QLDM.")
                    else -> t("Scan the QR code that QLDM shows on the other device.")
                }
                Text(text, Modifier.background(Color(0xB0000000), LocalLook.current.capsule(16)).padding(16.dp, 10.dp), Color.White, textAlign = TextAlign.Center)
                MainButton(t("Close"), act = close)
            }
        }
    }
}

/** The camera while its picture is visible. Both functions are called on the main thread. */
private class Camera(private val context: Context, private val found: (String) -> Unit, private val failed: () -> Unit) : SurfaceHolder.Callback {
    private val manager = context.getSystemService(CameraManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private val id: String?

    /** The size of the pictures, in landscape */
    val size: Size?

    /** What is open now. Each start has its own, because a camera can answer after the picture is gone. */
    private var run: Run? = null

    init {
        val best = try {
            val all = manager.cameraIdList.associateWith(manager::getCameraCharacteristics)
            (all.entries.firstOrNull { it.value[CameraCharacteristics.LENS_FACING] == CameraCharacteristics.LENS_FACING_BACK } ?: all.entries.firstOrNull())
                ?.let { (id, about) -> sizeOf(about)?.let { id to it } }
        } catch (_: CameraAccessException) {
            null
        } catch (_: IllegalArgumentException) {
            null // An external camera was just removed.
        }
        id = best?.first
        size = best?.second
    }

    /** The largest 4:3 size that is enough to read a code and quick to search */
    private fun sizeOf(about: CameraCharacteristics): Size? {
        val map = about[CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP] ?: return null
        val visible = map.getOutputSizes(SurfaceHolder::class.java).orEmpty().toSet()
        return map.getOutputSizes(ImageFormat.YUV_420_888).orEmpty().filter { it in visible && it.width <= 1280 && it.width * 3 == it.height * 4 }.maxByOrNull { it.width }
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        holder.setFixedSize(size!!.width, size.height)
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        if (run == null && width == size!!.width && height == size.height) run = Run(holder).also { it.open() }
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        run?.close()
        run = null
    }

    private inner class Run(private val holder: SurfaceHolder) : CameraDevice.StateCallback() {
        private val thread = HandlerThread("camera").apply { start() }
        private val search = Handler(thread.looper)
        private val reader = ImageReader.newInstance(size!!.width, size.height, ImageFormat.YUV_420_888, 2)
        private var device: CameraDevice? = null
        private var isOver = false
        private var last: String? = null

        // The scanner opens only after the permission was given.
        @SuppressLint("MissingPermission")
        fun open() = attempt {
            reader.setOnImageAvailableListener({ from ->
                val text = from.acquireLatestImage()?.use(::read)
                if (text != null) main.post { tell(text) }
            }, search)
            manager.openCamera(id!!, this, main)
        }

        fun close() {
            isOver = true
            device?.close()
            // After the last search, which still uses a picture of the reader.
            search.post(reader::close)
            thread.quitSafely()
        }

        /** Tells each text once. */
        private fun tell(text: String) {
            if (isOver || text == last) return
            last = text
            found(text)
        }

        private fun read(image: Image): String? {
            val light = image.planes[0]
            // The last row can be shorter than the others.
            val bytes = ByteArray(light.rowStride * image.height)
            light.buffer.run { get(bytes, 0, minOf(remaining(), bytes.size)) }
            return Core.scan(bytes, light.rowStride)
        }

        override fun onOpened(camera: CameraDevice) {
            if (isOver) return camera.close()
            device = camera
            attempt {
                val surfaces = listOf(holder.surface, reader.surface)
                val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                    surfaces.forEach(::addTarget)
                    set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                }.build()
                // Its replacement needs Android 9.
                @Suppress("DEPRECATION")
                camera.createCaptureSession(surfaces, object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(session: CameraCaptureSession) {
                        if (!isOver) attempt { session.setRepeatingRequest(request, null, main) }
                    }

                    override fun onConfigureFailed(session: CameraCaptureSession) = fail()
                }, main)
            }
        }

        override fun onDisconnected(camera: CameraDevice) = onError(camera, 0)

        override fun onError(camera: CameraDevice, error: Int) {
            camera.close()
            fail()
        }

        private fun fail() {
            if (!isOver) failed()
        }

        /** The camera can be taken by another app, or forbidden by the system, at any time. */
        private fun attempt(act: () -> Unit) = try {
            act()
        } catch (_: CameraAccessException) {
            fail()
        } catch (_: IllegalStateException) {
            fail()
        } catch (_: IllegalArgumentException) {
            fail()
        } catch (_: SecurityException) {
            fail()
        }
    }
}
