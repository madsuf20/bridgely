package app.bridgely

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.BatteryManager
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.provider.Settings
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.json.JSONObject
import uniffi.bridgely_ffi.Bridge
import uniffi.bridgely_ffi.BridgeEvent
import uniffi.bridgely_ffi.BridgeException
import uniffi.bridgely_ffi.KeyStore
import uniffi.bridgely_ffi.Listener
import uniffi.bridgely_proto.AppMsg
import uniffi.bridgely_proto.Codec
import uniffi.bridgely_proto.DeviceStatus
import uniffi.bridgely_proto.InputEvent
import uniffi.bridgely_proto.MediaCmd
import uniffi.bridgely_proto.MediaInfo
import uniffi.bridgely_proto.NotifAction
import uniffi.bridgely_proto.PathKind
import java.io.ByteArrayOutputStream
import java.io.File
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.util.concurrent.Executors
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** JNI entry that hands the Android context to the Rust core (see crates/ffi). */
object NativeInit {
    init { System.loadLibrary("bridgely_ffi") }
    external fun initAndroid(context: Context)
}

/** The node key at rest, sealed with an AES-GCM key that never leaves the Android Keystore. */
object Keys : KeyStore {
    private const val ALIAS = "bridgely_node_key"

    private fun key(): SecretKey {
        val ks = java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        )
        return gen.generateKey()
    }

    override fun protect(data: ByteArray): ByteArray = guard {
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(Cipher.ENCRYPT_MODE, key())
        c.iv + c.doFinal(data)
    }

    override fun unprotect(data: ByteArray): ByteArray = guard {
        val c = Cipher.getInstance("AES/GCM/NoPadding")
        c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, data, 0, 12))
        c.doFinal(data, 12, data.size - 12)
    }

    private fun guard(f: () -> ByteArray): ByteArray = try { f() } catch (e: Exception) {
        throw BridgeException.Failed("Keystore: ${e.message}")
    }
}

data class LogLine(val time: String, val text: String, val incoming: Boolean, val error: Boolean = false)

/** A clipboard text or file that went between the devices, newest first in [UiState.history]. */
data class HistoryItem(val clip: Boolean, val text: String, val incoming: Boolean, val time: Long, val uri: String? = null) {
    fun json(): JSONObject = JSONObject().put("clip", clip).put("text", text).put("incoming", incoming).put("time", time).put("uri", uri)

    companion object {
        fun from(o: JSONObject) = HistoryItem(o.getBoolean("clip"), o.getString("text"), o.getBoolean("incoming"), o.getLong("time"),
            o.optString("uri").takeIf { it.isNotEmpty() && it != "null" })
    }
}

/** What the PC reported about itself; the wallpaper is kept on disk for when it is offline. */
data class PcInfo(val battery: Int = -1, val charging: Boolean = false, val wallpaper: Bitmap? = null)

data class UiState(
    val started: Boolean = false,
    val online: Boolean = false,
    val connected: String? = null,
    val peers: List<String> = emptyList(),
    val id: String = "",
    val log: List<LogLine> = emptyList(),
    val pcMedia: MediaInfo? = null,
    val pc: PcInfo = PcInfo(),
    val history: List<HistoryItem> = emptyList(),
    /** When the PC was last connected (ms), 0 if never. */
    val lastSeen: Long = 0,
    val ringing: Boolean = false,
    /** Set while a pairing waits for the OTP shown on the other device. */
    val otpRequest: OtpRequest? = null,
    /** Set while this phone hosts a pairing: the OTP to show. */
    val otpShow: Pair<String, String>? = null,
    /** Sending this phone's screen to the PC. */
    val mirroring: Boolean = false,
    /** Cover of what plays on the PC. */
    val pcArt: Bitmap? = null,
    /** How the link to the PC runs (LAN, USB, internet, relay). */
    val path: PathKind? = null,
    /** File transfers in progress, newest first. */
    val transfers: List<Transfer> = emptyList(),
)

data class Transfer(val id: ULong, val name: String, val progress: Float, val incoming: Boolean)

data class OtpRequest(val peer: String, val attemptsLeft: Int)

/** The PC screen (remote desktop) as it arrives: JPEG frames, or H.264 of this size shown by PcVideo. */
data class PcScreen(val frame: Bitmap? = null, val status: String = "", val videoW: Int = 0, val videoH: Int = 0)

/** Process-wide owner of the Rust node. The foreground service keeps the process alive. */
object Core {
    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()
    private val _pcScreen = MutableStateFlow(PcScreen())
    val pcScreen: StateFlow<PcScreen> = _pcScreen.asStateFlow()

    lateinit var app: Context
        private set
    @Volatile var bridge: Bridge? = null
        private set
    private val main = Handler(Looper.getMainLooper())
    val io = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    /** Core events are handled here, one at a time and in order, off the Rust threads. */
    private val events = Executors.newSingleThreadExecutor { Thread(it, "bridgely-events") }

    /** Last clipboard text sent or received; equal content is never sent back (no echo loop). */
    @Volatile var lastClip = ""

    const val MESSAGES_CHANNEL = "messages"
    const val TRANSFERS_CHANNEL = "transfers"

    @Synchronized
    fun start(context: Context) {
        if (bridge != null) return
        app = context.applicationContext
        Lang.load(app)
        NotificationManagerCompat.from(app).createNotificationChannels(listOf(
            NotificationChannel(MESSAGES_CHANNEL, t("Pesan dari PC"), NotificationManager.IMPORTANCE_HIGH),
            NotificationChannel(TRANSFERS_CHANNEL, t("Transfer file"), NotificationManager.IMPORTANCE_LOW),
        ))
        NativeInit.initAndroid(app)
        val name = Settings.Global.getString(app.contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL
        outgoingDir().deleteRecursively()
        try {
            bridge = Bridge(
                File(app.filesDir, "node").path,
                File(app.cacheDir, "incoming").path,
                name,
                true,
                Keys,
                object : Listener {
                    override fun onEvent(event: BridgeEvent) {
                        events.execute {
                            try { handle(event) } catch (e: Exception) { note("Galat: ${e.message}", incoming = true, error = true) }
                        }
                    }
                },
            )
            _state.update { it.copy(started = true) }
            loadSaved()
            // battery level and charging go to the PC as they change
            app.registerReceiver(object : BroadcastReceiver() {
                override fun onReceive(c: Context, i: Intent) {
                    val b = battery(i)
                    if (b != lastBattery) { lastBattery = b; sendStatus() }
                }
            }, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
            Phone.watchCalls(app)
            PhoneCtl.watch(app)
            refresh()
        } catch (e: Exception) {
            note("Gagal memulai: ${e.message}", incoming = false, error = true)
        }
    }

    private fun refresh() {
        val b = bridge ?: return
        _state.update { it.copy(peers = b.peers().map { p -> p.name }, id = b.id(), connected = b.connectedPeer()) }
    }

    fun note(text: String, incoming: Boolean, error: Boolean = false) {
        android.util.Log.println(if (error) android.util.Log.WARN else android.util.Log.INFO, "Bridgely", text)
        val line = LogLine(LocalTime.now().format(DateTimeFormatter.ofPattern("HH:mm")), text, incoming, error)
        _state.update { it.copy(log = (it.log + line).takeLast(200)) }
    }

    fun send(msg: AppMsg): Boolean = bridge?.send(msg) ?: false

    /** Answer to a request the phone cannot serve (missing permission and the like). */
    fun failed(what: String, reason: String) {
        send(AppMsg.Failed(what, reason))
    }

    private fun handle(e: BridgeEvent) {
        when (e) {
            is BridgeEvent.Online -> _state.update { it.copy(online = true) }
            is BridgeEvent.Paired -> {
                _state.update { it.copy(otpRequest = null, otpShow = null) }
                note("Pairing berhasil dengan ${e.peer}", incoming = true)
            }
            is BridgeEvent.PairOtp -> _state.update { it.copy(otpShow = e.peer to e.code) }
            is BridgeEvent.PairOtpEnd -> _state.update { it.copy(otpShow = null) }
            is BridgeEvent.OtpRequired -> _state.update { it.copy(otpRequest = OtpRequest(e.peer, e.attemptsLeft.toInt())) }
            is BridgeEvent.Connected -> {
                _state.update { it.copy(connected = e.peer) }
                note("Tersambung ke ${e.peer}", incoming = true)
                sendState()
                // ask the PC to resend too: what it sent while links were being swapped may be lost
                send(AppMsg.Sync)
            }
            is BridgeEvent.Disconnected -> {
                _state.update { it.copy(connected = null, pcMedia = null, pcArt = null, path = null, lastSeen = System.currentTimeMillis()) }
                prefs().edit().putLong("lastSeen", System.currentTimeMillis()).apply()
                note("Terputus dari ${e.peer}", incoming = true)
                Mirror.stop(app)
                PcVideo.stop()
                _pcScreen.value = PcScreen(status = t("Terputus"))
            }
            is BridgeEvent.App -> onApp(e.msg)
            is BridgeEvent.FileOffer -> bridge?.answerFile(e.id, true)
            is BridgeEvent.FileReceived -> {
                transferDone(e.id, e.name, t("Diterima di Download/Bridgely"))
                publishDownload(File(e.path))
            }
            is BridgeEvent.FileSent -> {
                transferDone(e.id, e.name, t("Terkirim ke PC"))
                note("File terkirim: ${e.name}", incoming = false)
                addHistory(HistoryItem(clip = false, text = e.name, incoming = false, time = System.currentTimeMillis()))
            }
            is BridgeEvent.FileFailed -> {
                transferDone(e.id, e.name, t("Gagal") + ": " + e.reason)
                note("File ${e.name} gagal: ${e.reason}", incoming = e.incoming, error = true)
            }
            is BridgeEvent.FileProgress -> transferProgress(e.id, e.name, e.done, e.total, e.incoming)
            is BridgeEvent.Path -> _state.update { it.copy(path = e.kind) }
            is BridgeEvent.ScreenStarted -> {
                val f = e.format
                if (f.codec == Codec.H264) {
                    PcVideo.start(f.width.toInt(), f.height.toInt())
                    _pcScreen.value = PcScreen(videoW = f.width.toInt(), videoH = f.height.toInt())
                } else {
                    PcVideo.stop()
                    _pcScreen.update { it.copy(status = "", videoW = 0, videoH = 0) }
                }
            }
            is BridgeEvent.ScreenFrame -> {
                if (_pcScreen.value.videoW > 0) PcVideo.frame(e.flags.toInt(), e.data, e.tsUs.toLong())
                // older PCs send standalone JPEGs; a frame that fails to decode is just skipped
                else BitmapFactory.decodeByteArray(e.data, 0, e.data.size)?.let { bmp -> _pcScreen.update { it.copy(frame = bmp) } }
            }
            is BridgeEvent.ScreenEnded -> {
                PcVideo.stop()
                _pcScreen.update { PcScreen(status = t("Layar PC berhenti")) }
            }
            is BridgeEvent.Error -> {
                // a failed pairing must not leave the OTP dialog open
                if (e.message.contains("pairing", ignoreCase = true)) _state.update { it.copy(otpRequest = null) }
                note(e.message, incoming = true, error = true)
            }
        }
        refresh()
    }

    /** Feature messages from the PC. */
    private fun onApp(m: AppMsg) {
        val listener = NotifListener.instance
        when (m) {
            is AppMsg.Sync -> sendState()
            is AppMsg.Text -> {
                note(m.text, incoming = true)
                notifyMessage(m.text)
            }
            is AppMsg.Clipboard -> if (m.mime == "text/plain") {
                val text = String(m.data, Charsets.UTF_8)
                main.post {
                    lastClip = text
                    addHistory(HistoryItem(clip = true, text = text, incoming = true, time = System.currentTimeMillis()))
                    // setPrimaryClip is allowed from the background; only reading is restricted
                    app.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Bridgely", text))
                }
            }
            is AppMsg.DeviceStatus -> _state.update { it.copy(pc = it.pc.copy(battery = m.status.battery, charging = m.status.charging)) }
            is AppMsg.Wallpaper -> {
                File(app.filesDir, "pc_wallpaper.jpg").writeBytes(m.jpeg)
                BitmapFactory.decodeByteArray(m.jpeg, 0, m.jpeg.size)?.let { bmp -> _state.update { it.copy(pc = it.pc.copy(wallpaper = bmp)) } }
            }
            is AppMsg.Media -> _state.update { it.copy(pcMedia = m.media.takeIf { it.active }) }
            is AppMsg.MediaArt -> {
                val art = if (m.jpeg.isEmpty()) null else BitmapFactory.decodeByteArray(m.jpeg, 0, m.jpeg.size)
                _state.update { it.copy(pcArt = art) }
            }
            is AppMsg.PhoneControl -> main.post { PhoneCtl.apply(app, m.action) }
            is AppMsg.NotifInvoke -> main.post {
                when (val a = m.action) {
                    is NotifAction.Dismiss -> listener?.dismiss(m.key)
                    is NotifAction.Button -> listener?.invoke(m.key, a.index.toInt(), null)
                    is NotifAction.Reply -> {
                        val ok = listener?.invoke(m.key, a.index.toInt(), a.text) == true
                        note(if (ok) t("Balasan dari PC terkirim") else t("Balasan dari PC gagal: notifikasi sudah hilang"), incoming = true, error = !ok)
                    }
                }
            }
            is AppMsg.IconRequest -> NotifListener.icon(m.hash)?.let { send(AppMsg.Icon(m.hash, it)) }
            is AppMsg.MediaCommand -> main.post { listener?.mediaCommand(m.cmd) }
            is AppMsg.Ring -> main.post {
                if (!m.on) Ringer.stop(app) else try {
                    Ringer.start(app)
                    _state.update { it.copy(ringing = true) }
                    note(t("PC membunyikan HP ini"), incoming = true)
                } catch (e: Exception) {
                    note("Gagal membunyikan HP: ${e.message}", incoming = true, error = true)
                }
            }
            // control only while the user is knowingly sharing the screen (consented this session)
            is AppMsg.Touch -> when {
                !MirrorService.running -> failed(t("Kontrol HP"), t("Layar HP tidak sedang ditampilkan"))
                else -> ControlService.instance?.handle(m.event) ?: failed(t("Kontrol HP"), t("Aktifkan layanan aksesibilitas Bridgely di HP"))
            }
            is AppMsg.ScreenRequest -> if (m.start) Mirror.request(app, m.maxSize.toInt(), m.fps.toInt()) else Mirror.stop(app)
            is AppMsg.ScreenStopped -> {
                PcVideo.stop()
                _pcScreen.value = PcScreen(status = m.reason)
            }
            is AppMsg.SmsThreadsRequest -> Phone.sendThreads(app)
            is AppMsg.SmsMessagesRequest -> Phone.sendMessages(app, m.threadId)
            is AppMsg.SmsSend -> Phone.sendSms(app, m.address, m.text)
            is AppMsg.PhotosRequest -> Phone.sendPhotos(app, m.limit.toInt())
            is AppMsg.PhotoGet -> Phone.sendPhoto(app, m.id)
            is AppMsg.CallLogRequest -> Phone.sendCallLog(app, m.limit.toInt())
            is AppMsg.CallCommand -> Phone.callCommand(app, m.cmd)
            is AppMsg.Dial -> Phone.dial(app, m.number)
            is AppMsg.LockScreen -> ControlService.instance?.lock()
            is AppMsg.Failed -> note("${m.what}: ${m.reason}", incoming = true, error = true)
            // PC-side messages (input for the PC, phone data from a PC) are not for us
            else -> {}
        }
    }

    /** Everything the PC shows about the phone, sent on connect and when it asks. */
    private fun sendState() {
        NotifListener.instance?.resendAll()
        sendStatus()
        send(AppMsg.PhoneControls(PhoneCtl.state(app)))
        io.launch { wallpaperJpeg()?.let { send(AppMsg.Wallpaper(it)) } }
    }

    private var lastBattery: Pair<Int, Boolean>? = null

    private fun battery(i: Intent?): Pair<Int, Boolean> {
        val level = i?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = i?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val plugged = (i?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0) != 0
        return (if (level < 0) -1 else level * 100 / scale) to plugged
    }

    private fun sendStatus() {
        val (level, charging) = battery(app.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED)))
        send(AppMsg.DeviceStatus(DeviceStatus(level, charging)))
    }

    /** Home screen wallpaper, 720 px tall JPEG; null without "all files access" on Android 14+. */
    fun wallpaperJpeg(): ByteArray? = try {
        val d = android.app.WallpaperManager.getInstance(app).drawable ?: throw IllegalStateException()
        val h = 720
        val w = (h * d.intrinsicWidth.toFloat() / d.intrinsicHeight.coerceAtLeast(1)).toInt().coerceIn(1, 2000)
        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        d.setBounds(0, 0, w, h)
        d.draw(android.graphics.Canvas(bmp))
        ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.JPEG, 80, it) }.toByteArray()
    } catch (_: Exception) { null }

    fun resendWallpaper() = io.launch { wallpaperJpeg()?.let { send(AppMsg.Wallpaper(it)) } }

    fun stopRinging() = Ringer.stop(app)

    fun ringingStopped() = _state.update { it.copy(ringing = false) }

    fun setMirroring(on: Boolean) = _state.update { it.copy(mirroring = on) }

    private fun prefs() = app.getSharedPreferences("bridgely", Context.MODE_PRIVATE)
    private fun historyFile() = File(app.filesDir, "history.json")

    private fun loadSaved() {
        val history = try {
            val a = org.json.JSONArray(historyFile().readText())
            List(a.length()) { HistoryItem.from(a.getJSONObject(it)) }
        } catch (_: Exception) { emptyList() }
        val wall = File(app.filesDir, "pc_wallpaper.jpg").takeIf { it.exists() }?.let { BitmapFactory.decodeFile(it.path) }
        _state.update { it.copy(history = history, lastSeen = prefs().getLong("lastSeen", 0), pc = it.pc.copy(wallpaper = wall)) }
    }

    @Synchronized
    private fun addHistory(item: HistoryItem) {
        _state.update { it.copy(history = (listOf(item) + it.history).take(100)) }
        saveHistory()
    }

    @Synchronized
    fun removeHistory(item: HistoryItem) {
        _state.update { it.copy(history = it.history - item) }
        saveHistory()
    }

    private fun saveHistory() {
        val a = org.json.JSONArray()
        state.value.history.forEach { a.put(it.json()) }
        historyFile().writeText(a.toString())
    }

    fun lockPc() {
        send(AppMsg.LockScreen)
        note(t("Mengunci PC"), incoming = false)
    }

    fun mediaCommand(cmd: MediaCmd) = send(AppMsg.MediaCommand(cmd))

    fun input(event: InputEvent) = send(AppMsg.Input(event))

    /** Remote desktop: ask the PC to start or stop sending its screen. */
    fun pcScreen(on: Boolean) {
        if (on) _pcScreen.value = PcScreen(status = t("Menghubungi PC…"))
        // H.264 from the PC: full HD at 30 fps costs less than the 12 fps JPEG stream did
        send(AppMsg.ScreenRequest(on, 1920u, 30u))
    }

    fun pair(code: String) = guarded { bridge?.pairWith(code.trim()); note(t("Menghubungkan untuk pairing…"), incoming = false) }

    fun pairCode(): String? = bridge?.pairCode()

    fun forget(name: String) {
        guarded { bridge?.forget(name); note("$name dilupakan", incoming = false) }
        refresh()
    }

    fun submitOtp(code: String) {
        _state.update { it.copy(otpRequest = null) }
        guarded { bridge?.submitOtp(code) }
    }

    fun cancelOtp() = _state.update { it.copy(otpRequest = null, otpShow = null) }

    private fun guarded(f: () -> Unit) = try { f() } catch (e: BridgeException.Failed) {
        note(e.v1, incoming = false, error = true)
    }

    fun sendText(text: String) {
        send(AppMsg.Text(text))
        note(text, incoming = false)
    }

    fun sendClipboard(text: String) {
        if (text.isEmpty() || bridge == null) return
        lastClip = text
        send(AppMsg.Clipboard("text/plain", text.toByteArray(), System.currentTimeMillis().toULong()))
        addHistory(HistoryItem(clip = true, text = text, incoming = false, time = System.currentTimeMillis()))
        note("Clipboard dikirim (${text.length} karakter)", incoming = false)
    }

    /** Content URIs are copied to a cache file first: the core sends from a filesystem path. */
    fun sendUris(context: Context, uris: List<Uri>): Job? {
        val b = bridge ?: return null
        val resolver = context.applicationContext.contentResolver
        return io.launch {
            for (uri in uris) {
                try {
                    val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                        if (it.moveToFirst()) it.getString(0) else null
                    } ?: uri.lastPathSegment ?: "file"
                    val file = File(File(outgoingDir(), System.nanoTime().toString()).apply { mkdirs() }, File(name).name)
                    resolver.openInputStream(uri)!!.use { input -> file.outputStream().use { input.copyTo(it) } }
                    b.sendFile(file.path)
                    note("Mengirim $name", incoming = false)
                } catch (e: Exception) {
                    note("Gagal membaca file: ${e.message}", incoming = false, error = true)
                }
            }
        }
    }

    fun outgoingDir() = File(app.cacheDir, "outgoing")

    /** Moves a received file from the core's cache folder into Download/Bridgely. */
    private fun publishDownload(file: File) {
        try {
            val values = ContentValues().apply {
                put(MediaStore.Downloads.DISPLAY_NAME, file.name)
                put(MediaStore.Downloads.RELATIVE_PATH, Environment.DIRECTORY_DOWNLOADS + "/Bridgely")
                put(MediaStore.Downloads.IS_PENDING, 1)
            }
            val resolver = app.contentResolver
            val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)!!
            resolver.openOutputStream(uri)!!.use { out -> file.inputStream().use { it.copyTo(out) } }
            resolver.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
            file.delete()
            addHistory(HistoryItem(clip = false, text = file.name, incoming = true, time = System.currentTimeMillis(), uri = uri.toString()))
            note("File disimpan: Download/Bridgely/${file.name}", incoming = true)
        } catch (e: Exception) {
            note("File diterima tapi gagal disimpan ke Download: ${e.message} (tersimpan di ${file.path})", incoming = true, error = true)
        }
    }

    private val progressShownAt = HashMap<ULong, Long>()

    /** In-app progress and a progress notification, updated at most twice a second. */
    private fun transferProgress(id: ULong, name: String, done: ULong, total: ULong, incoming: Boolean) {
        val p = if (total == 0uL) 0f else (done.toDouble() / total.toDouble()).toFloat()
        val now = System.currentTimeMillis()
        if (now - (progressShownAt[id] ?: 0L) < 500 && p < 1f) return
        progressShownAt[id] = now
        val item = Transfer(id, name, p, incoming)
        _state.update { s -> s.copy(transfers = listOf(item) + s.transfers.filter { it.id != id }) }
        val n = NotificationCompat.Builder(app, TRANSFERS_CHANNEL)
            .setSmallIcon(R.drawable.ic_link)
            .setContentTitle(t(if (incoming) t("Menerima dari PC") else t("Mengirim ke PC")))
            .setContentText(name)
            .setProgress(1000, (p * 1000).toInt(), false)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setContentIntent(BridgelyService.openAppIntent(app))
            .build()
        try { NotificationManagerCompat.from(app).notify(TRANSFER_NOTIF + id.toInt(), n) } catch (_: SecurityException) {}
    }

    private fun transferDone(id: ULong, name: String, result: String) {
        val shown = progressShownAt.remove(id) != null
        _state.update { s -> s.copy(transfers = s.transfers.filter { it.id != id }) }
        if (!shown) return // too quick to have had a progress notification
        val n = NotificationCompat.Builder(app, TRANSFERS_CHANNEL)
            .setSmallIcon(R.drawable.ic_link)
            .setContentTitle(name)
            .setContentText(result)
            .setAutoCancel(true)
            .setSilent(true)
            .setContentIntent(BridgelyService.openAppIntent(app))
            .build()
        try { NotificationManagerCompat.from(app).notify(TRANSFER_NOTIF + id.toInt(), n) } catch (_: SecurityException) {}
    }

    private const val TRANSFER_NOTIF = 20_000

    private fun notifyMessage(text: String) {
        val nm = NotificationManagerCompat.from(app)
        if (!nm.areNotificationsEnabled()) return
        val n = NotificationCompat.Builder(app, MESSAGES_CHANNEL)
            .setSmallIcon(R.drawable.ic_link)
            .setContentTitle(state.value.connected ?: "Bridgely")
            .setContentText(text)
            .setAutoCancel(true)
            .setContentIntent(BridgelyService.openAppIntent(app))
            .build()
        try {
            nm.notify(text.hashCode(), n)
        } catch (_: SecurityException) { /* permission revoked meanwhile */ }
    }

}
