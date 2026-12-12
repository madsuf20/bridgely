package app.bridgely

import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import uniffi.bridgely_ffi.ScreenTx
import uniffi.bridgely_proto.AppMsg
import uniffi.bridgely_proto.Codec
import uniffi.bridgely_proto.ScreenFormat

/** This phone's screen on the PC: MediaProjection -> H.264 (MediaCodec) -> screen stream. */
object Mirror {
    private const val CHANNEL = "mirror"
    private const val ASK_ID = 7101
    @Volatile var maxSize = 1280
    @Volatile var fps = 30

    /** The PC asked: Android needs the user's consent each time, through an activity. */
    fun request(ctx: Context, maxSize: Int, fps: Int) {
        if (MirrorService.running) return
        this.maxSize = maxSize.coerceIn(480, 1920)
        this.fps = fps.coerceIn(5, 60)
        val intent = Intent(ctx, MirrorActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        // apps may not start activities from the background: a notification the user taps works always
        val nm = NotificationManagerCompat.from(ctx)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Layar ke PC", NotificationManager.IMPORTANCE_HIGH))
        val n = NotificationCompat.Builder(ctx, CHANNEL)
            .setSmallIcon(R.drawable.ic_laptop)
            .setContentTitle(t("PC ingin menampilkan layar HP"))
            .setContentText(t("Ketuk untuk mengizinkan"))
            .setContentIntent(PendingIntent.getActivity(ctx, 3, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            .setAutoCancel(true)
            .setTimeoutAfter(60_000)
            .build()
        try { nm.notify(ASK_ID, n) } catch (_: SecurityException) {}
        try { ctx.startActivity(intent) } catch (_: Exception) {}
    }

    fun asked(ctx: Context) = NotificationManagerCompat.from(ctx).cancel(ASK_ID)

    fun stop(ctx: Context) {
        if (MirrorService.running) ctx.stopService(Intent(ctx, MirrorService::class.java))
    }
}

/** Asks for screen capture consent, then hands the token to [MirrorService]. */
class MirrorActivity : ComponentActivity() {
    private val consent = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        val data = r.data
        if (r.resultCode == Activity.RESULT_OK && data != null) {
            ContextCompat.startForegroundService(this, Intent(this, MirrorService::class.java).putExtra("code", r.resultCode).putExtra("data", data))
        } else {
            Core.send(AppMsg.ScreenStopped(t("Izin rekam layar ditolak di HP")))
        }
        finish()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Mirror.asked(this)
        if (savedInstanceState == null) consent.launch(getSystemService(MediaProjectionManager::class.java).createScreenCaptureIntent())
    }
}

class MirrorService : Service() {
    private var projection: MediaProjection? = null
    private var display: VirtualDisplay? = null
    private var codec: MediaCodec? = null
    private var tx: ScreenTx? = null
    @Volatile private var stopping = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == "stop") { stopSelf(); return START_NOT_STICKY }
        if (running || intent == null) return START_NOT_STICKY
        running = true
        getSystemService(NotificationManager::class.java).createNotificationChannel(NotificationChannel("mirror_on", "Layar ditampilkan", NotificationManager.IMPORTANCE_LOW))
        val stop = PendingIntent.getService(this, 4, Intent(this, MirrorService::class.java).setAction("stop"), PendingIntent.FLAG_IMMUTABLE)
        startForeground(2, NotificationCompat.Builder(this, "mirror_on")
            .setSmallIcon(R.drawable.ic_laptop)
            .setContentTitle(t("Layar HP ditampilkan di PC"))
            .addAction(0, t("Hentikan"), stop)
            .setOngoing(true)
            .build(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
        try {
            start(intent.getIntExtra("code", 0), IntentCompat.getParcelableExtra(intent, "data", Intent::class.java)!!)
            Core.setMirroring(true)
        } catch (e: Exception) {
            Core.send(AppMsg.ScreenStopped("Gagal merekam layar: ${e.message}"))
            stopSelf()
        }
        return START_NOT_STICKY
    }

    private fun start(code: Int, data: Intent) {
        val p = getSystemService(MediaProjectionManager::class.java).getMediaProjection(code, data) ?: error(t("izin rekam layar tidak berlaku"))
        projection = p
        p.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() = stopSelf()
        }, Handler(Looper.getMainLooper()))

        val bounds = getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        val scale = minOf(1f, Mirror.maxSize.toFloat() / maxOf(bounds.width(), bounds.height()))
        // encoders want sizes aligned to 16
        val w = ((bounds.width() * scale).toInt() / 16) * 16
        val h = ((bounds.height() * scale).toInt() / 16) * 16
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_BIT_RATE, 6_000_000)
            setInteger(MediaFormat.KEY_FRAME_RATE, Mirror.fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2)
            // a still screen produces no frames; repeat the last one so the PC never waits long
            setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 200_000)
            setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        }
        val c = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        c.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        val surface = c.createInputSurface()
        c.start()
        codec = c
        tx = Core.bridge!!.openScreen(ScreenFormat(Codec.H264, w.toUInt(), h.toUInt()))
        // shortcut: the size is fixed at start; rotating the phone letterboxes until the PC restarts the view
        display = p.createVirtualDisplay("Bridgely", w, h, resources.displayMetrics.densityDpi,
            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, surface, null, null)
        Thread({ drain(c) }, "mirror-encoder").start()
    }

    private fun drain(c: MediaCodec) {
        val info = MediaCodec.BufferInfo()
        try {
            while (!stopping) {
                val i = c.dequeueOutputBuffer(info, 100_000)
                if (i < 0) continue
                val buf = c.getOutputBuffer(i)!!
                val bytes = ByteArray(info.size)
                buf.position(info.offset)
                buf.get(bytes)
                c.releaseOutputBuffer(i, false)
                var flags = 0
                if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) flags = flags or 2
                if (info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0) flags = flags or 1
                val sent = tx?.send(info.presentationTimeUs.toULong(), flags.toUByte(), bytes) ?: break
                if (!sent) {
                    // congested: the PC drops deltas until the next keyframe, so ask for one now
                    c.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0) })
                }
            }
        } catch (_: Exception) {
            // the PC closed the view or the link dropped
        }
        if (!stopping) Handler(Looper.getMainLooper()).post { stopSelf() }
    }

    override fun onDestroy() {
        stopping = true
        running = false
        Core.setMirroring(false)
        tx?.finish()
        display?.release()
        try { codec?.stop() } catch (_: Exception) {}
        codec?.release()
        projection?.stop()
        super.onDestroy()
    }

    companion object {
        @Volatile var running = false
    }
}
