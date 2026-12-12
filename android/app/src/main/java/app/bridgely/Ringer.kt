package app.bridgely

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.MediaPlayer
import android.media.RingtoneManager
import android.os.Handler
import android.os.Looper
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat

/** "Find my phone": rings at full alarm volume (even in silent mode) until the app is opened or 60 s pass. */
object Ringer {
    private const val CHANNEL = "ring"
    private const val NOTIF_ID = 7001
    private var player: MediaPlayer? = null
    private var savedVolume = -1
    private val main = Handler(Looper.getMainLooper())

    @Synchronized
    fun start(ctx: Context) {
        if (player != null) return
        val audio = ctx.getSystemService(AudioManager::class.java)
        savedVolume = audio.getStreamVolume(AudioManager.STREAM_ALARM)
        audio.setStreamVolume(AudioManager.STREAM_ALARM, audio.getStreamMaxVolume(AudioManager.STREAM_ALARM), 0)
        val uri = RingtoneManager.getActualDefaultRingtoneUri(ctx, RingtoneManager.TYPE_ALARM)
            ?: RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE)
        player = MediaPlayer().apply {
            setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM).build())
            setDataSource(ctx, uri)
            isLooping = true
            prepare()
            start()
        }
        val nm = NotificationManagerCompat.from(ctx)
        nm.createNotificationChannel(NotificationChannel(CHANNEL, "Cari HP", NotificationManager.IMPORTANCE_HIGH))
        val n = NotificationCompat.Builder(ctx, CHANNEL)
            .setSmallIcon(R.drawable.ic_link)
            .setContentTitle(t("PC sedang mencari HP ini"))
            .setContentText(t("Ketuk untuk menghentikan bunyi"))
            .setContentIntent(BridgelyService.openAppIntent(ctx))
            .setDeleteIntent(BridgelyService.openAppIntent(ctx))
            .setAutoCancel(true)
            .build()
        try { nm.notify(NOTIF_ID, n) } catch (_: SecurityException) { }
        main.postDelayed({ stop(ctx) }, 60_000)
    }

    /** Also clears the app's "ringing" banner (it may stop by itself after 60 s). */
    @Synchronized
    fun stop(ctx: Context) {
        Core.ringingStopped()
        val p = player ?: return
        player = null
        p.stop()
        p.release()
        if (savedVolume >= 0) ctx.getSystemService(AudioManager::class.java).setStreamVolume(AudioManager.STREAM_ALARM, savedVolume, 0)
        NotificationManagerCompat.from(ctx).cancel(NOTIF_ID)
        main.removeCallbacksAndMessages(null)
    }
}
