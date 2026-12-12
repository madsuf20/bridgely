package app.bridgely

import android.graphics.SurfaceTexture
import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Build
import android.view.Surface
import android.view.TextureView

/**
 * The PC screen as H.264, decoded by MediaCodec straight onto the TextureView in PcView: no
 * bitmaps, no copies. Frames come from the core's callback thread; the surface from the UI.
 * Until a surface and a keyframe are there, frames are dropped (the PC sends a keyframe every 2 s).
 */
object PcVideo {
    private var codec: MediaCodec? = null
    private var surface: Surface? = null
    private var width = 0
    private var height = 0
    private var config: ByteArray? = null
    private var waitKey = true
    private val info = MediaCodec.BufferInfo()

    @Synchronized
    fun start(w: Int, h: Int) {
        close()
        width = w
        height = h
        config = null
        open()
    }

    @Synchronized
    fun stop() {
        close()
        width = 0
    }

    @Synchronized
    private fun attach(s: Surface?) {
        close()
        surface?.release()
        surface = s
        open()
    }

    val listener = object : TextureView.SurfaceTextureListener {
        override fun onSurfaceTextureAvailable(st: SurfaceTexture, w: Int, h: Int) = attach(Surface(st))
        override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean {
            attach(null)
            return true
        }
        override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, w: Int, h: Int) {}
        override fun onSurfaceTextureUpdated(st: SurfaceTexture) {}
    }

    @Synchronized
    fun frame(flags: Int, data: ByteArray, tsUs: Long) {
        if (flags and FRAME_CONFIG != 0) {
            config = data
            queue(data, MediaCodec.BUFFER_FLAG_CODEC_CONFIG, tsUs)
            return
        }
        val key = flags and FRAME_KEY != 0
        if (waitKey && !key) return
        if (codec == null) return
        waitKey = false
        queue(data, if (key) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0, tsUs)
    }

    private fun open() {
        val s = surface ?: return
        if (width == 0) return
        waitKey = true
        codec = runCatching {
            MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC).apply {
                val f = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height)
                if (Build.VERSION.SDK_INT >= 30) f.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                configure(f, s, null, 0)
                start()
            }
        }.getOrNull()
        config?.let { queue(it, MediaCodec.BUFFER_FLAG_CODEC_CONFIG, 0) }
    }

    private fun close() {
        codec?.let { runCatching { it.stop() }; runCatching { it.release() } }
        codec = null
    }

    private fun queue(data: ByteArray, flags: Int, tsUs: Long) {
        val c = codec ?: return
        try {
            val i = c.dequeueInputBuffer(20_000)
            if (i < 0) {
                waitKey = true // decoder behind: skip to the next keyframe rather than smear
                return
            }
            c.getInputBuffer(i)!!.apply { clear(); put(data) }
            c.queueInputBuffer(i, 0, data.size, tsUs, flags)
            // show whatever is ready; never wait for it
            while (true) {
                val o = c.dequeueOutputBuffer(info, 0)
                if (o >= 0) c.releaseOutputBuffer(o, true)
                else if (o != MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) break
            }
        } catch (e: IllegalStateException) {
            close()
            open()
        }
    }

    private const val FRAME_KEY = 1
    private const val FRAME_CONFIG = 2
}
