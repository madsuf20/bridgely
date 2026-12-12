package app.bridgely

import android.Manifest
import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.ContentUris
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.net.Uri
import android.os.Bundle
import android.provider.CallLog
import android.provider.ContactsContract
import android.provider.MediaStore
import android.provider.Telephony
import android.telecom.TelecomManager
import android.telephony.SmsManager
import android.telephony.TelephonyManager
import android.util.Size
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import uniffi.bridgely_proto.AppMsg
import uniffi.bridgely_proto.CallCmd
import uniffi.bridgely_proto.CallEntry
import uniffi.bridgely_proto.CallInfo
import uniffi.bridgely_proto.CallKind
import uniffi.bridgely_proto.CallPhase
import uniffi.bridgely_proto.Photo
import uniffi.bridgely_proto.SmsMessage
import uniffi.bridgely_proto.SmsThread
import java.io.ByteArrayOutputStream
import java.io.File

/** Messages, photos and calls for the PC's tabs. Each request answers with data or with Failed. */
object Phone {
    val PERMISSIONS = arrayOf(
        Manifest.permission.READ_SMS, Manifest.permission.SEND_SMS, Manifest.permission.READ_CONTACTS,
        Manifest.permission.READ_CALL_LOG, Manifest.permission.READ_PHONE_STATE, Manifest.permission.ANSWER_PHONE_CALLS,
        Manifest.permission.CALL_PHONE, Manifest.permission.READ_MEDIA_IMAGES,
    )

    fun missing(ctx: Context) = PERMISSIONS.filter { ctx.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }

    private fun has(ctx: Context, vararg p: String) = p.all { ctx.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }

    /** Runs [f] on the IO pool when the permissions are there; otherwise tells the PC why not. */
    private fun serve(ctx: Context, what: String, vararg perms: String, f: () -> Unit) {
        if (!has(ctx, *perms)) return Core.failed(what, t("Izin belum diberikan di HP (buka Bridgely di HP)"))
        Core.io.launch {
            try { f() } catch (e: Exception) { Core.failed(what, e.message ?: e.toString()) }
        }
    }

    private val names = java.util.concurrent.ConcurrentHashMap<String, String>()

    private fun contactName(ctx: Context, number: String): String? {
        if (number.isBlank() || !has(ctx, Manifest.permission.READ_CONTACTS)) return null
        names[number]?.let { return it.ifEmpty { null } }
        val uri = Uri.withAppendedPath(ContactsContract.PhoneLookup.CONTENT_FILTER_URI, Uri.encode(number))
        val name = try {
            ctx.contentResolver.query(uri, arrayOf(ContactsContract.PhoneLookup.DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            }
        } catch (_: Exception) { null }
        names[number] = name.orEmpty()
        return name
    }

    // ------------------------------------------------------------------ SMS

    fun sendThreads(ctx: Context) = serve(ctx, t("Pesan"), Manifest.permission.READ_SMS) {
        val seen = HashSet<Long>()
        val threads = ArrayList<SmsThread>()
        ctx.contentResolver.query(
            Telephony.Sms.CONTENT_URI,
            arrayOf(Telephony.Sms.THREAD_ID, Telephony.Sms.ADDRESS, Telephony.Sms.BODY, Telephony.Sms.DATE, Telephony.Sms.READ),
            null, null, "${Telephony.Sms.DATE} DESC",
        )?.use { c ->
            var rows = 0
            while (c.moveToNext() && threads.size < 100 && rows++ < 5000) {
                val id = c.getLong(0)
                if (!seen.add(id)) continue
                val address = c.getString(1).orEmpty()
                threads += SmsThread(id, address, contactName(ctx, address), c.getString(2).orEmpty().take(200), c.getLong(3).toULong(), c.getInt(4) == 0)
            }
        }
        Core.send(AppMsg.SmsThreads(threads))
    }

    fun sendMessages(ctx: Context, threadId: Long) = serve(ctx, t("Pesan"), Manifest.permission.READ_SMS) {
        val list = ArrayList<SmsMessage>()
        ctx.contentResolver.query(
            Telephony.Sms.CONTENT_URI,
            arrayOf(Telephony.Sms._ID, Telephony.Sms.BODY, Telephony.Sms.DATE, Telephony.Sms.TYPE),
            "${Telephony.Sms.THREAD_ID} = ?", arrayOf(threadId.toString()), "${Telephony.Sms.DATE} DESC",
        )?.use { c ->
            while (c.moveToNext() && list.size < 300) {
                list += SmsMessage(c.getLong(0), c.getString(1).orEmpty(), c.getLong(2).toULong(), c.getInt(3) != Telephony.Sms.MESSAGE_TYPE_INBOX)
            }
        }
        Core.send(AppMsg.SmsMessages(threadId, list.reversed()))
    }

    fun sendSms(ctx: Context, address: String, text: String) = serve(ctx, t("Kirim SMS"), Manifest.permission.SEND_SMS) {
        require(address.isNotBlank() && text.isNotBlank()) { t("nomor atau pesan kosong") }
        val sms = ctx.getSystemService(SmsManager::class.java)
        sms.sendMultipartTextMessage(address, null, sms.divideMessage(text), null, null)
        Core.note("SMS ke $address dikirim dari PC", incoming = true)
        // the system stores sent messages for us; give it a moment, then refresh the PC's view
        Core.io.launch {
            delay(1500)
            sendThreads(ctx)
            threadOf(ctx, address)?.let { sendMessages(ctx, it) }
        }
    }

    private fun threadOf(ctx: Context, address: String): Long? = try {
        Telephony.Threads.getOrCreateThreadId(ctx, address)
    } catch (_: Exception) { null }

    // ------------------------------------------------------------------ photos

    private fun images() = MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL)

    fun sendPhotos(ctx: Context, limit: Int) = serve(ctx, t("Foto"), Manifest.permission.READ_MEDIA_IMAGES) {
        val list = ArrayList<Photo>()
        ctx.contentResolver.query(
            images(),
            arrayOf(MediaStore.Images.Media._ID, MediaStore.Images.Media.DISPLAY_NAME, MediaStore.Images.Media.DATE_ADDED, MediaStore.Images.Media.SIZE),
            null, null, "${MediaStore.Images.Media.DATE_ADDED} DESC",
        )?.use { c ->
            var bytes = 0
            // one message must stay under the 4 MiB frame limit
            while (c.moveToNext() && list.size < limit.coerceIn(1, 200) && bytes < 3_000_000) {
                val id = c.getLong(0)
                val thumb = try {
                    val raw = ctx.contentResolver.loadThumbnail(ContentUris.withAppendedId(images(), id), Size(256, 256), null)
                    // loadThumbnail may return more than asked for
                    val k = 256f / maxOf(raw.width, raw.height)
                    val bmp = if (k < 1f) Bitmap.createScaledBitmap(raw, (raw.width * k).toInt().coerceAtLeast(1), (raw.height * k).toInt().coerceAtLeast(1), true) else raw
                    ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.JPEG, 70, it) }.toByteArray()
                } catch (_: Exception) { continue }
                bytes += thumb.size
                list += Photo(id, c.getString(1).orEmpty(), c.getLong(2).toULong() * 1000u, c.getLong(3).toULong(), thumb)
            }
        }
        Core.send(AppMsg.Photos(list))
    }

    fun sendPhoto(ctx: Context, id: Long) = serve(ctx, t("Foto"), Manifest.permission.READ_MEDIA_IMAGES) {
        val uri = ContentUris.withAppendedId(images(), id)
        val name = ctx.contentResolver.query(uri, arrayOf(MediaStore.Images.Media.DISPLAY_NAME), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        } ?: "foto_$id.jpg"
        val file = File(File(Core.outgoingDir(), System.nanoTime().toString()).apply { mkdirs() }, File(name).name)
        ctx.contentResolver.openInputStream(uri)!!.use { input -> file.outputStream().use { input.copyTo(it) } }
        Core.bridge?.sendFile(file.path)
    }

    // ------------------------------------------------------------------ calls

    fun sendCallLog(ctx: Context, limit: Int) = serve(ctx, t("Panggilan"), Manifest.permission.READ_CALL_LOG) {
        val list = ArrayList<CallEntry>()
        ctx.contentResolver.query(
            CallLog.Calls.CONTENT_URI,
            arrayOf(CallLog.Calls.NUMBER, CallLog.Calls.CACHED_NAME, CallLog.Calls.TYPE, CallLog.Calls.DATE, CallLog.Calls.DURATION),
            null, null, "${CallLog.Calls.DATE} DESC",
        )?.use { c ->
            while (c.moveToNext() && list.size < limit.coerceIn(1, 500)) {
                val kind = when (c.getInt(2)) {
                    CallLog.Calls.OUTGOING_TYPE -> CallKind.OUTGOING
                    CallLog.Calls.MISSED_TYPE -> CallKind.MISSED
                    CallLog.Calls.REJECTED_TYPE, CallLog.Calls.BLOCKED_TYPE -> CallKind.REJECTED
                    else -> CallKind.INCOMING
                }
                val number = c.getString(0).orEmpty()
                list += CallEntry(number, c.getString(1)?.takeIf { it.isNotBlank() } ?: contactName(ctx, number), kind, c.getLong(3).toULong(), c.getLong(4).toUInt())
            }
        }
        Core.send(AppMsg.CallLog(list))
    }

    private var lastNumber = ""

    /** Ringing / in call / idle to the PC. The number needs READ_CALL_LOG (it arrives in a second broadcast). */
    @Suppress("DEPRECATION")
    fun watchCalls(ctx: Context) {
        ctx.registerReceiver(object : BroadcastReceiver() {
            override fun onReceive(c: Context, i: Intent) {
                i.getStringExtra(TelephonyManager.EXTRA_INCOMING_NUMBER)?.let { lastNumber = it }
                val phase = when (i.getStringExtra(TelephonyManager.EXTRA_STATE)) {
                    TelephonyManager.EXTRA_STATE_RINGING -> CallPhase.RINGING
                    TelephonyManager.EXTRA_STATE_OFFHOOK -> CallPhase.ACTIVE
                    else -> CallPhase.ENDED
                }
                Core.send(AppMsg.Call(CallInfo(lastNumber, contactName(c, lastNumber), phase)))
                if (phase == CallPhase.ENDED) lastNumber = ""
            }
        }, IntentFilter(TelephonyManager.ACTION_PHONE_STATE_CHANGED))
    }

    @SuppressLint("MissingPermission") // checked by serve()
    @Suppress("DEPRECATION")
    fun callCommand(ctx: Context, cmd: CallCmd) = serve(ctx, t("Panggilan"), Manifest.permission.ANSWER_PHONE_CALLS) {
        val telecom = ctx.getSystemService(TelecomManager::class.java)
        when (cmd) {
            CallCmd.ANSWER -> telecom.acceptRingingCall()
            CallCmd.REJECT, CallCmd.END -> telecom.endCall()
        }
    }

    @SuppressLint("MissingPermission") // checked by serve()
    fun dial(ctx: Context, number: String) = serve(ctx, t("Panggil"), Manifest.permission.CALL_PHONE) {
        val clean = number.filter { it.isDigit() || it in "+*#" }
        require(clean.isNotEmpty()) { t("nomor kosong") }
        ctx.getSystemService(TelecomManager::class.java).placeCall(Uri.fromParts("tel", clean, null), Bundle())
    }
}
