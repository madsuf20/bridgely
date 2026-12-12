//! UI language. Strings are written in Indonesian; English comes from this table, keyed by the
//! Indonesian text (the Slint side asks through the `T` global). A missing entry shows Indonesian.
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static EN: AtomicBool = AtomicBool::new(false);

pub fn set_english(on: bool) {
    EN.store(on, Ordering::Relaxed);
}

pub fn english() -> bool {
    EN.load(Ordering::Relaxed)
}

/// English of `id` (Indonesian), or `id` itself.
pub fn en(id: &str) -> &str {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| DICT.iter().copied().collect()).get(id).copied().unwrap_or(id)
}

/// `&'static` form of `tr` for table entries.
pub fn en_if(id: &'static str) -> &'static str {
    if english() {
        static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
        MAP.get_or_init(|| DICT.iter().copied().collect()).get(id).copied().unwrap_or(id)
    } else {
        id
    }
}

pub fn tr(id: &str) -> String {
    if english() { en(id) } else { id }.to_string()
}

/// `tr` of a template with `{}` placeholders, filled in order.
pub fn trf(id: &str, args: &[&str]) -> String {
    let mut out = tr(id);
    for a in args {
        out = out.replacen("{}", a, 1);
    }
    out
}

const DICT: &[(&str, &str)] = &[
    // ---- window
    (" mengendalikan PC ini?", " control this PC?"),
    ("6 digit", "6 digits"),
    ("Akhiri", "End"),
    ("Aplikasi terbaru", "Recent apps"),
    ("Aplikasi yang dibisukan", "Muted apps"),
    ("Atau salin kode ini ke ponsel:", "Or copy this code to the phone:"),
    ("Atau seret file ke jendela ini", "Or drag files onto this window"),
    ("Bahasa", "Language"),
    ("Bahasa aplikasi", "App language"),
    ("Banner notifikasi", "Notification banners"),
    ("Batal", "Cancel"),
    ("Belum ada perangkat tepercaya.", "No trusted devices yet."),
    ("Belum ada pesan (perlu izin SMS di ponsel)", "No messages yet (needs SMS permission on the phone)"),
    ("Belum ada pesan. Pesan dari aplikasi Bridgely di ponsel juga muncul di sini.", "No messages yet. Messages from the Bridgely app on the phone show up here too."),
    ("Belum ada ponsel", "No phone yet"),
    ("Belum dipasangkan", "Not paired"),
    ("Beranda", "Home"),
    ("Berbagi", "Share"),
    ("Berhenti", "Stop"),
    ("Berikutnya", "Next"),
    ("Berjalan di baki sistem saat masuk", "Runs in the system tray when you sign in"),
    ("Bridgely untuk Windows", "Bridgely for Windows"),
    ("Buka", "Open"),
    ("Buka Bridgely di ponsel, pilih Pindai QR, lalu arahkan ke kode ini. Kode berlaku 5 menit dan sekali pakai.", "Open Bridgely on the phone, choose Scan QR and point it at this code. The code works once, for 5 minutes."),
    ("Bunyi", "Sound"),
    ("Bunyikan ponsel", "Ring phone"),
    ("Cari kontak", "Search contacts"),
    ("Cari pesan", "Search messages"),
    ("File dari ponsel tepercaya langsung disimpan ke Unduhan\\Bridgely", "Files from trusted phones are saved straight to Downloads\\Bridgely"),
    ("Foto", "Photos"),
    ("Foto berikutnya", "Next photo"),
    ("Foto sebelumnya", "Previous photo"),
    ("Gelap", "Dark"),
    ("Getar", "Vibrate"),
    ("Hapus semua", "Clear all"),
    ("Hentikan", "Stop"),
    ("Ikuti Windows", "Use Windows setting"),
    ("Izinkan", "Allow"),
    ("Izinkan ", "Allow "),
    ("Jawab", "Answer"),
    ("Ke: nomor telepon", "To: phone number"),
    ("Kembali", "Back"),
    ("Kembali ke foto", "Back to photos"),
    ("Ketik pesan", "Type a message"),
    ("Kirim", "Send"),
    ("Kirim file", "Send files"),
    ("Kirim file ke ponsel", "Send files to the phone"),
    ("Kirim pesan", "Send a message"),
    ("Kirim pesan ke ponsel", "Send a message to the phone"),
    ("Kontrol dari ponsel", "Control from the phone"),
    ("Kontrol ponsel", "Phone control"),
    ("Layar ponsel", "Phone screen"),
    ("Lupakan", "Forget"),
    ("Matikan notifikasi ", "Turn off notifications from "),
    ("Memuat status ponsel…", "Loading phone status…"),
    ("Menutup jendela menyembunyikannya ke baki sistem", "Closing the window hides it in the system tray"),
    ("Menyinkronkan dari ponsel", "Syncing from the phone"),
    ("Mode dering", "Ringer mode"),
    ("Muat ulang", "Reload"),
    ("Muat ulang dari ponsel", "Reload from the phone"),
    ("Mulai", "Start"),
    ("Mulai bersama Windows", "Start with Windows"),
    ("Musik di ponsel", "Music on the phone"),
    ("Notifikasi", "Notifications"),
    ("Notifikasi ponsel akan muncul di sini", "Phone notifications will show up here"),
    ("Notifikasinya tidak ditampilkan", "Their notifications are hidden"),
    ("Nyalakan lagi", "Turn back on"),
    ("Opsi", "Options"),
    ("Otomatis memakai jalur tercepat: kabel USB (debugging USB, perlu adb), lalu LAN, lalu internet langsung atau relay", "Uses the fastest path by itself: USB cable (USB debugging, needs adb), then LAN, then direct internet or relay"),
    ("Panggil lewat ponsel", "Call through the phone"),
    ("Panggilan", "Calls"),
    ("Pengaturan", "Settings"),
    ("Perangkat", "Devices"),
    ("Pesan", "Messages"),
    ("Pesan baru", "New message"),
    ("Pesan ke ", "Message to "),
    ("Pilih percakapan", "Choose a conversation"),
    ("Ponsel belum tersambung", "Phone not connected"),
    ("Ponsel boleh menggerakkan mouse, mengetik, mengunci PC, dan melihat layar PC. Tiap ponsel minta izin sekali; saat dipakai, tanda di atas layar selalu tampil.", "The phone may move the mouse, type, lock the PC and see its screen. Each phone asks once; while in use, a sign at the top of the screen is always shown."),
    ("Ponsel ini akan bisa melihat layar, menggerakkan mouse, mengetik, dan mengunci PC. Selama dipakai, tanda di atas layar selalu tampil dan bisa dihentikan kapan saja. Izin bisa dicabut di Pengaturan.", "This phone will be able to see the screen, move the mouse, type and lock the PC. While in use, a sign at the top of the screen is always shown and can stop it at any time. You can take the permission back in Settings."),
    ("Punya kode dari ponsel?", "Have a code from the phone?"),
    ("Pusat kontrol", "Control center"),
    ("Putar musik atau video di ponsel", "Play music or video on the phone"),
    ("Putar/jeda", "Play/pause"),
    ("Riwayat panggilan akan muncul di sini. Lakukan panggilan untuk memulai.", "Call history will show up here. Make a call to get started."),
    ("Salin kode", "Copy code"),
    ("Sambung", "Connect"),
    ("Sambungkan ponsel", "Connect a phone"),
    ("Sambungkan ponsel untuk melihat foto", "Connect the phone to see photos"),
    ("Sambungkan ponsel untuk melihat pesan", "Connect the phone to see messages"),
    ("Sambungkan ponsel untuk mengatur Wi-Fi, hotspot, senter dan lainnya dari sini", "Connect the phone to switch Wi-Fi, hotspot, the flashlight and more from here"),
    ("Sebelumnya", "Previous"),
    ("Senyap", "Silent"),
    ("Simpan sebagai…", "Save as…"),
    ("Sinkron clipboard", "Clipboard sync"),
    ("Tambah perangkat", "Add device"),
    ("Tampilan aplikasi", "App appearance"),
    ("Tampilkan", "Show"),
    ("Tampilkan di folder", "Show in folder"),
    ("Tampilkan layar ponsel di sini dan kendalikan dengan mouse dan keyboard. Ponsel akan meminta izin merekam layar; kontrol butuh layanan aksesibilitas Bridgely di ponsel.", "Show the phone screen here and drive it with mouse and keyboard. The phone will ask to record its screen; control needs the Bridgely accessibility service on the phone."),
    ("Tampilkan notifikasi ponsel sebagai banner Windows", "Show phone notifications as Windows banners"),
    ("Teks dan link dikirim langsung ke aplikasi Bridgely di ponsel", "Text and links go straight to the Bridgely app on the phone"),
    ("Teks yang disalin di satu perangkat bisa ditempel di perangkat lain", "Text copied on one device can be pasted on the other"),
    ("Tema", "Theme"),
    ("Tempel kode dari ponsel", "Paste the code from the phone"),
    ("Tentang", "About"),
    ("Terang", "Light"),
    ("Terbaru", "Recent"),
    ("Terima file otomatis", "Accept files automatically"),
    ("Tersambung", "Connected"),
    ("Tetap berjalan saat ditutup", "Keep running when closed"),
    ("Tidak ada", "None"),
    ("Tidak ada foto (perlu izin foto di ponsel)", "No photos (needs photo permission on the phone)"),
    ("Tidak ada notifikasi baru", "No new notifications"),
    ("Tidak ada yang diputar", "Nothing playing"),
    ("Tidak tersambung", "Not connected"),
    ("Tolak", "Decline"),
    ("Tutup", "Close"),
    ("Tutup notifikasi", "Dismiss notification"),
    ("Umum", "General"),
    ("Verifikasi", "Verify"),
    ("Volume media", "Media volume"),
    ("Wi-Fi, Bluetooth, hotspot, data seluler dan lokasi hanya bisa diubah langsung dari ponsel di Android 10+: Bridgely membuka pengaturannya di ponsel. Dengan kabel USB (debugging USB) PC mengubah Wi-Fi, Bluetooth, data seluler dan lokasi langsung.", "Since Android 10, only the phone itself can switch Wi-Fi, Bluetooth, hotspot, mobile data and location: Bridgely opens the setting on the phone. Over a USB cable (USB debugging) the PC switches Wi-Fi, Bluetooth, mobile data and location directly."),
    ("ponsel", "phone"),
    // ---- control center tiles
    ("Data seluler", "Mobile data"),
    ("Senter", "Flashlight"),
    ("Jangan ganggu", "Do not disturb"),
    ("Lokasi", "Location"),
    ("Putar otomatis", "Auto-rotate"),
    // ---- Rust side
    ("{} tersambung", "{} connected"),
    ("Terpasang dengan {}", "Paired with {}"),
    ("Ketik kode ini di {} untuk menyelesaikan pairing.", "Type this code on {} to finish pairing."),
    ("Ketik kode 6 digit yang tampil di {}. Sisa percobaan: {}.", "Type the 6-digit code shown on {}. Attempts left: {}."),
    ("Kode verifikasi", "Verification code"),
    ("Masukkan kode verifikasi", "Enter the verification code"),
    ("File masuk", "Incoming file"),
    ("Terima", "Accept"),
    ("Menunggu jawaban", "Waiting for an answer"),
    ("File diterima", "File received"),
    ("Diterima", "Received"),
    ("Terkirim", "Sent"),
    ("Gagal", "Failed"),
    ("Menunggu gambar dari ponsel…", "Waiting for the picture from the phone…"),
    ("Layar ponsel berhenti.", "The phone screen stopped."),
    ("Dihentikan di PC", "Stopped on the PC"),
    ("Menunggu izin di PC…", "Waiting for permission on the PC…"),
    ("Panggilan masuk", "Incoming call"),
    ("Pesan dari", "Message from"),
    ("Balas", "Reply"),
    ("Menerima dari ponsel", "Receiving from the phone"),
    ("Mengirim ke ponsel", "Sending to the phone"),
    ("Ketik balasan", "Type a reply"),
    ("Menunggu ponsel…", "Waiting for the phone…"),
    ("Sambungan terputus.", "Disconnected."),
    ("{} foto terbaru", "{} recent photos"),
    ("Format foto ini tidak bisa ditampilkan; pakai Buka", "This photo format can't be shown; use Open"),
    ("Simpan foto", "Save photo"),
    ("Keluar", "Outgoing"),
    ("Tak terjawab", "Missed"),
    ("Ditolak", "Declined"),
    ("Nomor tidak dikenal", "Unknown number"),
    ("Panggilan masuk…", "Incoming call…"),
    ("Sedang berlangsung", "In progress"),
    ("Pesan dari {}: {}", "Message from {}: {}"),
    ("{} melihat dan mengendalikan PC ini", "{} is viewing and controlling this PC"),
    ("Layar PC ini sedang dilihat dari {}", "This PC's screen is being viewed from {}"),
    ("PC ini sedang dikendalikan dari {}", "This PC is being controlled from {}"),
    ("Buka Bridgely", "Open Bridgely"),
    ("Balasan terkirim", "Reply sent"),
    ("Memanggil {} lewat ponsel…", "Calling {} through the phone…"),
    ("Menunggu ponsel… setujui izin rekam layar di ponsel.", "Waiting for the phone… allow screen recording on the phone."),
    ("Kode disalin", "Code copied"),
    ("Gagal menyalin kode", "Couldn't copy the code"),
    ("Menghubungi ponsel…", "Contacting the phone…"),
    ("Ditolak di PC", "Declined on the PC"),
    ("Mulai bersama Windows: {}", "Start with Windows: {}"),
    ("Pengaturan tidak tersimpan: {}", "Settings not saved: {}"),
    ("Kirim ke ponsel", "Send to the phone"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_and_templates() {
        assert_eq!(en("Pengaturan"), "Settings");
        assert_eq!(en("tidak ada di tabel"), "tidak ada di tabel");
        set_english(true);
        assert_eq!(trf("Memanggil {} lewat ponsel…", &["123"]), "Calling 123 through the phone…");
        set_english(false);
        assert_eq!(trf("Memanggil {} lewat ponsel…", &["123"]), "Memanggil 123 lewat ponsel…");
    }

    /// Every string the window translates has an English entry (names and letters stay as they are).
    #[test]
    fn slint_strings_are_translated() {
        const SAME: &[&str] = &["ABC", "DEF", "GHI", "JKL", "MNO", "PQRS", "TUV", "WXYZ", "Bridgely", "English", "Bahasa Indonesia", "Smart connect", "File"];
        let ui = include_str!("../ui/app.slint");
        let missing: Vec<&str> = ui
            .split("T.tr(\"")
            .skip(1)
            .filter_map(|rest| rest.split("\")").next())
            .map(|k| k.replace("\\\\", "\\"))
            .filter(|k| !SAME.contains(&k.as_str()) && en(k) == k)
            .map(|k| Box::leak(k.into_boxed_str()) as &str)
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// Every entry appears once (a duplicate would hide a second, different translation).
    #[test]
    fn no_duplicate_keys() {
        let mut seen = std::collections::HashSet::new();
        let dups: Vec<_> = DICT.iter().filter(|(k, _)| !seen.insert(*k)).collect();
        assert!(dups.is_empty(), "{dups:?}");
    }
}
