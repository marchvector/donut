import CoreGraphics
import Foundation

// Tests for ios/DonutUITests/SnapshotDiff.swift on the Mac (scripts/snapshot-diff-check.sh),
// and a small CLI over it:
//   snapdiff GOLDEN.png ACTUAL.png [DIFF.png]   exit 0 when they match within the default tolerance.

var failures = 0
func check(_ ok: Bool, _ what: String, line: Int = #line) {
    if !ok { failures += 1; print("FAIL (line \(line)): \(what)") }
}

/// A w×h image filled with one colour, then `edit` applied to its RGBA bytes.
func solid(_ w: Int, _ h: Int, _ rgb: (UInt8, UInt8, UInt8), edit: (inout [UInt8]) -> Void = { _ in }) -> CGImage {
    var b = [UInt8](repeating: 255, count: w * h * 4)
    for p in 0..<(w * h) { b[p * 4] = rgb.0; b[p * 4 + 1] = rgb.1; b[p * 4 + 2] = rgb.2 }
    edit(&b)
    return SnapshotDiff.image(rgba: b, width: w, height: h)!
}

func set(_ b: inout [UInt8], w: Int, x: Int, y: Int, _ rgb: (UInt8, UInt8, UInt8)) {
    let i = (y * w + x) * 4
    b[i] = rgb.0; b[i + 1] = rgb.1; b[i + 2] = rgb.2
}

let args = CommandLine.arguments
if args.count >= 3 {
    guard let g = SnapshotDiff.loadPNG(URL(fileURLWithPath: args[1])), let a = SnapshotDiff.loadPNG(URL(fileURLWithPath: args[2])) else {
        print("can't read the images"); exit(2)
    }
    let o = SnapshotDiff.Options()
    let r = SnapshotDiff.compare(golden: g, actual: a, options: o)
    if args.count >= 4, let d = r.diffImage { try SnapshotDiff.writePNG(d, to: URL(fileURLWithPath: args[3])) }
    print((r.passes(o) ? "match: " : "DIFFERS: ") + r.summary)
    exit(r.passes(o) ? 0 : 1)
}

let w = 100, h = 100
let base = solid(w, h, (18, 18, 20))

// Identical images match with nothing differing.
do {
    let r = SnapshotDiff.compare(golden: base, actual: solid(w, h, (18, 18, 20)))
    check(r.passes(.init()) && r.differing == 0 && r.compared == w * h && r.maxDelta == 0, "identical: \(r.summary)")
}

// Every pixel a little off (colour rounding, anti-aliasing): under the channel tolerance.
do {
    let r = SnapshotDiff.compare(golden: base, actual: solid(w, h, (18 + 10, 18, 20 - 10)))
    check(r.passes(.init()) && r.differing == 0 && r.maxDelta == 10, "small drift should pass: \(r.summary)")
}

// The same drift over the tolerance: every pixel differs.
do {
    let r = SnapshotDiff.compare(golden: base, actual: solid(w, h, (18 + 40, 18, 20)))
    check(!r.passes(.init()) && r.differing == w * h, "large drift should fail: \(r.summary)")
}

// A small change (one pixel in 10 000) is within the default 0.2 %; a 10×10 block (1 %) isn't.
do {
    let one = solid(w, h, (18, 18, 20)) { set(&$0, w: w, x: 50, y: 50, (255, 255, 255)) }
    let r1 = SnapshotDiff.compare(golden: base, actual: one)
    check(r1.passes(.init()) && r1.differing == 1, "one pixel: \(r1.summary)")
    let block = solid(w, h, (18, 18, 20)) { b in for y in 10..<20 { for x in 30..<40 { set(&b, w: w, x: x, y: y, (255, 0, 0)) } } }
    let r2 = SnapshotDiff.compare(golden: base, actual: block)
    check(!r2.passes(.init()) && r2.differing == 100, "a 10x10 block: \(r2.summary)")
    // A stricter fraction fails the single pixel too.
    check(!r1.passes(.init(maxDifferingFraction: 0)), "zero tolerance should fail one pixel")

    // The diff image marks exactly the changed pixels in red, with the y axis the right way up.
    let d = SnapshotDiff.rgba(r2.diffImage!)
    let red = { (x: Int, y: Int) -> Bool in let i = (y * w + x) * 4; return d[i] == 255 && d[i + 1] == 0 && d[i + 2] == 0 }
    check(red(30, 10) && red(39, 19), "diff image marks the block")
    check(!red(29, 10) && !red(40, 19) && !red(30, 20) && !red(35, 90), "diff image marks only the block")

    // Masking the block (the status bar clock, the keyboard) makes it match.
    let masked = SnapshotDiff.Options(masks: [CGRect(x: 30, y: 10, width: 10, height: 10)])
    let r3 = SnapshotDiff.compare(golden: base, actual: block, options: masked)
    check(r3.passes(masked) && r3.differing == 0 && r3.compared == w * h - 100, "masked block: \(r3.summary)")
    // A mask in the wrong place (flipped y) does not.
    let flipped = SnapshotDiff.Options(masks: [CGRect(x: 30, y: 80, width: 10, height: 10)])
    check(!SnapshotDiff.compare(golden: base, actual: block, options: flipped).passes(flipped), "mask must be top-down")
    // Masks outside the image are clamped, not a crash.
    let wild = SnapshotDiff.Options(masks: [CGRect(x: -50, y: -50, width: 500, height: 20), CGRect(x: 200, y: 200, width: 5, height: 5)])
    check(SnapshotDiff.compare(golden: base, actual: block, options: wild).differing == 100, "out-of-range masks")
}

// Alpha counts too (a view that turned translucent).
do {
    let clear = solid(w, h, (18, 18, 20)) { b in for p in 0..<(w * h) { b[p * 4 + 3] = 0; b[p * 4] = 0; b[p * 4 + 1] = 0; b[p * 4 + 2] = 0 } }
    check(!SnapshotDiff.compare(golden: base, actual: clear).passes(.init()), "alpha change should fail")
}

// Another size (a different device, a rotated screen) never matches.
do {
    let r = SnapshotDiff.compare(golden: base, actual: solid(w, h + 1, (18, 18, 20)))
    check(r.sizeMismatch && !r.passes(.init()) && r.diffImage == nil, "size mismatch")
}

// PNG round trip: what the runner writes is what it reads back.
do {
    let dir = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("snapdiff-\(getpid())")
    defer { try? FileManager.default.removeItem(at: dir) }
    let img = solid(w, h, (18, 18, 20)) { set(&$0, w: w, x: 3, y: 7, (200, 100, 50)) }
    let url = dir.appendingPathComponent("nested/a.png")
    try SnapshotDiff.writePNG(img, to: url)
    let back = SnapshotDiff.loadPNG(url)
    check(back != nil, "png reads back")
    if let back {
        let r = SnapshotDiff.compare(golden: img, actual: back, options: .init(channelTolerance: 0, maxDifferingFraction: 0))
        check(r.passes(.init(channelTolerance: 0, maxDifferingFraction: 0)), "png round trip is lossless: \(r.summary)")
    }
    check(SnapshotDiff.loadPNG(dir.appendingPathComponent("missing.png")) == nil, "a missing golden is nil")
}

// Masks that hide most of the screen (or all of it) fail the comparison, however well the
// little that is left matches.
do {
    let all = SnapshotDiff.Options(masks: [CGRect(x: 0, y: 0, width: w, height: h)])
    let r = SnapshotDiff.compare(golden: base, actual: base, options: all)
    check(r.compared == 0 && !r.passes(all), "a fully masked image must not pass: \(r.summary)")
    let third = SnapshotDiff.Options(masks: [CGRect(x: 0, y: 0, width: w, height: 30)])
    check(SnapshotDiff.compare(golden: base, actual: base, options: third).passes(third) == false, "30 % masked is over the 25 % cap")
    let fifth = SnapshotDiff.Options(masks: [CGRect(x: 0, y: 0, width: w, height: 20)])
    let r5 = SnapshotDiff.compare(golden: base, actual: base, options: fifth)
    check(r5.passes(fifth) && abs(r5.maskedFraction - 0.2) < 1e-9, "20 % masked passes: \(r5.summary)")
    // Chrome (keyboard, status bar) doesn't count: 40 % keyboard + 20 % volatile of the rest passes.
    let chrome = SnapshotDiff.Options(masks: [CGRect(x: 0, y: 0, width: w, height: 12)], fixedMasks: [CGRect(x: 0, y: 60, width: w, height: 40)])
    let rc = SnapshotDiff.compare(golden: base, actual: base, options: chrome)
    check(rc.passes(chrome) && abs(rc.maskedFraction - 0.2) < 1e-9, "chrome masks don't count: \(rc.summary)")
}

// measuredContrast (the accessibility audit's contrast override): text's own pixels, not
// whatever else is in its frame.
do {
    let white: (UInt8, UInt8, UInt8) = (255, 255, 255)
    let rect = CGRect(x: 0, y: 0, width: w, height: h)
    // Black "glyphs" on white (10 % of the pixels): ~21:1.
    let crisp = solid(w, h, white) { b in for y in 40..<50 { for x in 0..<w { set(&b, w: w, x: x, y: y, (0, 0, 0)) } } }
    check((SnapshotDiff.measuredContrast(crisp, rect) ?? 0) > 15, "black on white: \(String(describing: SnapshotDiff.measuredContrast(crisp, rect)))")
    // Faint grey text (#AAAAAA, ~2.3:1) beside a black icon in the same frame: still faint.
    let faint = solid(w, h, white) { b in
        for y in 40..<50 { for x in 0..<w { set(&b, w: w, x: x, y: y, (170, 170, 170)) } }
        for y in 10..<14 { for x in 0..<w { set(&b, w: w, x: x, y: y, (0, 0, 0)) } }
    }
    let m = SnapshotDiff.measuredContrast(faint, rect) ?? 99
    check(m < 4.5, "faint text beside a dark icon measured \(m)")
    check(m > 2 && m < 2.6, "and as the faint text's own ratio (~2.3): \(m)")
    // White text on a near-black sidebar: high.
    let sidebar = solid(w, h, (20, 20, 22)) { b in for y in 30..<45 { for x in 10..<90 { set(&b, w: w, x: x, y: y, white) } } }
    check((SnapshotDiff.measuredContrast(sidebar, rect) ?? 0) > 12, "white on near-black")
    // A small glyph: a black core (4 %) with a wider grey anti-aliased fringe (12 %, many shades):
    // measured as the core's colour, not the fringe's.
    let glyph = solid(w, h, white) { b in
        for y in 40..<44 { for x in 0..<w { set(&b, w: w, x: x, y: y, (0, 0, 0)) } }
        for y in 28..<40 { for x in 0..<w { let g = UInt8(60 + (y - 28) * 14 + x % 7); set(&b, w: w, x: x, y: y, (g, g, g)) } }
    }
    check((SnapshotDiff.measuredContrast(glyph, rect) ?? 0) > 15, "a glyph's core decides: \(String(describing: SnapshotDiff.measuredContrast(glyph, rect)))")
    // No text at all: no measurement (never an override).
    check(SnapshotDiff.measuredContrast(solid(w, h, white), rect) == nil, "a blank frame measures nothing")
}

if failures > 0 { print("snapshot diff: \(failures) failed"); exit(1) }
print("snapshot diff ok")
