package app.bridgely

import android.app.Application
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.IBinder
import android.service.quicksettings.TileService
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

class BridgelyApp : Application()

/** Keeps the process (and the P2P connection) alive in the background. */
class BridgelyService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Koneksi", NotificationManager.IMPORTANCE_MIN)
        )
        startForeground(1, notification("Menyiapkan…"), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        Core.start(this)
        scope.launch {
            Core.state.collect { s ->
                val text = s.connected?.let { t("Tersambung ke %s").format(it) }
                    ?: if (s.peers.isEmpty()) t("Belum ada perangkat") else t("Menunggu %s").format(s.peers.joinToString())
                getSystemService(NotificationManager::class.java).notify(1, notification(text))
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int) = START_STICKY

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun notification(text: String): Notification =
        NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_link)
            .setContentTitle("Bridgely")
            .setContentText(text)
            .setOngoing(true)
            .setSilent(true)
            .setContentIntent(openAppIntent(this))
            .build()

    companion object {
        private const val CHANNEL = "connection"

        fun start(context: Context) =
            ContextCompat.startForegroundService(context, Intent(context, BridgelyService::class.java))

        fun openAppIntent(context: Context): PendingIntent = PendingIntent.getActivity(
            context, 0, Intent(context, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }
}

/** Share sheet target "Kirim ke PC": text is sent as a message, anything else as files. */
class ShareActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        BridgelyService.start(this)
        Core.start(this)
        if (Core.state.value.connected == null) {
            Toast.makeText(this, t("Bridgely belum tersambung ke PC"), Toast.LENGTH_SHORT).show()
            finish()
            return
        }
        val uris = when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE ->
                IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
            else -> emptyList()
        }
        val text = intent.getStringExtra(Intent.EXTRA_TEXT)
        val peer = Core.state.value.connected
        lifecycleScope.launch {
            // the URI read grant ends with this activity: finish only after the files are copied
            when {
                uris.isNotEmpty() -> Core.sendUris(this@ShareActivity, uris)?.join()
                !text.isNullOrBlank() -> Core.sendText(text)
            }
            Toast.makeText(this@ShareActivity, t("Dikirim ke %s").format(peer), Toast.LENGTH_SHORT).show()
            finish()
        }
    }
}

/** Reads the clipboard once it has window focus (Android 10+ rule), sends it, and closes. */
class ClipSendActivity : ComponentActivity() {
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus) return
        Core.start(this)
        val clip = getSystemService(ClipboardManager::class.java).primaryClip
        val text = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString().orEmpty()
        val msg = when {
            Core.state.value.connected == null -> t("Bridgely belum tersambung ke PC")
            text.isEmpty() -> t("Clipboard kosong")
            else -> { Core.sendClipboard(text); t("Clipboard dikirim ke PC") }
        }
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
        finish()
    }
}

/** Quick Settings tile "Kirim clipboard". */
class ClipTileService : TileService() {
    override fun onClick() {
        val intent = Intent(this, ClipSendActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (Build.VERSION.SDK_INT >= 34) {
            startActivityAndCollapse(PendingIntent.getActivity(this, 0, intent, PendingIntent.FLAG_IMMUTABLE))
        } else {
            @Suppress("DEPRECATION") startActivityAndCollapse(intent)
        }
    }
}
