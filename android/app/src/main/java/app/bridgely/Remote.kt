package app.bridgely

import android.content.pm.ActivityInfo
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.clickable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.Surface
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.coroutines.delay
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.layout.size
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.platform.LocalDensity
import android.view.TextureView
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import uniffi.bridgely_proto.InputEvent
import uniffi.bridgely_proto.Key
import uniffi.bridgely_proto.MouseButton
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.roundToInt

/** Remote input for the PC: typed events that Bridgely Windows replays with SendInput. */
object RemoteInput {
    fun move(dx: Int, dy: Int) = Core.input(InputEvent.Move(dx, dy))
    fun moveTo(x: Float, y: Float) = Core.input(InputEvent.MoveTo((x.coerceIn(0f, 1f) * 65535).toInt().toUShort(), (y.coerceIn(0f, 1f) * 65535).toInt().toUShort()))
    fun click(button: MouseButton) = Core.input(InputEvent.Click(button))
    fun button(button: MouseButton, down: Boolean) = Core.input(InputEvent.Button(button, down))
    fun scroll(dx: Int, dy: Int) = Core.input(InputEvent.Scroll(dx, dy))
    fun text(text: String) = Core.input(InputEvent.Text(text))
    fun key(key: Key) = Core.input(InputEvent.Key(key))
}

private const val TAP_SLOP = 12f
private const val TAP_MS = 250L

/**
 * Touchpad: one finger moves the pointer (tap = left click), two fingers scroll (tap = right click).
 * Movement is sent with a little acceleration so the whole screen is reachable with one swipe.
 */
private fun Modifier.touchpad(): Modifier = pointerInput(Unit) {
    awaitEachGesture {
        val down = awaitFirstDown()
        val start = down.uptimeMillis
        var maxFingers = 1
        var travelled = 0f
        var rest = Offset.Zero // sub-pixel remainder, so slow moves are not lost to rounding
        var scrollRest = 0f
        do {
            val ev = awaitPointerEvent()
            val pressed = ev.changes.filter { it.pressed }
            maxFingers = maxOf(maxFingers, pressed.size)
            if (pressed.isEmpty()) break
            val d = pressed.map { it.positionChange() }.reduce { a, b -> a + b } / pressed.size.toFloat()
            travelled += hypot(d.x, d.y)
            if (pressed.size == 1 && maxFingers == 1) {
                val speed = hypot(d.x, d.y)
                val m = rest + d * (0.8f + speed / 60f)
                val dx = m.x.roundToInt()
                val dy = m.y.roundToInt()
                rest = Offset(m.x - dx, m.y - dy)
                if (dx != 0 || dy != 0) RemoteInput.move(dx, dy)
            } else if (pressed.size >= 2) {
                // natural scrolling: content follows the fingers; 120 = one wheel notch
                scrollRest += d.y * 4f
                val notch = scrollRest.roundToInt()
                if (abs(notch) >= 30) {
                    RemoteInput.scroll(0, notch)
                    scrollRest -= notch
                }
            }
            ev.changes.forEach { it.consume() }
        } while (true)
        val quick = (currentEvent.changes.firstOrNull()?.uptimeMillis ?: start) - start < TAP_MS
        if (quick && travelled < TAP_SLOP) RemoteInput.click(if (maxFingers >= 2) MouseButton.RIGHT else MouseButton.LEFT)
    }
}

/**
 * Kontrol PC: the touchpad with a keyboard field and shortcut keys. The PC screen itself
 * (the laptop icon in the top bar) opens full screen, see [PcFullscreen].
 */
@Composable
fun RemoteScreen(pad: PaddingValues, connected: Boolean) {
    var dragging by remember { mutableStateOf(false) }
    Column(
        Modifier.fillMaxSize().padding(pad).imePadding(),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (!connected) Text(t("Belum tersambung ke PC."), color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(horizontal = 16.dp))
        Column(Modifier.fillMaxWidth().weight(1f).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Box(
                Modifier.fillMaxWidth().weight(1f).clip(RoundedCornerShape(24.dp))
                    .background(MaterialTheme.colorScheme.surfaceContainerHigh).touchpad(),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    t("Geser 1 jari: gerakkan kursor · Ketuk: klik\nGeser 2 jari: scroll · Ketuk 2 jari: klik kanan"),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(24.dp),
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilledTonalButton(onClick = { RemoteInput.click(MouseButton.LEFT) }, Modifier.weight(1f).height(56.dp)) { Text(t("Kiri")) }
                FilterChip(
                    selected = dragging,
                    onClick = { dragging = !dragging; RemoteInput.button(MouseButton.LEFT, dragging) },
                    label = { Text(t("Tahan")) },
                    modifier = Modifier.height(56.dp),
                )
                FilledTonalButton(onClick = { RemoteInput.click(MouseButton.RIGHT) }, Modifier.weight(1f).height(56.dp)) { Text(t("Kanan")) }
            }
        }
        TypeField(Modifier.fillMaxWidth().padding(horizontal = 16.dp))
        Row(Modifier.horizontalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            listOf(Key.ESCAPE to "Esc", Key.TAB to "Tab", Key.ENTER to "Enter", Key.BACKSPACE to "⌫", Key.LEFT to "←", Key.UP to "↑",
                Key.DOWN to "↓", Key.RIGHT to "→", Key.WINDOWS to "Win", Key.ALT_TAB to "Alt+Tab", Key.COPY to "Ctrl+C", Key.PASTE to "Ctrl+V",
                Key.DELETE to "Del", Key.VOLUME_UP to "Vol+", Key.VOLUME_DOWN to "Vol−", Key.MUTE to "Mute").forEach { (k, label) ->
                OutlinedButton(onClick = { RemoteInput.key(k) }) { Text(label) }
            }
        }
    }
}

/** Typed text goes to the PC as it changes: added characters as text, removed ones as Backspace. */
@Composable
private fun TypeField(modifier: Modifier, focus: FocusRequester? = null) {
    var field by remember { mutableStateOf(TextFieldValue("")) }
    OutlinedTextField(
        value = field,
        onValueChange = { v ->
            val old = field.text
            val common = old.commonPrefixWith(v.text).length
            repeat(old.length - common) { RemoteInput.key(Key.BACKSPACE) }
            if (v.text.length > common) RemoteInput.text(v.text.substring(common))
            field = v.copy(selection = TextRange(v.text.length))
        },
        label = { Text(t("Ketik ke PC")) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, imeAction = ImeAction.Send),
        keyboardActions = KeyboardActions(onSend = { RemoteInput.key(Key.ENTER); field = TextFieldValue("") }),
        modifier = if (focus != null) modifier.focusRequester(focus) else modifier,
    )
}

/**
 * Remote desktop: the PC screen over the whole phone screen, system bars hidden. The small bar
 * on top (back, keyboard, leave) hides itself after a few seconds; the tab at the top edge
 * brings it back.
 */
@Composable
fun PcFullscreen(onExit: () -> Unit) {
    BackHandler(onBack = onExit)
    val activity = LocalActivity.current
    val view = LocalView.current
    DisposableEffect(activity) {
        val bars = activity?.window?.let { WindowCompat.getInsetsController(it, view) }
        bars?.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars?.hide(WindowInsetsCompat.Type.systemBars())
        onDispose { bars?.show(WindowInsetsCompat.Type.systemBars()) }
    }
    var bar by remember { mutableStateOf(true) }
    var typing by remember { mutableStateOf(false) }
    LaunchedEffect(bar, typing) {
        if (bar && !typing) { delay(3000); bar = false }
    }
    val c = MaterialTheme.colorScheme
    Box(Modifier.fillMaxSize().background(Color.Black)) {
        PcView(connected = true)
        AnimatedVisibility(!bar, Modifier.align(Alignment.TopCenter), enter = fadeIn(), exit = fadeOut()) {
            // pull tab: wide enough to hit, thin enough to stay out of the way
            Box(
                Modifier.size(width = 96.dp, height = 24.dp).clickable(onClickLabel = t("Tampilkan kontrol")) { bar = true },
                contentAlignment = Alignment.TopCenter,
            ) {
                Box(Modifier.padding(top = 6.dp).size(width = 48.dp, height = 5.dp).clip(RoundedCornerShape(3.dp)).background(Color.White.copy(alpha = 0.55f)))
            }
        }
        AnimatedVisibility(
            bar, Modifier.align(Alignment.TopCenter),
            enter = slideInVertically { -it } + fadeIn(), exit = slideOutVertically { -it } + fadeOut(),
        ) {
            Surface(shape = RoundedCornerShape(bottomStart = 16.dp, bottomEnd = 16.dp), color = c.surfaceContainer.copy(alpha = 0.92f)) {
                Row(Modifier.padding(horizontal = 8.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = onExit) { Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = t("Kembali")) }
                    IconToggleButton(checked = typing, onCheckedChange = { typing = it }) {
                        Text("⌨", style = MaterialTheme.typography.titleLarge)
                    }
                    IconButton(onClick = onExit) { Icon(painterResource(R.drawable.ic_laptop), contentDescription = t("Tampilkan touchpad")) }
                }
            }
        }
        if (typing) {
            val focus = remember { FocusRequester() }
            LaunchedEffect(Unit) { focus.requestFocus() }
            Surface(Modifier.align(Alignment.BottomCenter).fillMaxWidth().imePadding(), color = c.surfaceContainer.copy(alpha = 0.92f)) {
                TypeField(Modifier.fillMaxWidth().padding(12.dp), focus)
            }
        }
    }
}

/**
 * The PC screen on the phone. Tap = click, long press = right click, drag = move with the
 * left button held, two fingers = scroll. Positions map onto the PC screen as absolute moves.
 * The stream runs only while this is shown.
 */
@Composable
private fun PcView(connected: Boolean) {
    val screen by Core.pcScreen.collectAsStateWithLifecycle()
    // the PC screen is wide: turn the phone sideways while it is shown
    val activity = LocalActivity.current
    DisposableEffect(activity) {
        val before = activity?.requestedOrientation ?: ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        onDispose { activity?.requestedOrientation = before }
    }
    DisposableEffect(connected) {
        if (connected) Core.pcScreen(true)
        onDispose { if (connected) Core.pcScreen(false) }
    }
    BoxWithConstraints(Modifier.fillMaxSize().background(Color.Black), contentAlignment = Alignment.Center) {
        val frame = screen.frame
        val size = frame?.let { it.width to it.height } ?: (screen.videoW to screen.videoH).takeIf { it.first > 0 }
        if (size == null) {
            Text(if (!connected) t("Belum tersambung ke PC.") else t(screen.status.ifEmpty { t("Menunggu layar PC…") }), color = Color.White)
        } else {
            // the image is fitted into the box; touches are mapped through the same rectangle
            val boxW = constraints.maxWidth.toFloat()
            val boxH = constraints.maxHeight.toFloat()
            val scale = minOf(boxW / size.first, boxH / size.second)
            val w = size.first * scale
            val h = size.second * scale
            val left = (boxW - w) / 2
            val top = (boxH - h) / 2
            fun at(o: Offset) = RemoteInput.moveTo((o.x - left) / w, (o.y - top) / h)
            val gestures = Modifier.fillMaxSize().pointerInput(w, h) {
                    awaitEachGesture {
                        val down = awaitFirstDown()
                        at(down.position)
                        var dragging = false
                        var fingers = 1
                        var scrollRest = 0f
                        val longPress = down.uptimeMillis + 500
                        var travelled = 0f
                        do {
                            val ev = awaitPointerEvent()
                            val pressed = ev.changes.filter { it.pressed }
                            if (pressed.isEmpty()) break
                            fingers = maxOf(fingers, pressed.size)
                            val d = pressed.map { it.positionChange() }.reduce { a, b -> a + b } / pressed.size.toFloat()
                            travelled += hypot(d.x, d.y)
                            if (pressed.size >= 2) {
                                scrollRest += d.y * 4f
                                val notch = scrollRest.roundToInt()
                                if (abs(notch) >= 30) { RemoteInput.scroll(0, notch); scrollRest -= notch }
                            } else if (fingers == 1 && travelled > TAP_SLOP) {
                                if (!dragging) { dragging = true; RemoteInput.button(MouseButton.LEFT, true) }
                                at(pressed[0].position)
                            }
                            ev.changes.forEach { it.consume() }
                        } while (true)
                        val upAt = currentEvent.changes.firstOrNull()?.uptimeMillis ?: down.uptimeMillis
                        when {
                            dragging -> RemoteInput.button(MouseButton.LEFT, false)
                            fingers >= 2 -> {}
                            upAt >= longPress -> RemoteInput.click(MouseButton.RIGHT)
                            else -> RemoteInput.click(MouseButton.LEFT)
                        }
                    }
                }
            if (frame != null) {
                Image(frame.asImageBitmap(), contentDescription = t("Layar PC"), contentScale = ContentScale.Fit, modifier = gestures)
            } else {
                val d = LocalDensity.current
                AndroidView(
                    factory = { ctx -> TextureView(ctx).apply { surfaceTextureListener = PcVideo.listener } },
                    modifier = Modifier.size(with(d) { w.toDp() }, with(d) { h.toDp() }),
                )
                // above the video view, which would otherwise take the touches
                Box(gestures.semantics { contentDescription = t("Layar PC") })
            }
        }
    }
}
