package app.bridgely

import android.app.NotificationManager
import android.bluetooth.BluetoothManager
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.database.ContentObserver
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.location.LocationManager
import android.media.AudioManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.telephony.TelephonyManager
import uniffi.bridgely_proto.AppMsg
import uniffi.bridgely_proto.ControlAction
import uniffi.bridgely_proto.ControlState
import uniffi.bridgely_proto.QuickToggle
import uniffi.bridgely_proto.RingerMode
import uniffi.bridgely_proto.ToggleState

/**
 * The phone's quick settings, switched from the PC (control center). What Android lets an app
 * change is changed directly (flashlight, do not disturb, volume, ringer, rotation); Wi-Fi,
 * Bluetooth, hotspot, mobile data and location only the user may switch since Android 10, so
 * for those the matching settings panel opens on the phone.
 */
object PhoneCtl {
    private val main = Handler(Looper.getMainLooper())
    @Volatile private var torchOn = false
    private var torchId: String? = null
    private var watching = false

    private val sendLater = Runnable { Core.send(AppMsg.PhoneControls(state(Core.app))) }

    /** Sends the state now and whenever one of the settings changes (debounced). */
    fun watch(ctx: Context) {
        main.post {
            if (watching) return@post
            watching = true
            val cam = ctx.getSystemService(CameraManager::class.java)
            torchId = try {
                cam.cameraIdList.firstOrNull { cam.getCameraCharacteristics(it).get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true }
            } catch (_: Exception) { null }
            cam.registerTorchCallback(object : CameraManager.TorchCallback() {
                override fun onTorchModeChanged(cameraId: String, enabled: Boolean) {
                    if (cameraId == torchId) { torchOn = enabled; changed() }
                }
            }, main)
            val filter = IntentFilter().apply {
                addAction(WifiManager.WIFI_STATE_CHANGED_ACTION)
                addAction("android.bluetooth.adapter.action.STATE_CHANGED")
                addAction("android.net.wifi.WIFI_AP_STATE_CHANGED")
                addAction(LocationManager.MODE_CHANGED_ACTION)
                addAction(NotificationManager.ACTION_INTERRUPTION_FILTER_CHANGED)
                addAction(AudioManager.RINGER_MODE_CHANGED_ACTION)
                addAction("android.media.VOLUME_CHANGED_ACTION")
                addAction("android.intent.action.ANY_DATA_STATE")
            }
            ctx.registerReceiver(object : BroadcastReceiver() {
                override fun onReceive(c: Context, i: Intent) = changed()
            }, filter, Context.RECEIVER_EXPORTED)
            ctx.contentResolver.registerContentObserver(Settings.System.getUriFor(Settings.System.ACCELEROMETER_ROTATION), false,
                object : ContentObserver(main) { override fun onChange(selfChange: Boolean) = changed() })
        }
    }

    private fun changed() {
        if (Core.state.value.connected == null) return
        main.removeCallbacks(sendLater)
        main.postDelayed(sendLater, 300)
    }

    fun state(ctx: Context): ControlState {
        val toggles = mutableListOf<ToggleState>()
        fun add(what: QuickToggle, on: () -> Boolean) {
            try { toggles += ToggleState(what, on()) } catch (_: Exception) { /* not readable here: tile left out */ }
        }
        val wifi = ctx.getSystemService(WifiManager::class.java)
        add(QuickToggle.WIFI) { wifi.isWifiEnabled }
        add(QuickToggle.BLUETOOTH) { ctx.getSystemService(BluetoothManager::class.java).adapter?.isEnabled == true }
        add(QuickToggle.HOTSPOT) { hotspotOn(wifi) }
        add(QuickToggle.MOBILE_DATA) { ctx.getSystemService(TelephonyManager::class.java).isDataEnabled }
        if (torchId != null) add(QuickToggle.TORCH) { torchOn }
        val nm = ctx.getSystemService(NotificationManager::class.java)
        add(QuickToggle.DO_NOT_DISTURB) { nm.currentInterruptionFilter > NotificationManager.INTERRUPTION_FILTER_ALL }
        add(QuickToggle.LOCATION) { ctx.getSystemService(LocationManager::class.java).isLocationEnabled }
        add(QuickToggle.ROTATION) { Settings.System.getInt(ctx.contentResolver, Settings.System.ACCELEROMETER_ROTATION, 0) == 1 }
        val am = ctx.getSystemService(AudioManager::class.java)
        val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
        val volume = (am.getStreamVolume(AudioManager.STREAM_MUSIC) * 100 / max).toUByte()
        val ringer = when (am.ringerMode) {
            AudioManager.RINGER_MODE_SILENT -> RingerMode.SILENT
            AudioManager.RINGER_MODE_VIBRATE -> RingerMode.VIBRATE
            else -> RingerMode.NORMAL
        }
        return ControlState(toggles, volume, ringer)
    }

    /** Hidden API, readable on most phones; a phone that blocks it simply shows the tile off. */
    private fun hotspotOn(wifi: WifiManager): Boolean = try {
        wifi.javaClass.getMethod("isWifiApEnabled").invoke(wifi) as Boolean
    } catch (_: Exception) { false }

    fun apply(ctx: Context, a: ControlAction) {
        try {
            when (a) {
                is ControlAction.Toggle -> toggle(ctx, a.what, a.on)
                is ControlAction.Volume -> {
                    val am = ctx.getSystemService(AudioManager::class.java)
                    val max = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC)
                    am.setStreamVolume(AudioManager.STREAM_MUSIC, (a.percent.toInt() * max + 50) / 100, 0)
                }
                is ControlAction.Ringer -> {
                    val am = ctx.getSystemService(AudioManager::class.java)
                    am.ringerMode = when (a.mode) {
                        RingerMode.NORMAL -> AudioManager.RINGER_MODE_NORMAL
                        RingerMode.VIBRATE -> AudioManager.RINGER_MODE_VIBRATE
                        RingerMode.SILENT -> AudioManager.RINGER_MODE_SILENT
                    }
                }
            }
        } catch (e: SecurityException) {
            Core.failed(t("Kontrol ponsel"), t("Izin belum diberikan di ponsel"))
        } catch (e: Exception) {
            Core.failed(t("Kontrol ponsel"), e.message ?: e.javaClass.simpleName)
        }
        changed()
        main.postDelayed(::changed, 1500) // some settings report late (Wi-Fi, data)
    }

    private fun toggle(ctx: Context, what: QuickToggle, on: Boolean) {
        when (what) {
            QuickToggle.TORCH -> torchId?.let { ctx.getSystemService(CameraManager::class.java).setTorchMode(it, on) }
            QuickToggle.DO_NOT_DISTURB -> {
                val nm = ctx.getSystemService(NotificationManager::class.java)
                if (nm.isNotificationPolicyAccessGranted) {
                    nm.setInterruptionFilter(if (on) NotificationManager.INTERRUPTION_FILTER_PRIORITY else NotificationManager.INTERRUPTION_FILTER_ALL)
                } else open(ctx, Intent(Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS), "Jangan ganggu")
            }
            QuickToggle.ROTATION -> {
                if (Settings.System.canWrite(ctx)) Settings.System.putInt(ctx.contentResolver, Settings.System.ACCELEROMETER_ROTATION, if (on) 1 else 0)
                else open(ctx, Intent(Settings.ACTION_MANAGE_WRITE_SETTINGS, Uri.parse("package:${ctx.packageName}")), "Putar otomatis")
            }
            QuickToggle.WIFI -> open(ctx, Intent(Settings.Panel.ACTION_WIFI), "Wi-Fi")
            QuickToggle.BLUETOOTH -> open(ctx, Intent(Settings.ACTION_BLUETOOTH_SETTINGS), "Bluetooth")
            QuickToggle.MOBILE_DATA -> open(ctx, Intent(Settings.Panel.ACTION_INTERNET_CONNECTIVITY), "Data seluler")
            QuickToggle.LOCATION -> open(ctx, Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS), "Lokasi")
            QuickToggle.HOTSPOT -> open(ctx, Intent().setComponent(ComponentName("com.android.settings", "com.android.settings.TetherSettings")), "Hotspot",
                fallback = Intent(Settings.ACTION_WIRELESS_SETTINGS))
        }
    }

    /** Opens a settings screen on the phone for what only the user may switch, and tells the PC. */
    private fun open(ctx: Context, intent: Intent, what: String, fallback: Intent? = null) {
        // the accessibility service, when on, may start activities from the background
        val starter: Context = ControlService.instance ?: ctx
        val opened = listOfNotNull(intent, fallback).any {
            try { starter.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); true } catch (_: Exception) { false }
        }
        Core.failed(t(what), t(if (opened) "dibuka di ponsel; ubah di sana" else "buka pengaturan ponsel untuk mengubahnya"))
    }
}
