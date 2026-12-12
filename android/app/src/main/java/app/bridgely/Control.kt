package app.bridgely

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.content.Context
import android.graphics.Path
import android.os.Bundle
import android.os.SystemClock
import android.provider.Settings
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import uniffi.bridgely_proto.PhoneButton
import uniffi.bridgely_proto.TouchAction
import uniffi.bridgely_proto.TouchEvent

/**
 * Lets the PC drive the mirrored phone screen: taps and swipes become gestures, the nav
 * buttons global actions, typed text goes into the focused field. Enabled by the user in
 * the accessibility settings; nothing here runs until they do.
 */
class ControlService : AccessibilityService() {
    private val path = Path()
    private var downAt = 0L

    override fun onServiceConnected() {
        instance = this
    }

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        instance = null
        return super.onUnbind(intent)
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {}
    override fun onInterrupt() {}

    private fun screen(x: Float, y: Float): Pair<Float, Float> {
        val b = getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        return x.coerceIn(0f, 1f) * (b.width() - 1) to y.coerceIn(0f, 1f) * (b.height() - 1)
    }

    fun handle(e: TouchEvent) {
        when (e) {
            is TouchEvent.Pointer -> {
                val (x, y) = screen(e.x, e.y)
                when (e.action) {
                    TouchAction.DOWN -> { path.reset(); path.moveTo(x, y); downAt = SystemClock.uptimeMillis() }
                    TouchAction.MOVE -> path.lineTo(x, y)
                    TouchAction.UP -> {
                        path.lineTo(x, y)
                        // shortcut: the gesture is replayed on release (taps, long presses and swipes work; no live drag feedback)
                        gesture(Path(path), (SystemClock.uptimeMillis() - downAt).coerceIn(1, 10_000))
                    }
                }
            }
            is TouchEvent.Button -> performGlobalAction(when (e.button) {
                PhoneButton.BACK -> GLOBAL_ACTION_BACK
                PhoneButton.HOME -> GLOBAL_ACTION_HOME
                PhoneButton.RECENTS -> GLOBAL_ACTION_RECENTS
                PhoneButton.POWER -> GLOBAL_ACTION_LOCK_SCREEN
            })
            is TouchEvent.Text -> type(e.text)
            is TouchEvent.Scroll -> {
                val (x, y) = screen(e.x, e.y)
                val h = getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds.height()
                val p = Path().apply { moveTo(x, y); lineTo(x, (y + e.dy * h * 0.15f).coerceIn(0f, h - 1f)) }
                gesture(p, 120)
            }
        }
    }

    fun lock() = performGlobalAction(GLOBAL_ACTION_LOCK_SCREEN)

    private fun gesture(p: Path, ms: Long) {
        dispatchGesture(GestureDescription.Builder().addStroke(GestureDescription.StrokeDescription(p, 0, ms)).build(), null, null)
    }

    /** Appends to the focused field ("\b" deletes one character, "\n" presses the IME action). */
    private fun type(text: String) {
        val node = rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: return
        if (text == "\n") {
            node.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id)
            return
        }
        val current = if (node.isShowingHintText) "" else node.text?.toString().orEmpty()
        val next = if (text == "\b") current.dropLast(1) else current + text
        node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, next)
        })
    }

    companion object {
        @Volatile var instance: ControlService? = null

        fun enabled(ctx: Context): Boolean {
            val list = Settings.Secure.getString(ctx.contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES).orEmpty()
            return list.split(':').any { it.startsWith(ctx.packageName + "/") }
        }
    }
}
