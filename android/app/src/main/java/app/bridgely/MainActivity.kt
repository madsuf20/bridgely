package app.bridgely

import android.Manifest
import android.app.DownloadManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.Settings
import android.text.format.DateUtils
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.painter.Painter
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning

class MainActivity : ComponentActivity() {
    override fun onResume() {
        super.onResume()
        Ringer.stop(this) // opening the app means the phone was found
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        BridgelyService.start(this)
        setContent { BridgelyTheme { BridgelyScreen() } }
    }
}

@Composable
fun BridgelyTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val ctx = LocalContext.current
    // Material You: wallpaper-based colors on Android 12+
    val scheme = when {
        Build.VERSION.SDK_INT >= 31 && dark -> dynamicDarkColorScheme(ctx)
        Build.VERSION.SDK_INT >= 31 -> dynamicLightColorScheme(ctx)
        dark -> darkColorScheme()
        else -> lightColorScheme()
    }
    MaterialTheme(colorScheme = scheme, content = content)
}

/** Material 3 section card on the tonal surface container. */
@Composable
fun Section(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    Card(modifier, shape = RoundedCornerShape(24.dp), colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainer)) { content() }
}

private enum class Screen(val title: String) { Home(""), Recent("Terbaru"), Clipboard("Clipboard"), Messages("Pesan & aktivitas"), Pair("Hubungkan PC"), Remote("Kontrol PC"), Desktop("Layar PC") }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BridgelyScreen() {
    val s by Core.state.collectAsStateWithLifecycle()
    val ctx = LocalContext.current
    var screen by rememberSaveable { mutableStateOf(Screen.Home) }
    BackHandler(screen != Screen.Home) { screen = Screen.Home }

    // both are granted in system settings, so re-check whenever the user comes back
    var notifAccess by remember { mutableStateOf(NotifListener.enabled(ctx)) }
    var fileAccess by remember { mutableStateOf(Environment.isExternalStorageManager()) }
    var controlAccess by remember { mutableStateOf(ControlService.enabled(ctx)) }
    var missing by remember { mutableStateOf(Phone.missing(ctx)) }
    val phonePermissions = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { missing = Phone.missing(ctx) }
    LifecycleResumeEffect(Unit) {
        notifAccess = NotifListener.enabled(ctx)
        controlAccess = ControlService.enabled(ctx)
        missing = Phone.missing(ctx)
        val nowFiles = Environment.isExternalStorageManager()
        if (nowFiles && !fileAccess) Core.resendWallpaper()
        fileAccess = nowFiles
        onPauseOrDispose {}
    }
    val notifPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(Unit) {
        if (Build.VERSION.SDK_INT >= 33) notifPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
    }
    val pickFiles = rememberLauncherForActivityResult(ActivityResultContracts.GetMultipleContents()) { uris: List<Uri> ->
        if (uris.isNotEmpty()) Core.sendUris(ctx, uris)
    }
    fun scanQr() {
        val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
        GmsBarcodeScanning.getClient(ctx, options).startScan()
            .addOnSuccessListener { it.rawValue?.let(Core::pair); screen = Screen.Home }
    }
    // a new trusted PC means the pairing finished: back to home
    var knownPeers by remember { mutableStateOf(s.peers.size) }
    LaunchedEffect(s.peers.size) {
        if (s.peers.size > knownPeers && screen == Screen.Pair) screen = Screen.Home
        knownPeers = s.peers.size
    }
    // a first pairing replaces the home screen; afterwards it is reached from the + button
    val current = if (s.peers.isEmpty() && screen == Screen.Home) Screen.Pair else screen

    s.otpRequest?.let { OtpDialog(it) }
    s.otpShow?.let { (peer, code) ->
        AlertDialog(
            onDismissRequest = {},
            title = { Text("Kode verifikasi") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text("Ketik kode ini di $peer untuk menyelesaikan pairing.")
                    Text(code.chunked(3).joinToString(" "), style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.SemiBold)
                }
            },
            confirmButton = { TextButton(onClick = Core::cancelOtp) { Text("Tutup") } },
        )
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(if (current == Screen.Home) "Bridgely" else current.title, fontWeight = FontWeight.SemiBold) },
                navigationIcon = {
                    if (screen != Screen.Home) IconButton(onClick = { screen = Screen.Home }) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Kembali")
                    }
                },
                actions = {
                    if (current == Screen.Home) IconButton(onClick = { screen = Screen.Pair }) {
                        Icon(Icons.Filled.Add, contentDescription = "Hubungkan PC lain")
                    }
                },
            )
        },
    ) { pad ->
        if (current == Screen.Remote) {
            RemoteScreen(pad, s.connected != null)
            return@Scaffold
        }
        if (current == Screen.Desktop) {
            DesktopScreen(pad, s.connected != null)
            return@Scaffold
        }
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = pad.calculateTopPadding(), bottom = pad.calculateBottomPadding() + 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (s.ringing) item { RingingBanner() }
            when (current) {
                Screen.Home -> {
                    item { PcHero(s) }
                    item {
                        Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                            val on = s.connected != null
                            ActionTile(Icons.Filled.Lock, "Kunci PC", on, Modifier.weight(1f), Core::lockPc)
                            ActionTile(Icons.AutoMirrored.Filled.Send, "Kirim file", on, Modifier.weight(1f)) { pickFiles.launch("*/*") }
                        }
                    }
                    s.pcMedia?.let { m -> item { PcMediaCard(m) } }
                    if (!notifAccess) item {
                        HintCard("Tampilkan notifikasi HP di PC",
                            "Izinkan akses notifikasi agar notifikasi, balasan, dan kontrol musik HP bisa dipakai dari PC.",
                            "Buka akses notifikasi", Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
                    }
                    if (!fileAccess) item {
                        HintCard("Tampilkan wallpaper HP di PC",
                            "Android hanya memberi wallpaper ke app dengan izin \"Akses semua file\". Bridgely memakainya hanya untuk membaca wallpaper.",
                            "Izinkan", Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${ctx.packageName}")))
                    }
                    if (missing.isNotEmpty()) item {
                        Section(Modifier.fillMaxWidth()) {
                            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text("Pesan, panggilan & foto di PC", style = MaterialTheme.typography.titleMedium)
                                Text("Izinkan SMS, kontak, log panggilan, telepon, dan foto agar tab Pesan, Panggilan, dan Foto di PC terisi.",
                                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                FilledTonalButton(onClick = { phonePermissions.launch(missing.toTypedArray()) }) { Text("Izinkan") }
                            }
                        }
                    }
                    if (!controlAccess) item {
                        HintCard("Kendalikan HP dari PC",
                            "Aktifkan layanan aksesibilitas \"Bridgely\" agar mouse dan keyboard PC bisa mengetuk dan mengetik di layar HP yang ditampilkan. " +
                                "Jika tombolnya abu-abu: Info aplikasi Bridgely › ⋮ › Izinkan setelan terbatas.",
                            "Buka aksesibilitas", Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
                    }
                    if (s.connected == null) item {
                        HintCard("Tetap tersambung di background",
                            "Matikan optimasi baterai untuk Bridgely agar koneksi tidak diputus sistem.",
                            "Buka pengaturan baterai", Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
                    }
                    item { RecentCard(s, onMore = { screen = Screen.Recent }) }
                    item { NavRow(painterResource(R.drawable.ic_laptop), "Layar PC (remote desktop)") { screen = Screen.Desktop } }
                    item { NavRow(painterResource(R.drawable.ic_laptop), "Kontrol PC (touchpad & keyboard)") { screen = Screen.Remote } }
                    item { NavRow(painterResource(R.drawable.ic_folder), "File diterima") { openDownloads(ctx) } }
                    item { NavRow(painterResource(R.drawable.ic_clip), "Clipboard") { screen = Screen.Clipboard } }
                    item { NavRow(painterResource(R.drawable.ic_chat), "Pesan & aktivitas") { screen = Screen.Messages } }
                }
                Screen.Recent -> {
                    if (s.history.isEmpty()) item { EmptyText("Belum ada clipboard atau file") }
                    items(s.history) { HistoryRow(it, pcName(s)) }
                }
                Screen.Clipboard -> {
                    item {
                        Button(onClick = { sendClipboard(ctx) }, enabled = s.connected != null, modifier = Modifier.fillMaxWidth()) {
                            Icon(painterResource(R.drawable.ic_clip), contentDescription = null)
                            Spacer(Modifier.width(8.dp))
                            Text("Kirim clipboard HP ke PC")
                        }
                    }
                    val clips = s.history.filter { it.clip }
                    if (clips.isEmpty()) item { EmptyText("Teks yang disalin di PC akan muncul di sini") }
                    items(clips) { HistoryRow(it, pcName(s)) }
                }
                Screen.Messages -> {
                    if (s.connected != null) item { MessageCard() }
                    item { ActivityCard(s.log) }
                }
                Screen.Remote, Screen.Desktop -> {} // drawn outside the list
                Screen.Pair -> {
                    item { PairCard(s.peers.isEmpty(), ::scanQr) }
                    if (s.peers.isNotEmpty()) item { TrustedCard(s) }
                }
            }
        }
    }
}

private fun pcName(s: UiState) = s.connected ?: s.peers.firstOrNull() ?: "PC"

private fun sendClipboard(ctx: Context) {
    // the activity has focus here, so reading the clipboard is allowed
    val clip = ctx.getSystemService(ClipboardManager::class.java).primaryClip
    Core.sendClipboard(clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(ctx)?.toString().orEmpty())
}

private fun openDownloads(ctx: Context) {
    ctx.startActivity(Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}

@Composable
private fun EmptyText(text: String) {
    Text(text, Modifier.fillMaxWidth().padding(24.dp), color = MaterialTheme.colorScheme.onSurfaceVariant,
        style = MaterialTheme.typography.bodyMedium)
}

@Composable
private fun RingingBanner() {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer), shape = RoundedCornerShape(24.dp)) {
        Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 12.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("PC sedang mencari HP ini", Modifier.weight(1f), style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.onErrorContainer)
            Button(onClick = Core::stopRinging) { Text("Hentikan") }
        }
    }
}

/** The PC as a laptop showing its wallpaper, with name, network and battery (Link to Windows style). */
@Composable
private fun PcHero(s: UiState) {
    val c = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Box(
            Modifier.width(230.dp).aspectRatio(16f / 10f).clip(RoundedCornerShape(topStart = 10.dp, topEnd = 10.dp))
                .background(c.outline).padding(5.dp).clip(RoundedCornerShape(5.dp)).background(c.surfaceContainerHighest),
            contentAlignment = Alignment.Center,
        ) {
            val wall = s.pc.wallpaper
            if (wall != null) Image(wall.asImageBitmap(), contentDescription = null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize())
            else Icon(painterResource(R.drawable.ic_laptop), contentDescription = null, tint = c.onSurfaceVariant, modifier = Modifier.size(48.dp))
        }
        Box(Modifier.width(280.dp).height(6.dp).clip(RoundedCornerShape(bottomStart = 6.dp, bottomEnd = 6.dp)).background(c.outline))
        Spacer(Modifier.height(16.dp))
        Text(pcName(s), style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold,
            modifier = Modifier.semantics { heading() })
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(top = 4.dp)) {
            if (s.connected != null) {
                Icon(painterResource(R.drawable.ic_wifi), contentDescription = "Tersambung", modifier = Modifier.size(18.dp))
                if (s.pc.battery >= 0) {
                    Icon(painterResource(if (s.pc.charging) R.drawable.ic_bolt else R.drawable.ic_battery),
                        contentDescription = if (s.pc.charging) "Mengisi daya" else "Baterai", modifier = Modifier.size(18.dp))
                    Text("${s.pc.battery}%", style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
        Text(
            when {
                s.connected != null -> "Tersambung"
                s.lastSeen > 0 -> "Terakhir tersambung " + DateUtils.getRelativeTimeSpanString(s.lastSeen, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS)
                s.online -> "Menunggu PC…"
                else -> "Menyiapkan jaringan…"
            },
            style = MaterialTheme.typography.bodyMedium, color = c.onSurfaceVariant, modifier = Modifier.padding(top = 2.dp),
        )
    }
}

@Composable
private fun ActionTile(icon: ImageVector, label: String, enabled: Boolean, modifier: Modifier, onClick: () -> Unit) {
    Column(modifier, horizontalAlignment = Alignment.CenterHorizontally) {
        Surface(
            onClick = onClick, enabled = enabled, shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surfaceContainer,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
            modifier = Modifier.fillMaxWidth().height(64.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(icon, contentDescription = label,
                    tint = if (enabled) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f))
            }
        }
        Text(label, Modifier.padding(top = 8.dp), style = MaterialTheme.typography.bodyLarge)
    }
}

@Composable
private fun RecentCard(s: UiState, onMore: () -> Unit) {
    Section(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(vertical = 12.dp)) {
            Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Terbaru", Modifier.weight(1f).semantics { heading() }, style = MaterialTheme.typography.titleMedium)
                if (s.history.size > 3) TextButton(onClick = onMore) { Text("Lihat semua") }
            }
            if (s.history.isEmpty()) EmptyText("Clipboard dan file yang dikirim akan muncul di sini")
            s.history.take(3).forEach { HistoryRow(it, pcName(s), inCard = true) }
        }
    }
}

@Composable
private fun HistoryRow(item: HistoryItem, pc: String, inCard: Boolean = false) {
    val ctx = LocalContext.current
    var menu by remember { mutableStateOf(false) }
    val c = MaterialTheme.colorScheme
    val body: @Composable () -> Unit = {
        Row(Modifier.fillMaxWidth().clickable { open(ctx, item) }.padding(start = 20.dp, end = 4.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(if (item.clip) R.drawable.ic_clip else R.drawable.ic_file), contentDescription = null, tint = c.onSurfaceVariant)
            Column(Modifier.weight(1f).padding(start = 16.dp)) {
                Text(item.text.replace('\n', ' '), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
                val what = when {
                    !item.incoming -> "Dikirim ke $pc"
                    item.clip -> "Disalin dari $pc"
                    else -> "Diterima dari $pc"
                }
                Text("$what · " + DateUtils.getRelativeTimeSpanString(item.time, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS),
                    style = MaterialTheme.typography.bodySmall, color = c.onSurfaceVariant, maxLines = 1)
            }
            Box {
                IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, contentDescription = "Pilihan") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text(if (item.clip) "Salin" else "Buka") }, onClick = { menu = false; open(ctx, item) })
                    DropdownMenuItem(text = { Text("Hapus dari riwayat") }, onClick = { menu = false; Core.removeHistory(item) })
                }
            }
        }
    }
    if (inCard) body() else Section(Modifier.fillMaxWidth()) { body() }
}

/** Clipboard items are copied again; received files are opened. */
private fun open(ctx: Context, item: HistoryItem) {
    if (item.clip) {
        Core.lastClip = item.text // copying it here is not a new PC clipboard
        ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Bridgely", item.text))
        if (Build.VERSION.SDK_INT < 33) Toast.makeText(ctx, "Disalin", Toast.LENGTH_SHORT).show()
        return
    }
    val uri = item.uri?.let(Uri::parse) ?: return openDownloads(ctx)
    try {
        ctx.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, ctx.contentResolver.getType(uri))
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK))
    } catch (_: Exception) {
        Toast.makeText(ctx, "Tidak ada aplikasi untuk membuka file ini", Toast.LENGTH_SHORT).show()
    }
}

@Composable
private fun NavRow(icon: Painter, label: String, onClick: () -> Unit) {
    Surface(onClick = onClick, shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surfaceContainer,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant), modifier = Modifier.fillMaxWidth()) {
        Row(Modifier.padding(horizontal = 20.dp, vertical = 18.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, contentDescription = null)
            Text(label, Modifier.weight(1f).padding(start = 16.dp), style = MaterialTheme.typography.titleMedium)
            Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null)
        }
    }
}

@Composable
private fun PairCard(firstTime: Boolean, onScan: () -> Unit) {
    var code by rememberSaveable { mutableStateOf("") }
    val c = MaterialTheme.colorScheme
    Section(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(if (firstTime) "Hubungkan ke PC" else "Hubungkan PC lain", style = MaterialTheme.typography.titleMedium, color = c.onSurface)
            Text("Di Bridgely Windows, klik \"Buat kode pairing\" lalu pindai QR-nya. Setelah itu ketik OTP yang muncul di PC.",
                style = MaterialTheme.typography.bodyMedium, color = c.onSurfaceVariant)
            Button(onClick = onScan, modifier = Modifier.fillMaxWidth()) {
                Icon(Icons.Filled.Search, contentDescription = null)
                Spacer(Modifier.width(8.dp))
                Text("Pindai QR")
            }
            var own by remember { mutableStateOf<String?>(null) }
            TextButton(onClick = { own = Core.pairCode() }) { Text("Atau tampilkan kode HP ini untuk ditempel di PC") }
            own?.let { c ->
                val ctx = LocalContext.current
                AlertDialog(
                    onDismissRequest = { own = null },
                    title = { Text("Kode pairing HP") },
                    text = { Text(c, style = MaterialTheme.typography.bodySmall) },
                    confirmButton = {
                        TextButton(onClick = {
                            ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Bridgely", c))
                            own = null
                        }) { Text("Salin") }
                    },
                    dismissButton = { TextButton(onClick = { own = null }) { Text("Tutup") } },
                )
            }
            OutlinedTextField(
                value = code, onValueChange = { code = it }, singleLine = true,
                label = { Text("Atau tempel kode pairing") },
                // base32 code: keep the keyboard from autocorrecting or capitalizing it
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false, capitalization = KeyboardCapitalization.None),
                modifier = Modifier.fillMaxWidth(),
                trailingIcon = {
                    IconButton(onClick = { Core.pair(code); code = "" }, enabled = code.isNotBlank()) {
                        Icon(Icons.Filled.Check, contentDescription = "Hubungkan")
                    }
                },
            )
        }
    }
}

/** Trusted PCs, each of which can be forgotten (it must pair again to reconnect). */
@Composable
private fun TrustedCard(s: UiState) {
    var forget by remember { mutableStateOf<String?>(null) }
    Section(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(vertical = 12.dp)) {
            Text("PC tepercaya", Modifier.padding(horizontal = 20.dp, vertical = 8.dp), style = MaterialTheme.typography.titleMedium)
            s.peers.forEach { name ->
                Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(painterResource(R.drawable.ic_laptop), contentDescription = null)
                    Column(Modifier.weight(1f).padding(start = 16.dp)) {
                        Text(name, style = MaterialTheme.typography.bodyLarge)
                        if (name == s.connected) Text("Tersambung", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
                    }
                    TextButton(onClick = { forget = name }) { Text("Lupakan") }
                }
            }
        }
    }
    forget?.let { name ->
        AlertDialog(
            onDismissRequest = { forget = null },
            title = { Text("Lupakan $name?") },
            text = { Text("HP ini akan terputus dari $name dan harus dipasangkan ulang (QR + OTP) untuk tersambung lagi.") },
            confirmButton = { TextButton(onClick = { Core.forget(name); forget = null }) { Text("Lupakan") } },
            dismissButton = { TextButton(onClick = { forget = null }) { Text("Batal") } },
        )
    }
}

/** Second pairing factor: the OTP the PC shows once its QR or code was used. */
@Composable
private fun OtpDialog(req: OtpRequest) {
    var code by rememberSaveable(req) { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = {},
        title = { Text("Masukkan OTP") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("Ketik OTP 6 angka yang tampil di ${req.peer}." +
                    if (req.attemptsLeft < 3) " OTP salah, sisa ${req.attemptsLeft} percobaan." else "")
                OutlinedTextField(
                    value = code, onValueChange = { v -> code = v.filter { it.isDigit() }.take(6) }, singleLine = true,
                    label = { Text("OTP") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = { TextButton(onClick = { Core.submitOtp(code) }, enabled = code.length == 6) { Text("Hubungkan") } },
        // the PC gives up on its own after 2 minutes
        dismissButton = { TextButton(onClick = Core::cancelOtp) { Text("Batal") } },
    )
}

/** A card that explains a missing system permission and opens its settings page. */
@Composable
private fun HintCard(title: String, text: String, button: String, intent: Intent) {
    val ctx = LocalContext.current
    Section(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium)
            Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            FilledTonalButton(onClick = { ctx.startActivity(intent) }) { Text(button) }
        }
    }
}

@Composable
private fun PcMediaCard(m: uniffi.bridgely_proto.MediaInfo) {
    Section(Modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = 20.dp, end = 8.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("Diputar di PC · ${m.app}", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(m.title.ifBlank { "Tanpa judul" }, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (m.artist.isNotBlank()) Text(m.artist, style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            IconButton(onClick = { Core.mediaCommand(uniffi.bridgely_proto.MediaCmd.PREVIOUS) }) { Icon(painterResource(R.drawable.ic_prev), contentDescription = "Sebelumnya") }
            FilledTonalIconButton(onClick = { Core.mediaCommand(uniffi.bridgely_proto.MediaCmd.TOGGLE) }) {
                Icon(painterResource(if (m.playing) R.drawable.ic_pause else R.drawable.ic_play), contentDescription = if (m.playing) "Jeda" else "Putar")
            }
            IconButton(onClick = { Core.mediaCommand(uniffi.bridgely_proto.MediaCmd.NEXT) }) { Icon(painterResource(R.drawable.ic_next), contentDescription = "Berikutnya") }
        }
    }
}

@Composable
private fun MessageCard() {
    var text by rememberSaveable { mutableStateOf("") }
    Section(Modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = 20.dp, end = 12.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = text, onValueChange = { text = it },
                placeholder = { Text("Kirim pesan ke PC") },
                modifier = Modifier.weight(1f),
            )
            IconButton(onClick = { Core.sendText(text.trim()); text = "" }, enabled = text.isNotBlank()) {
                Icon(Icons.AutoMirrored.Filled.Send, contentDescription = "Kirim pesan")
            }
        }
    }
}

@Composable
private fun ActivityCard(log: List<LogLine>) {
    val c = MaterialTheme.colorScheme
    Section(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("Aktivitas", style = MaterialTheme.typography.titleMedium, color = c.onSurface)
            if (log.isEmpty()) Text("Belum ada aktivitas", color = c.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
            log.takeLast(50).reversed().forEach { line ->
                Row(verticalAlignment = Alignment.Top) {
                    Text(line.time, style = MaterialTheme.typography.labelSmall, color = c.onSurfaceVariant, modifier = Modifier.width(44.dp).padding(top = 2.dp))
                    if (line.error) Icon(Icons.Filled.Warning, contentDescription = "Kesalahan", tint = c.error, modifier = Modifier.size(16.dp).padding(end = 4.dp))
                    Text(
                        (if (line.incoming || line.error) "" else "→ ") + line.text,
                        style = MaterialTheme.typography.bodyMedium,
                        color = if (line.error) c.error else c.onSurface,
                        maxLines = 4, overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}
