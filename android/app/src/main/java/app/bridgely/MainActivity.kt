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
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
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
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.RadioButton
import uniffi.bridgely_proto.PathKind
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
import androidx.compose.material3.IconToggleButton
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

private enum class Screen(val title: String) { Home(""), Recent("Terbaru"), Clipboard("Clipboard"), Messages("Pesan & aktivitas"), Pair("Hubungkan PC"), Scan("Pindai QR"), Remote("Kontrol PC") }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BridgelyScreen() {
    val s by Core.state.collectAsStateWithLifecycle()
    val ctx = LocalContext.current
    var screen by rememberSaveable { mutableStateOf(Screen.Home) }
    var pcView by rememberSaveable { mutableStateOf(false) } // Kontrol PC: show the PC screen instead of the touchpad
    // the scanner sits on top of the pairing screen; everything else returns home
    val back = { screen = if (screen == Screen.Scan) Screen.Pair else Screen.Home }
    BackHandler(screen != Screen.Home) { back() }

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
    fun scanQr() { screen = Screen.Scan }
    // a new trusted PC means the pairing finished: back to home
    var knownPeers by remember { mutableStateOf(s.peers.size) }
    LaunchedEffect(s.peers.size) {
        if (s.peers.size > knownPeers && (screen == Screen.Pair || screen == Screen.Scan)) screen = Screen.Home
        knownPeers = s.peers.size
    }
    // a first pairing replaces the home screen; afterwards it is reached from the + button
    val current = if (s.peers.isEmpty() && screen == Screen.Home) Screen.Pair else screen

    s.otpRequest?.let { OtpDialog(it) }
    s.otpShow?.let { (peer, code) ->
        AlertDialog(
            onDismissRequest = {},
            title = { Text(t("Kode verifikasi")) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(t("Ketik kode ini di %s untuk menyelesaikan pairing.").format(peer))
                    Text(code.chunked(3).joinToString(" "), style = MaterialTheme.typography.displaySmall, fontWeight = FontWeight.SemiBold)
                }
            },
            confirmButton = { TextButton(onClick = Core::cancelOtp) { Text(t("Tutup")) } },
        )
    }

    // remote desktop: the PC screen takes the whole phone screen, without the app bar
    if (current == Screen.Remote && pcView && s.connected != null) {
        PcFullscreen(onExit = { pcView = false })
        return
    }
    var langOpen by rememberSaveable { mutableStateOf(false) }
    if (langOpen) LanguageDialog { langOpen = false }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(if (current == Screen.Home) "Bridgely" else t(current.title), fontWeight = FontWeight.SemiBold) },
                navigationIcon = {
                    if (screen != Screen.Home) IconButton(onClick = back) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = t("Kembali"))
                    }
                },
                actions = {
                    if (current == Screen.Home) IconButton(onClick = { screen = Screen.Pair }) {
                        Icon(Icons.Filled.Add, contentDescription = t("Hubungkan PC lain"))
                    }
                    if (current == Screen.Remote) IconToggleButton(checked = pcView, onCheckedChange = { pcView = it }, enabled = s.connected != null) {
                        Icon(painterResource(R.drawable.ic_laptop), contentDescription = if (pcView) t("Tampilkan touchpad") else t("Tampilkan layar PC"))
                    }
                },
            )
        },
    ) { pad ->
      AnimatedContent(current, transitionSpec = { sharedAxis(initialState.depth, targetState.depth) }, label = "screen") { page ->
        when (page) {
            Screen.Remote -> RemoteScreen(pad, s.connected != null)
            Screen.Scan -> ScanScreen(pad) { code -> Core.pair(code); screen = Screen.Home }
            else -> LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = pad.calculateTopPadding(), bottom = pad.calculateBottomPadding() + 24.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (s.ringing) item { RingingBanner() }
            when (page) {
                Screen.Home -> {
                    item { PcHero(s) }
                    item {
                        Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                            val on = s.connected != null
                            ActionTile(Icons.Filled.Lock, t("Kunci PC"), on, Modifier.weight(1f), Core::lockPc)
                            ActionTile(Icons.AutoMirrored.Filled.Send, t("Kirim file"), on, Modifier.weight(1f)) { pickFiles.launch("*/*") }
                        }
                    }
                    s.pcMedia?.let { m -> item { PcMediaCard(m, s.pcArt) } }
                    if (s.transfers.isNotEmpty()) item { TransfersCard(s.transfers) }
                    if (!notifAccess) item {
                        HintCard(t("Tampilkan notifikasi HP di PC"),
                            t("Izinkan akses notifikasi agar notifikasi, balasan, dan kontrol musik HP bisa dipakai dari PC."),
                            t("Buka akses notifikasi"), Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS))
                    }
                    if (!fileAccess) item {
                        HintCard(t("Tampilkan wallpaper HP di PC"),
                            t("Android hanya memberi wallpaper ke app dengan izin \"Akses semua file\". Bridgely memakainya hanya untuk membaca wallpaper."),
                            "Izinkan", Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${ctx.packageName}")))
                    }
                    if (missing.isNotEmpty()) item {
                        Section(Modifier.fillMaxWidth()) {
                            Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Text(t("Pesan, panggilan & foto di PC"), style = MaterialTheme.typography.titleMedium)
                                Text(t("Izinkan SMS, kontak, log panggilan, telepon, dan foto agar tab Pesan, Panggilan, dan Foto di PC terisi."),
                                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                FilledTonalButton(onClick = { phonePermissions.launch(missing.toTypedArray()) }) { Text(t("Izinkan")) }
                            }
                        }
                    }
                    if (!controlAccess) item {
                        HintCard(t("Kendalikan HP dari PC"),
                            t("Aktifkan layanan aksesibilitas \"Bridgely\" agar mouse dan keyboard PC bisa mengetuk dan mengetik di layar HP yang ditampilkan. ") +
                                t("Jika tombolnya abu-abu: Info aplikasi Bridgely › ⋮ › Izinkan setelan terbatas."),
                            t("Buka aksesibilitas"), Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
                    }
                    if (s.connected == null) item {
                        HintCard(t("Tetap tersambung di background"),
                            t("Matikan optimasi baterai untuk Bridgely agar koneksi tidak diputus sistem."),
                            t("Buka pengaturan baterai"), Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS))
                    }
                    item { RecentCard(s, onMore = { screen = Screen.Recent }) }
                    item { NavRow(painterResource(R.drawable.ic_laptop), t("Kontrol PC (touchpad, keyboard & layar)")) { screen = Screen.Remote } }
                    item { NavRow(painterResource(R.drawable.ic_folder), t("File diterima")) { openDownloads(ctx) } }
                    item { NavRow(painterResource(R.drawable.ic_clip), t("Clipboard")) { screen = Screen.Clipboard } }
                    item { NavRow(painterResource(R.drawable.ic_chat), t("Pesan & aktivitas")) { screen = Screen.Messages } }
                    item { NavRow(painterResource(R.drawable.ic_language), "Bahasa · Language") { langOpen = true } }
                }
                Screen.Recent -> {
                    if (s.history.isEmpty()) item { EmptyText(t("Belum ada clipboard atau file")) }
                    items(s.history) { HistoryRow(it, pcName(s)) }
                }
                Screen.Clipboard -> {
                    item {
                        Button(onClick = { sendClipboard(ctx) }, enabled = s.connected != null, modifier = Modifier.fillMaxWidth()) {
                            Icon(painterResource(R.drawable.ic_clip), contentDescription = null)
                            Spacer(Modifier.width(8.dp))
                            Text(t("Kirim clipboard HP ke PC"))
                        }
                    }
                    val clips = s.history.filter { it.clip }
                    if (clips.isEmpty()) item { EmptyText(t("Teks yang disalin di PC akan muncul di sini")) }
                    items(clips) { HistoryRow(it, pcName(s)) }
                }
                Screen.Messages -> {
                    if (s.connected != null) item { MessageCard() }
                    item { ActivityCard(s.log) }
                }
                Screen.Remote, Screen.Scan -> {} // drawn outside the list
                Screen.Pair -> {
                    item { PairCard(s.peers.isEmpty(), ::scanQr) }
                    if (s.peers.isNotEmpty()) item { TrustedCard(s) }
                }
            }
        }
        }
      }
    }
}

/** Home → page → scanner: deeper screens come in from the right, going back reverses it. */
private val Screen.depth get() = when (this) { Screen.Home -> 0; Screen.Scan -> 2; else -> 1 }

/** Material shared-axis X: a short slide with a cross-fade, so pages glide instead of cutting. */
private fun sharedAxis(from: Int, to: Int): ContentTransform {
    val dir = if (to >= from) 1 else -1
    val enter = slideInHorizontally(tween(300, easing = FastOutSlowInEasing)) { it * dir / 6 } + fadeIn(tween(210, delayMillis = 90))
    val exit = slideOutHorizontally(tween(300, easing = FastOutSlowInEasing)) { -it * dir / 6 } + fadeOut(tween(90))
    return enter togetherWith exit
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
            Text(t("PC sedang mencari HP ini"), Modifier.weight(1f), style = MaterialTheme.typography.titleMedium,
                color = MaterialTheme.colorScheme.onErrorContainer)
            Button(onClick = Core::stopRinging) { Text(t("Hentikan")) }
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
                Icon(painterResource(R.drawable.ic_wifi), contentDescription = t("Tersambung"), modifier = Modifier.size(18.dp))
                if (s.pc.battery >= 0) {
                    Icon(painterResource(if (s.pc.charging) R.drawable.ic_bolt else R.drawable.ic_battery),
                        contentDescription = if (s.pc.charging) t("Mengisi daya") else t("Baterai"), modifier = Modifier.size(18.dp))
                    Text("${s.pc.battery}%", style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
        Text(
            when {
                s.connected != null -> t("Tersambung") + when (s.path) {
                    PathKind.USB -> " · USB"
                    PathKind.LAN -> " · LAN"
                    PathKind.DIRECT -> " · Internet"
                    PathKind.RELAY -> " · Relay"
                    null -> ""
                }
                s.lastSeen > 0 -> t("Terakhir tersambung ") + DateUtils.getRelativeTimeSpanString(s.lastSeen, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS)
                s.online -> t("Menunggu PC…")
                else -> t("Menyiapkan jaringan…")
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
                Text(t("Terbaru"), Modifier.weight(1f).semantics { heading() }, style = MaterialTheme.typography.titleMedium)
                if (s.history.size > 3) TextButton(onClick = onMore) { Text(t("Lihat semua")) }
            }
            if (s.history.isEmpty()) EmptyText(t("Clipboard dan file yang dikirim akan muncul di sini"))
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
                    !item.incoming -> t("Dikirim ke %s").format(pc)
                    item.clip -> t("Disalin dari %s").format(pc)
                    else -> t("Diterima dari %s").format(pc)
                }
                Text("$what · " + DateUtils.getRelativeTimeSpanString(item.time, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS),
                    style = MaterialTheme.typography.bodySmall, color = c.onSurfaceVariant, maxLines = 1)
            }
            Box {
                IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, contentDescription = t("Pilihan")) }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text(if (item.clip) t("Salin") else t("Buka")) }, onClick = { menu = false; open(ctx, item) })
                    DropdownMenuItem(text = { Text(t("Hapus dari riwayat")) }, onClick = { menu = false; Core.removeHistory(item) })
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
        if (Build.VERSION.SDK_INT < 33) Toast.makeText(ctx, t("Disalin"), Toast.LENGTH_SHORT).show()
        return
    }
    val uri = item.uri?.let(Uri::parse) ?: return openDownloads(ctx)
    try {
        ctx.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, ctx.contentResolver.getType(uri))
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK))
    } catch (_: Exception) {
        Toast.makeText(ctx, t("Tidak ada aplikasi untuk membuka file ini"), Toast.LENGTH_SHORT).show()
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
            Text(if (firstTime) t("Hubungkan ke PC") else t("Hubungkan PC lain"), style = MaterialTheme.typography.titleMedium, color = c.onSurface)
            Text(t("Di Bridgely Windows, klik \"Buat kode pairing\" lalu pindai QR-nya. Setelah itu ketik OTP yang muncul di PC."),
                style = MaterialTheme.typography.bodyMedium, color = c.onSurfaceVariant)
            Button(onClick = onScan, modifier = Modifier.fillMaxWidth()) {
                Icon(Icons.Filled.Search, contentDescription = null)
                Spacer(Modifier.width(8.dp))
                Text(t("Pindai QR"))
            }
            var own by remember { mutableStateOf<String?>(null) }
            TextButton(onClick = { own = Core.pairCode() }) { Text(t("Atau tampilkan kode HP ini untuk ditempel di PC")) }
            own?.let { c ->
                val ctx = LocalContext.current
                AlertDialog(
                    onDismissRequest = { own = null },
                    title = { Text(t("Kode pairing HP")) },
                    text = { Text(c, style = MaterialTheme.typography.bodySmall) },
                    confirmButton = {
                        TextButton(onClick = {
                            ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Bridgely", c))
                            own = null
                        }) { Text(t("Salin")) }
                    },
                    dismissButton = { TextButton(onClick = { own = null }) { Text(t("Tutup")) } },
                )
            }
            OutlinedTextField(
                value = code, onValueChange = { code = it }, singleLine = true,
                label = { Text(t("Atau tempel kode pairing")) },
                // base32 code: keep the keyboard from autocorrecting or capitalizing it
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false, capitalization = KeyboardCapitalization.None),
                modifier = Modifier.fillMaxWidth(),
                trailingIcon = {
                    IconButton(onClick = { Core.pair(code); code = "" }, enabled = code.isNotBlank()) {
                        Icon(Icons.Filled.Check, contentDescription = t("Hubungkan"))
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
            Text(t("PC tepercaya"), Modifier.padding(horizontal = 20.dp, vertical = 8.dp), style = MaterialTheme.typography.titleMedium)
            s.peers.forEach { name ->
                Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(painterResource(R.drawable.ic_laptop), contentDescription = null)
                    Column(Modifier.weight(1f).padding(start = 16.dp)) {
                        Text(name, style = MaterialTheme.typography.bodyLarge)
                        if (name == s.connected) Text(t("Tersambung"), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
                    }
                    TextButton(onClick = { forget = name }) { Text(t("Lupakan")) }
                }
            }
        }
    }
    forget?.let { name ->
        AlertDialog(
            onDismissRequest = { forget = null },
            title = { Text(t("Lupakan %s?").format(name)) },
            text = { Text(t("HP ini akan terputus dari %s dan harus dipasangkan ulang (QR + OTP) untuk tersambung lagi.").format(name)) },
            confirmButton = { TextButton(onClick = { Core.forget(name); forget = null }) { Text(t("Lupakan")) } },
            dismissButton = { TextButton(onClick = { forget = null }) { Text(t("Batal")) } },
        )
    }
}

/** Second pairing factor: the OTP the PC shows once its QR or code was used. */
@Composable
private fun OtpDialog(req: OtpRequest) {
    var code by rememberSaveable(req) { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = {},
        title = { Text(t("Masukkan OTP")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(t("Ketik OTP 6 angka yang tampil di %s.").format(req.peer) +
                    if (req.attemptsLeft < 3) t(" OTP salah, sisa %d percobaan.").format(req.attemptsLeft) else "")
                OutlinedTextField(
                    value = code, onValueChange = { v -> code = v.filter { it.isDigit() }.take(6) }, singleLine = true,
                    label = { Text("OTP") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = { TextButton(onClick = { Core.submitOtp(code) }, enabled = code.length == 6) { Text(t("Hubungkan")) } },
        // the PC gives up on its own after 2 minutes
        dismissButton = { TextButton(onClick = Core::cancelOtp) { Text(t("Batal")) } },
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
private fun PcMediaCard(m: uniffi.bridgely_proto.MediaInfo, art: android.graphics.Bitmap?) {
    Section(Modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = if (art != null) 12.dp else 20.dp, end = 8.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            if (art != null) {
                Image(art.asImageBitmap(), contentDescription = null, contentScale = ContentScale.Crop,
                    modifier = Modifier.size(56.dp).clip(RoundedCornerShape(10.dp)))
                Spacer(Modifier.width(12.dp))
            }
            Column(Modifier.weight(1f)) {
                Text(t("Diputar di PC") + " · ${m.app}", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(m.title.ifBlank { t("Tanpa judul") }, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (m.artist.isNotBlank()) Text(m.artist, style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            IconButton(onClick = { Core.mediaCommand(uniffi.bridgely_proto.MediaCmd.PREVIOUS) }) { Icon(painterResource(R.drawable.ic_prev), contentDescription = t("Sebelumnya")) }
            FilledTonalIconButton(onClick = { Core.mediaCommand(uniffi.bridgely_proto.MediaCmd.TOGGLE) }) {
                Icon(painterResource(if (m.playing) R.drawable.ic_pause else R.drawable.ic_play), contentDescription = if (m.playing) t("Jeda") else t("Putar"))
            }
            IconButton(onClick = { Core.mediaCommand(uniffi.bridgely_proto.MediaCmd.NEXT) }) { Icon(painterResource(R.drawable.ic_next), contentDescription = t("Berikutnya")) }
        }
    }
}

/** File transfers in progress, also shown as notifications. */
@Composable
private fun TransfersCard(list: List<Transfer>) {
    Section(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            list.forEach { tr ->
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(t(if (tr.incoming) "Menerima dari PC" else "Mengirim ke PC") + " · ${(tr.progress * 100).toInt()}%",
                        style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
                    Text(tr.name, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    LinearProgressIndicator(progress = { tr.progress }, modifier = Modifier.fillMaxWidth())
                }
            }
        }
    }
}

@Composable
private fun LanguageDialog(onClose: () -> Unit) {
    val ctx = LocalContext.current
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(t("Bahasa")) },
        text = {
            Column {
                listOf(false to "Bahasa Indonesia", true to "English").forEach { (en, label) ->
                    Row(
                        Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable { Lang.set(ctx, en); onClose() }.padding(vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(selected = Lang.en == en, onClick = { Lang.set(ctx, en); onClose() })
                        Text(label)
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onClose) { Text(t("Tutup")) } },
    )
}

@Composable
private fun MessageCard() {
    var text by rememberSaveable { mutableStateOf("") }
    Section(Modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = 20.dp, end = 12.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = text, onValueChange = { text = it },
                placeholder = { Text(t("Kirim pesan ke PC")) },
                modifier = Modifier.weight(1f),
            )
            IconButton(onClick = { Core.sendText(text.trim()); text = "" }, enabled = text.isNotBlank()) {
                Icon(Icons.AutoMirrored.Filled.Send, contentDescription = t("Kirim pesan"))
            }
        }
    }
}

@Composable
private fun ActivityCard(log: List<LogLine>) {
    val c = MaterialTheme.colorScheme
    Section(Modifier.fillMaxWidth()) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(t("Aktivitas"), style = MaterialTheme.typography.titleMedium, color = c.onSurface)
            if (log.isEmpty()) Text(t("Belum ada aktivitas"), color = c.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium)
            log.takeLast(50).reversed().forEach { line ->
                Row(verticalAlignment = Alignment.Top) {
                    Text(line.time, style = MaterialTheme.typography.labelSmall, color = c.onSurfaceVariant, modifier = Modifier.width(44.dp).padding(top = 2.dp))
                    if (line.error) Icon(Icons.Filled.Warning, contentDescription = t("Kesalahan"), tint = c.error, modifier = Modifier.size(16.dp).padding(end = 4.dp))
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
