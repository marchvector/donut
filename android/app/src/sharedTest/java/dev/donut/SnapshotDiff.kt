package dev.donut

import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/**
 * Tolerance-based image comparison for the Android screenshot goldens (#27 #29), the twin of
 * ios/DonutUITests/SnapshotDiff.swift. Plain Kotlin over ARGB ints, so the same file builds into
 * the instrumentation APK (SnapshotUITests) and the JVM unit tests (`./gradlew testDebugUnitTest`,
 * SnapshotDiffTest), which check it without a device.
 *
 * A pixel differs when any ARGB channel is more than [Options.channelTolerance] apart
 * (anti-aliasing and rounding stay under it). An image matches when no more than
 * [Options.maxDifferingFraction] of its unmasked pixels differ. Masks are left out of both counts:
 * [Options.fixedMasks] for system chrome of a known place (status and navigation bars, the IME),
 * [Options.masks] for volatile text (ages, sizes, ports), which may hide at most
 * [Options.maxMaskedFraction] of the rest, so a screen masked away can't pass by comparing chrome.
 */
object SnapshotDiff {
    /** A pixel rect, top-down, right and bottom exclusive. */
    data class PxRect(val left: Int, val top: Int, val right: Int, val bottom: Int) {
        val area: Int get() = max(0, right - left) * max(0, bottom - top)
    }

    /** ARGB_8888 pixels, rows top-down (`Bitmap.getPixels`' layout). */
    class Image(val width: Int, val height: Int, val pixels: IntArray) {
        init { require(width >= 0 && height >= 0 && pixels.size == width * height) { "pixels don't fit ${width}x$height" } }
    }

    data class Options(
        val channelTolerance: Int = 16,
        val maxDifferingFraction: Double = 0.002,
        val masks: List<PxRect> = emptyList(),
        val fixedMasks: List<PxRect> = emptyList(),
        val maxMaskedFraction: Double = 0.25,
    )

    class Result(
        val width: Int,
        val height: Int,
        /** The images have different pixel sizes: nothing else was compared. */
        val sizeMismatch: Boolean,
        val differing: Int,
        /** Unmasked pixels compared. */
        val compared: Int,
        /** Pixels left out by `masks` only (not also by `fixedMasks`), and by `fixedMasks`. */
        val masked: Int,
        val fixedMasked: Int,
        /** The largest channel delta seen (0..255). */
        val maxDelta: Int,
        /** Changed pixels in red over a dimmed grey copy of the actual image, masks in dark blue (null on a size mismatch). */
        val diff: Image?,
    ) {
        /** The share of the non-chrome image that `masks` hid. */
        val maskedFraction: Double get() {
            val room = width * height - fixedMasked
            return if (room <= 0) 1.0 else masked.toDouble() / room
        }
        val fraction: Double get() = if (compared == 0) 0.0 else differing.toDouble() / compared

        fun passes(o: Options): Boolean =
            !sizeMismatch && compared > 0 && maskedFraction <= o.maxMaskedFraction && fraction <= o.maxDifferingFraction

        val summary: String get() = if (sizeMismatch) "size mismatch" else
            "%d of %d pixels differ (%.4f%%), max channel delta %d, %.1f%% masked".format(
                differing, compared, fraction * 100, maxDelta, maskedFraction * 100)
    }

    fun compare(golden: Image, actual: Image, o: Options = Options()): Result {
        val w = actual.width; val h = actual.height
        if (golden.width != w || golden.height != h) {
            return Result(w, h, sizeMismatch = true, differing = 0, compared = 0, masked = 0, fixedMasked = 0, maxDelta = 255, diff = null)
        }
        // 1 = masks, 2 = fixedMasks (chrome wins where both cover a pixel).
        val kind = ByteArray(w * h)
        for ((rects, k) in listOf(o.masks to 1.toByte(), o.fixedMasks to 2.toByte())) {
            for (r in rects) {
                val x0 = max(0, r.left); val x1 = min(w, r.right)
                val y0 = max(0, r.top); val y1 = min(h, r.bottom)
                if (x0 >= x1 || y0 >= y1) continue
                for (y in y0 until y1) for (x in x0 until x1) { val p = y * w + x; if (kind[p] < k) kind[p] = k }
            }
        }
        var masked = 0; var fixedMasked = 0
        var differing = 0; var compared = 0; var maxDelta = 0
        val diff = IntArray(w * h)
        for (p in 0 until w * h) {
            when (kind[p].toInt()) {
                1 -> { masked++; diff[p] = 0xFF000060.toInt(); continue }
                2 -> { fixedMasked++; diff[p] = 0xFF000060.toInt(); continue }
            }
            compared++
            val a = golden.pixels[p]; val b = actual.pixels[p]
            var delta = 0
            for (shift in intArrayOf(24, 16, 8, 0)) delta = max(delta, abs(((a ushr shift) and 0xFF) - ((b ushr shift) and 0xFF)))
            maxDelta = max(maxDelta, delta)
            if (delta > o.channelTolerance) {
                differing++
                diff[p] = 0xFFFF0000.toInt()
            } else {
                // Dimmed greyscale of the actual pixel, so the change has context.
                val grey = (((b shr 16) and 0xFF) + ((b shr 8) and 0xFF) + (b and 0xFF)) / 3 / 3
                diff[p] = (0xFF shl 24) or (grey shl 16) or (grey shl 8) or grey
            }
        }
        return Result(w, h, sizeMismatch = false, differing = differing, compared = compared, masked = masked,
            fixedMasked = fixedMasked, maxDelta = maxDelta, diff = Image(w, h, diff))
    }

    /** `<screen>.<scenario>.<dark|light>-<small|large>`, `#` in a scenario becoming `-` (as on iOS). */
    fun goldenName(screen: String, scenario: String, dark: Boolean, largeText: Boolean): String =
        "$screen.${scenario.replace('#', '-')}.${if (dark) "dark" else "light"}-${if (largeText) "large" else "small"}"

    /** A folder name for a device: letters and digits, runs of anything else one `-` (`sdk_gphone64_arm64`, 37 → `sdk-gphone64-arm64-API-37`). */
    fun deviceKey(model: String, sdk: Int): String =
        model.map { if (it.isLetterOrDigit()) it else '-' }.joinToString("").split('-').filter { it.isNotEmpty() }
            .joinToString("-") + "-API-$sdk"
}
