package app.bridgely

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.Locale

/**
 * App language. Strings are written in Indonesian and looked up here for English; Compose
 * re-reads them when [en] changes, so switching needs no restart. Missing entries stay Indonesian.
 */
object Lang {
    var en by mutableStateOf(false)
        private set

    fun load(ctx: Context) {
        val saved = ctx.getSharedPreferences("bridgely", Context.MODE_PRIVATE).getString("lang", null)
        en = saved?.let { it == "en" } ?: (Locale.getDefault().language !in setOf("in", "id"))
    }

    fun set(ctx: Context, english: Boolean) {
        en = english
        ctx.getSharedPreferences("bridgely", Context.MODE_PRIVATE).edit().putString("lang", if (english) "en" else "id").apply()
    }

    val EN = mapOf(
        // home
        "Aktifkan layanan aksesibilitas \"Bridgely\" agar mouse dan keyboard PC bisa mengetuk dan mengetik di layar HP yang ditampilkan. " to
            "Turn on the \"Bridgely\" accessibility service so the PC's mouse and keyboard can tap and type on the phone screen it shows. ",
        "Jika tombolnya abu-abu: Info aplikasi Bridgely › ⋮ › Izinkan setelan terbatas." to "If the switch is greyed out: Bridgely app info › ⋮ › Allow restricted settings.",
        "Aktivitas" to "Activity",
        "Android hanya memberi wallpaper ke app dengan izin \"Akses semua file\". Bridgely memakainya hanya untuk membaca wallpaper." to
            "Android only gives the wallpaper to apps with \"All files access\". Bridgely uses it only to read the wallpaper.",
        "Arahkan kamera ke kode QR di Bridgely Windows." to "Point the camera at the QR code in Bridgely for Windows.",
        "Atau tampilkan kode HP ini untuk ditempel di PC" to "Or show this phone's code to paste on the PC",
        "Atau tempel kode pairing" to "Or paste a pairing code",
        "Bahasa" to "Language",
        "Balasan dari PC gagal: notifikasi sudah hilang" to "Reply from the PC failed: the notification is gone",
        "Balasan dari PC terkirim" to "Reply from the PC sent",
        "Batal" to "Cancel",
        "Baterai" to "Battery",
        "Belum ada aktivitas" to "No activity yet",
        "Belum ada clipboard atau file" to "No clipboard or files yet",
        "Belum ada perangkat" to "No devices yet",
        "Belum tersambung ke PC." to "Not connected to the PC.",
        "Berikutnya" to "Next",
        "Bridgely belum tersambung ke PC" to "Bridgely is not connected to the PC",
        "Buka" to "Open",
        "Buka akses notifikasi" to "Open notification access",
        "Buka aksesibilitas" to "Open accessibility",
        "Buka pengaturan baterai" to "Open battery settings",
        "Clipboard" to "Clipboard",
        "Clipboard dan file yang dikirim akan muncul di sini" to "Clipboard and files you send show up here",
        "Clipboard dikirim ke PC" to "Clipboard sent to the PC",
        "Clipboard kosong" to "Clipboard is empty",
        "Di Bridgely Windows, klik \"Buat kode pairing\" lalu pindai QR-nya. Setelah itu ketik OTP yang muncul di PC." to
            "In Bridgely for Windows, click \"Add device\" and scan its QR. Then type the OTP the PC shows.",
        "Disalin" to "Copied",
        "File diterima" to "Received files",
        "Foto" to "Photos",
        "Hapus dari riwayat" to "Remove from history",
        "Hentikan" to "Stop",
        "Hubungkan" to "Connect",
        "Hubungkan PC" to "Connect a PC",
        "Hubungkan PC lain" to "Connect another PC",
        "Hubungkan ke PC" to "Connect to a PC",
        "Izin belum diberikan di HP (buka Bridgely di HP)" to "Permission not granted on the phone (open Bridgely on the phone)",
        "Izin kamera dibutuhkan untuk memindai QR." to "Camera permission is needed to scan the QR.",
        "Izin rekam layar ditolak di HP" to "Screen recording was declined on the phone",
        "Izinkan" to "Allow",
        "Izinkan SMS, kontak, log panggilan, telepon, dan foto agar tab Pesan, Panggilan, dan Foto di PC terisi." to
            "Allow SMS, contacts, call log, phone and photos so the Messages, Calls and Photos tabs on the PC fill in.",
        "Izinkan akses notifikasi agar notifikasi, balasan, dan kontrol musik HP bisa dipakai dari PC." to
            "Allow notification access so the phone's notifications, replies and music controls work from the PC.",
        "Izinkan kamera" to "Allow camera",
        "Jeda" to "Pause",
        "Kembali" to "Back",
        "Kendalikan HP dari PC" to "Control the phone from the PC",
        "Kesalahan" to "Error",
        "Ketuk untuk menghentikan bunyi" to "Tap to stop the sound",
        "Ketuk untuk mengizinkan" to "Tap to allow",
        "Kirim SMS" to "Send SMS",
        "Kirim clipboard HP ke PC" to "Send the phone clipboard to the PC",
        "Kirim file" to "Send files",
        "Kirim pesan" to "Send message",
        "Kirim pesan ke PC" to "Send a message to the PC",
        "Kode pairing HP" to "Phone pairing code",
        "Kode verifikasi" to "Verification code",
        "Kontrol HP" to "Phone control",
        "Kontrol PC" to "PC control",
        "Kontrol PC (touchpad, keyboard & layar)" to "PC control (touchpad, keyboard & screen)",
        "Kunci PC" to "Lock PC",
        "Layar HP ditampilkan di PC" to "The phone screen is shown on the PC",
        "Layar HP tidak sedang ditampilkan" to "The phone screen is not being shown",
        "Layar PC" to "PC screen",
        "Layar PC berhenti" to "The PC screen stopped",
        "Lihat semua" to "See all",
        "Lupakan" to "Forget",
        "Masukkan OTP" to "Enter OTP",
        "Matikan optimasi baterai untuk Bridgely agar koneksi tidak diputus sistem." to "Turn off battery optimization for Bridgely so the system doesn't cut the connection.",
        "Menerima dari PC" to "Receiving from the PC",
        "Menghubungi PC…" to "Contacting the PC…",
        "Menghubungkan untuk pairing…" to "Connecting to pair…",
        "Mengirim ke PC" to "Sending to the PC",
        "Mengisi daya" to "Charging",
        "Mengunci PC" to "Locking the PC",
        "Menunggu PC…" to "Waiting for the PC…",
        "Menunggu layar PC…" to "Waiting for the PC screen…",
        "Menyiapkan jaringan…" to "Setting up the network…",
        "PC ingin menampilkan layar HP" to "The PC wants to show the phone screen",
        "PC membunyikan HP ini" to "The PC is ringing this phone",
        "PC sedang mencari HP ini" to "The PC is looking for this phone",
        "PC tepercaya" to "Trusted PCs",
        "Panggil" to "Call",
        "Panggilan" to "Calls",
        "Pesan" to "Messages",
        "Pesan & aktivitas" to "Messages & activity",
        "Pesan, panggilan & foto di PC" to "Messages, calls & photos on the PC",
        "Pilihan" to "Options",
        "Pindai QR" to "Scan QR",
        "Putar" to "Play",
        "Salin" to "Copy",
        "Sebelumnya" to "Previous",
        "Tampilkan layar PC" to "Show the PC screen",
        "Tampilkan notifikasi HP di PC" to "Show phone notifications on the PC",
        "Tampilkan touchpad" to "Show the touchpad",
        "Tampilkan kontrol" to "Show controls",
        "Tampilkan wallpaper HP di PC" to "Show the phone wallpaper on the PC",
        "Tanpa judul" to "Untitled",
        "Teks yang disalin di PC akan muncul di sini" to "Text copied on the PC shows up here",
        "Terakhir tersambung " to "Last connected ",
        "Terbaru" to "Recent",
        "Terputus" to "Disconnected",
        "Tersambung" to "Connected",
        "Tetap tersambung di background" to "Stay connected in the background",
        "Tidak ada aplikasi untuk membuka file ini" to "No app can open this file",
        "Tidak bisa memindai? Kembali dan tempel kode pairing secara manual." to "Can't scan? Go back and paste the pairing code by hand.",
        "Tutup" to "Close",
        "izin rekam layar tidak berlaku" to "the screen recording permission is no longer valid",
        "nomor atau pesan kosong" to "number or message is empty",
        "nomor kosong" to "number is empty",
        // remote
        "Geser 1 jari: gerakkan kursor · Ketuk: klik\nGeser 2 jari: scroll · Ketuk 2 jari: klik kanan" to
            "Slide 1 finger: move the pointer · Tap: click\nSlide 2 fingers: scroll · Tap with 2 fingers: right click",
        "Kiri" to "Left",
        "Tahan" to "Hold",
        "Kanan" to "Right",
        "Ketik ke PC" to "Type to the PC",
        // templates
        "Ketik kode ini di %s untuk menyelesaikan pairing." to "Type this code on %s to finish pairing.",
        "Dikirim ke %s" to "Sent to %s",
        "Disalin dari %s" to "Copied from %s",
        "Diterima dari %s" to "Received from %s",
        "Lupakan %s?" to "Forget %s?",
        "HP ini akan terputus dari %s dan harus dipasangkan ulang (QR + OTP) untuk tersambung lagi." to
            "This phone will be disconnected from %s and must be paired again (QR + OTP) to reconnect.",
        "Ketik OTP 6 angka yang tampil di %s." to "Type the 6-digit OTP shown on %s.",
        " OTP salah, sisa %d percobaan." to " Wrong OTP, %d attempts left.",
        "Diputar di PC" to "Playing on the PC",
        "Tersambung ke %s" to "Connected to %s",
        "Menunggu %s" to "Waiting for %s",
        // transfers, control center
        "Pesan dari PC" to "Messages from the PC",
        "Transfer file" to "File transfers",
        "Diterima di Download/Bridgely" to "Received in Download/Bridgely",
        "Terkirim ke PC" to "Sent to the PC",
        "Gagal" to "Failed",
        "Kontrol ponsel" to "Phone control",
        "Izin belum diberikan di ponsel" to "Permission not granted on the phone",
        "dibuka di ponsel; ubah di sana" to "opened on the phone; switch it there",
        "buka pengaturan ponsel untuk mengubahnya" to "open the phone's settings to switch it",
        "Jangan ganggu" to "Do not disturb",
        "Putar otomatis" to "Auto-rotate",
        "Data seluler" to "Mobile data",
        "Lokasi" to "Location",
    )
}

/** The current language's text for `id` (written in Indonesian). */
fun t(id: String): String = if (Lang.en) Lang.EN[id]?.takeIf { it.isNotEmpty() } ?: id else id
