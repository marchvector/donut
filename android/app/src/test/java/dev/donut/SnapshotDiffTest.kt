package dev.donut

import dev.donut.SnapshotDiff.Image
import dev.donut.SnapshotDiff.Options
import dev.donut.SnapshotDiff.PxRect
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * SnapshotDiff on the JVM, no device (the twin of scripts/snapshot-diff-check.sh): every way a
 * comparison can pass or fail, so a golden test can't pass by comparing nothing.
 */
class SnapshotDiffTest {
    private fun solid(w: Int, h: Int, argb: Int) = Image(w, h, IntArray(w * h) { argb })
    private fun Image.with(x: Int, y: Int, argb: Int) = Image(width, height, pixels.copyOf().also { it[y * width + x] = argb })
    private fun Image.withRect(r: PxRect, argb: Int) = Image(width, height, pixels.copyOf().also {
        for (y in r.top until r.bottom) for (x in r.left until r.right) it[y * width + x] = argb
    })

    private val grey = 0xFF808080.toInt()

    @Test fun identicalImagesPass() {
        val a = solid(100, 100, grey)
        val r = SnapshotDiff.compare(a, a)
        assertTrue(r.summary, r.passes(Options()))
        assertEquals(0, r.differing)
        assertEquals(10_000, r.compared)
        assertEquals(0, r.maxDelta)
    }

    @Test fun deltasWithinTheChannelToleranceDontCount() {
        val a = solid(10, 10, grey)
        val b = solid(10, 10, 0xFF909090.toInt()) // 16 off in every colour channel: the tolerance
        val r = SnapshotDiff.compare(a, b)
        assertEquals(0, r.differing)
        assertEquals(16, r.maxDelta)
        assertTrue(r.passes(Options()))
        val c = solid(10, 10, 0xFF919191.toInt()) // 17: every pixel differs
        assertEquals(100, SnapshotDiff.compare(a, c).differing)
        assertFalse(SnapshotDiff.compare(a, c).passes(Options()))
    }

    @Test fun alphaIsAChannelToo() {
        val a = solid(10, 10, grey)
        val b = solid(10, 10, 0x00808080)
        assertEquals(100, SnapshotDiff.compare(a, b).differing)
    }

    @Test fun theDifferingFractionDecides() {
        // 1000 x 100 = 100 000 pixels; the default allows 0.2 % = 200.
        val a = solid(1000, 100, grey)
        val ok = a.withRect(PxRect(0, 0, 200, 1), 0xFFFFFFFF.toInt())
        val r = SnapshotDiff.compare(a, ok)
        assertEquals(200, r.differing)
        assertTrue(r.summary, r.passes(Options()))
        val bad = a.withRect(PxRect(0, 0, 201, 1), 0xFFFFFFFF.toInt())
        assertFalse(SnapshotDiff.compare(a, bad).passes(Options()))
    }

    @Test fun aSizeChangeFailsWithoutComparing() {
        val r = SnapshotDiff.compare(solid(10, 10, grey), solid(10, 11, grey))
        assertTrue(r.sizeMismatch)
        assertFalse(r.passes(Options()))
        assertNull(r.diff)
        assertEquals("size mismatch", r.summary)
    }

    @Test fun maskedPixelsAreLeftOutAndTheDiffShowsWhere() {
        val a = solid(100, 100, grey)
        val clock = PxRect(0, 0, 100, 10) // a status bar's worth of change
        val b = a.withRect(clock, 0xFFFFFFFF.toInt()).with(50, 50, 0xFF000000.toInt())
        assertFalse("unmasked, the status bar fails it", SnapshotDiff.compare(a, b).passes(Options()))
        val o = Options(fixedMasks = listOf(clock))
        val r = SnapshotDiff.compare(a, b, o)
        assertEquals(1, r.differing)
        assertEquals(9_000, r.compared)
        assertEquals(1_000, r.fixedMasked)
        assertEquals(0, r.masked)
        assertTrue(r.summary, r.passes(o))
        val d = r.diff!!
        assertEquals(0xFFFF0000.toInt(), d.pixels[50 * 100 + 50]) // changed: red
        assertEquals(0xFF000060.toInt(), d.pixels[0]) // masked: dark blue
        val g = ((0x80 + 0x80 + 0x80) / 3 / 3)
        assertEquals((0xFF shl 24) or (g shl 16) or (g shl 8) or g, d.pixels[99 * 100 + 99]) // unchanged: dimmed
    }

    @Test fun masksAreClampedToTheImage() {
        val a = solid(10, 10, grey)
        val r = SnapshotDiff.compare(a, a, Options(fixedMasks = listOf(PxRect(-5, -5, 3, 3), PxRect(8, 8, 50, 50), PxRect(5, 5, 4, 4))))
        assertEquals(9 + 4, r.fixedMasked)
        assertEquals(100 - 13, r.compared)
    }

    @Test fun volatileMasksPastAQuarterOfTheScreenFail() {
        val a = solid(100, 100, grey)
        val chrome = PxRect(0, 0, 100, 20) // 2000 px of chrome: not counted against the quarter
        val quarter = PxRect(0, 20, 100, 40) // 2000 of the 8000 left = 25 %
        val ok = Options(masks = listOf(quarter), fixedMasks = listOf(chrome))
        val r = SnapshotDiff.compare(a, a, ok)
        assertEquals(0.25, r.maskedFraction, 1e-9)
        assertTrue(r.summary, r.passes(ok))
        val more = Options(masks = listOf(PxRect(0, 20, 100, 41)), fixedMasks = listOf(chrome))
        assertFalse("26 % masked must fail", SnapshotDiff.compare(a, a, more).passes(more))
    }

    @Test fun aScreenMaskedAwayEntirelyFails() {
        val a = solid(10, 10, grey)
        val all = Options(fixedMasks = listOf(PxRect(0, 0, 10, 10)))
        val r = SnapshotDiff.compare(a, solid(10, 10, 0xFFFFFFFF.toInt()), all)
        assertEquals(0, r.compared)
        assertFalse("nothing compared is not a pass", r.passes(all))
        assertFalse("an empty image compares nothing", SnapshotDiff.compare(solid(0, 0, 0), solid(0, 0, 0)).passes(Options()))
    }

    @Test fun overlappingMasksCountOnceAndChromeWins() {
        val a = solid(10, 10, grey)
        val r = SnapshotDiff.compare(a, a, Options(masks = listOf(PxRect(0, 0, 10, 5), PxRect(0, 0, 10, 5)), fixedMasks = listOf(PxRect(0, 0, 10, 2))))
        assertEquals(20, r.fixedMasked)
        assertEquals(30, r.masked)
        assertEquals(50, r.compared)
    }

    @Test fun namesMatchTheIosGoldens() {
        assertEquals("dashboard.needs-you.dark-large", SnapshotDiff.goldenName("dashboard", "needs-you", dark = true, largeText = true))
        assertEquals("files.multi-host-gamma.light-small", SnapshotDiff.goldenName("files", "multi-host#gamma", dark = false, largeText = false))
        assertEquals("sdk-gphone64-arm64-API-37", SnapshotDiff.deviceKey("sdk_gphone64_arm64", 37))
        assertEquals("Pixel-9-Pro-API-35", SnapshotDiff.deviceKey("Pixel 9 Pro", 35))
    }
}
