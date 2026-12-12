package app.bridgely

import android.app.Notification
import android.app.RemoteInput
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import androidx.core.app.NotificationManagerCompat
import uniffi.bridgely_ffi.blake3Hex
import uniffi.bridgely_proto.AppMsg
import uniffi.bridgely_proto.MediaCmd
import kotlinx.coroutines.launch
import uniffi.bridgely_proto.MediaInfo
import uniffi.bridgely_proto.Notification as PhoneNotif
import java.io.ByteArrayOutputStream

/**
 * Mirrors this phone's notifications to the PC and executes the PC's actions on them
 * (reply, action buttons, dismiss). Notification access also unlocks the media sessions,
 * so this is where the phone's "now playing" comes from and where PC media commands land.
 */
class NotifListener : NotificationListenerService() {
    private val main = Handler(Looper.getMainLooper())
    private var media: MediaController? = null

    private val mediaCallback = object : MediaController.Callback() {
        override fun onMetadataChanged(metadata: MediaMetadata?) = sendMedia()
        override fun onPlaybackStateChanged(state: PlaybackState?) = sendMedia()
        override fun onSessionDestroyed() = pickMedia(null)
    }
    private val sessionsChanged = MediaSessionManager.OnActiveSessionsChangedListener { pickMedia(it) }

    override fun onListenerConnected() {
        instance = this
        val msm = getSystemService(MediaSessionManager::class.java)
        val me = ComponentName(this, NotifListener::class.java)
        msm.addOnActiveSessionsChangedListener(sessionsChanged, me, main)
        pickMedia(msm.getActiveSessions(me))
        resendAll()
    }

    override fun onListenerDisconnected() {
        instance = null
        getSystemService(MediaSessionManager::class.java).removeOnActiveSessionsChangedListener(sessionsChanged)
        media?.unregisterCallback(mediaCallback)
        media = null
    }

    override fun onNotificationPosted(sbn: StatusBarNotification) {
        toMsg(sbn)?.let(Core::send)
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification) {
        if (mirrored(sbn)) Core.send(AppMsg.NotifRemoved(sbn.key))
    }

    /** Called on connect: the PC starts with an empty list. */
    fun resendAll() {
        val active = try { activeNotifications } catch (_: SecurityException) { null } ?: return
        active.sortedBy { it.postTime }.forEach { sbn -> toMsg(sbn)?.let(Core::send) }
        artKey = null // the PC may have lost it: send the cover again
        sendMedia()
    }

    private fun mirrored(sbn: StatusBarNotification): Boolean {
        val n = sbn.notification
        return sbn.packageName != packageName &&
            !sbn.isOngoing &&
            n.flags and Notification.FLAG_GROUP_SUMMARY == 0 &&
            // players already show on the PC as the media card; as notifications they toast on every track
            !n.extras.containsKey(Notification.EXTRA_MEDIA_SESSION) &&
            n.category != Notification.CATEGORY_TRANSPORT
    }

    private fun toMsg(sbn: StatusBarNotification): AppMsg? {
        if (!mirrored(sbn)) return null
        val n = sbn.notification
        val x = n.extras
        val title = x.getCharSequence(Notification.EXTRA_TITLE)?.toString().orEmpty()
        val lines = x.getCharSequenceArray(Notification.EXTRA_TEXT_LINES)?.joinToString(separator = "\n")
        val text = (x.getCharSequence(Notification.EXTRA_BIG_TEXT) ?: lines ?: x.getCharSequence(Notification.EXTRA_TEXT))?.toString().orEmpty()
        if (title.isBlank() && text.isBlank()) return null
        val actions = n.actions?.map { it.title?.toString().orEmpty() }.orEmpty()
        val reply = n.actions?.indexOfFirst { a -> a.remoteInputs?.any { it.allowFreeFormInput } == true }?.takeIf { it >= 0 }
        val conversation = n.category == Notification.CATEGORY_MESSAGE || x.containsKey(Notification.EXTRA_MESSAGES)
        return AppMsg.NotifPosted(PhoneNotif(
            sbn.key, sbn.packageName, appLabel(sbn.packageName), title, text.take(4000), sbn.postTime.toULong(),
            iconHash(sbn.packageName), actions, reply?.toUInt(), conversation,
        ))
    }

    private fun appLabel(pkg: String) = try {
        packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString()
    } catch (_: Exception) { pkg }

    /** App icon as a 64 px PNG, addressed by its BLAKE3 hash; the PC fetches it once per hash. */
    private fun iconHash(pkg: String): String? = iconByPkg.getOrPut(pkg) {
        try {
            val d = packageManager.getApplicationIcon(pkg)
            val bmp = Bitmap.createBitmap(64, 64, Bitmap.Config.ARGB_8888)
            d.setBounds(0, 0, 64, 64)
            d.draw(Canvas(bmp))
            val png = ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
            blake3Hex(png).also { icons[it] = png }
        } catch (_: Exception) { "" }
    }.takeIf { it.isNotEmpty() }

    /** Runs an action button; with [reply] it fills the action's RemoteInput first. */
    fun invoke(key: String, index: Int, reply: String?): Boolean {
        val sbn = activeNotifications.find { it.key == key } ?: return false
        val action = sbn.notification.actions?.getOrNull(index) ?: return false
        val fill = Intent()
        val inputs = action.remoteInputs
        if (reply != null && inputs != null) {
            val results = Bundle().apply { inputs.forEach { putCharSequence(it.resultKey, reply) } }
            RemoteInput.addResultsToIntent(inputs, fill, results)
        }
        return try {
            action.actionIntent.send(this, 0, fill)
            true
        } catch (_: Exception) { false }
    }

    fun dismiss(key: String) = cancelNotification(key)

    private fun pickMedia(sessions: List<MediaController>?) {
        media?.unregisterCallback(mediaCallback)
        // prefer the session that is playing; otherwise the most recent one
        media = sessions?.firstOrNull { it.playbackState?.state == PlaybackState.STATE_PLAYING } ?: sessions?.firstOrNull()
        media?.registerCallback(mediaCallback, main)
        sendMedia()
    }

    private var artKey: String? = null

    private fun sendMedia() {
        val c = media
        val m = c?.metadata
        sendArt(m)
        Core.send(AppMsg.Media(
            if (c == null || m == null) MediaInfo(false, "", "", "", false)
            else MediaInfo(
                true, appLabel(c.packageName),
                m.getString(MediaMetadata.METADATA_KEY_TITLE).orEmpty(),
                (m.getString(MediaMetadata.METADATA_KEY_ARTIST) ?: m.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST)).orEmpty(),
                c.playbackState?.state == PlaybackState.STATE_PLAYING,
            )
        ))
    }

    /** The cover once per track, as a JPEG of at most 300 px (empty: none). */
    private fun sendArt(m: MediaMetadata?) {
        val key = m?.let { it.getString(MediaMetadata.METADATA_KEY_TITLE) + "|" + it.getString(MediaMetadata.METADATA_KEY_ARTIST) }
        if (key == artKey) return
        artKey = key
        val bmp = m?.let { it.getBitmap(MediaMetadata.METADATA_KEY_ART) ?: it.getBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART) ?: it.getBitmap(MediaMetadata.METADATA_KEY_DISPLAY_ICON) }
        Core.io.launch {
            val jpeg = bmp?.let {
                val s = 300f / maxOf(it.width, it.height)
                val small = if (s < 1f) android.graphics.Bitmap.createScaledBitmap(it, (it.width * s).toInt().coerceAtLeast(1), (it.height * s).toInt().coerceAtLeast(1), true) else it
                java.io.ByteArrayOutputStream().also { o -> small.compress(android.graphics.Bitmap.CompressFormat.JPEG, 85, o) }.toByteArray()
            } ?: ByteArray(0)
            Core.send(AppMsg.MediaArt(jpeg))
        }
    }

    fun mediaCommand(cmd: MediaCmd) {
        val t = media?.transportControls ?: return
        when (cmd) {
            MediaCmd.TOGGLE -> if (media?.playbackState?.state == PlaybackState.STATE_PLAYING) t.pause() else t.play()
            MediaCmd.NEXT -> t.skipToNext()
            MediaCmd.PREVIOUS -> t.skipToPrevious()
        }
    }

    companion object {
        @Volatile var instance: NotifListener? = null
        private val iconByPkg = java.util.concurrent.ConcurrentHashMap<String, String>()
        private val icons = java.util.concurrent.ConcurrentHashMap<String, ByteArray>()

        fun icon(hash: String): ByteArray? = icons[hash]

        fun enabled(ctx: Context) = NotificationManagerCompat.getEnabledListenerPackages(ctx).contains(ctx.packageName)
    }
}
