import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// Tolerance-based image comparison for the screenshot goldens (#27). CoreGraphics and ImageIO
/// only, so the same file builds in the UI test runner and on the Mac
/// (`scripts/snapshot-diff-check.sh` tests it there).
///
/// A pixel differs when any RGBA channel is more than `channelTolerance` apart (anti-aliasing
/// and colour-space rounding stay under it). An image matches when no more than
/// `maxDifferingFraction` of its unmasked pixels differ. Masks (pixel rects) are left out of both
/// counts: the status bar clock, the system keyboard.
enum SnapshotDiff {
    struct Options: Equatable {
        var channelTolerance: Int = 16
        var maxDifferingFraction: Double = 0.002
        var masks: [CGRect] = []
    }

    struct Result {
        let width: Int
        let height: Int
        /// The images have different pixel sizes: nothing else was compared.
        let sizeMismatch: Bool
        let differing: Int
        /// Unmasked pixels compared.
        let compared: Int
        /// The largest channel delta seen (0...255).
        let maxDelta: Int
        /// Changed pixels in red over a dimmed copy of the actual image (nil on a size mismatch).
        let diffImage: CGImage?

        var fraction: Double { compared == 0 ? 0 : Double(differing) / Double(compared) }

        func passes(_ o: Options) -> Bool { !sizeMismatch && fraction <= o.maxDifferingFraction }

        var summary: String {
            sizeMismatch ? "size mismatch" :
                String(format: "%d of %d pixels differ (%.4f%%), max channel delta %d", differing, compared, fraction * 100, maxDelta)
        }
    }

    /// RGBA8, premultiplied last, sRGB, rows top-down.
    static func rgba(_ image: CGImage) -> [UInt8] {
        let w = image.width, h = image.height
        var bytes = [UInt8](repeating: 0, count: w * h * 4)
        let space = CGColorSpace(name: CGColorSpace.sRGB)!
        bytes.withUnsafeMutableBytes { buf in
            let ctx = CGContext(data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        }
        return bytes
    }

    static func image(rgba bytes: [UInt8], width w: Int, height h: Int) -> CGImage? {
        let space = CGColorSpace(name: CGColorSpace.sRGB)!
        guard let provider = CGDataProvider(data: Data(bytes) as CFData) else { return nil }
        return CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4, space: space,
                       bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                       provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
    }

    static func compare(golden: CGImage, actual: CGImage, options o: Options = Options()) -> Result {
        let w = actual.width, h = actual.height
        guard golden.width == w, golden.height == h else {
            return Result(width: w, height: h, sizeMismatch: true, differing: 0, compared: 0, maxDelta: 255, diffImage: nil)
        }
        let a = rgba(golden), b = rgba(actual)
        // Mask rects are top-down pixel rects, clamped to the image.
        var masked = [Bool](repeating: false, count: w * h)
        for r in o.masks {
            let x0 = max(0, Int(r.minX.rounded(.down))), x1 = min(w, Int(r.maxX.rounded(.up)))
            let y0 = max(0, Int(r.minY.rounded(.down))), y1 = min(h, Int(r.maxY.rounded(.up)))
            guard x0 < x1, y0 < y1 else { continue }
            for y in y0..<y1 { for x in x0..<x1 { masked[y * w + x] = true } }
        }
        var diff = [UInt8](repeating: 0, count: w * h * 4)
        var differing = 0, compared = 0, maxDelta = 0
        for p in 0..<(w * h) {
            let i = p * 4
            if masked[p] {
                diff[i] = 0; diff[i + 1] = 0; diff[i + 2] = 96; diff[i + 3] = 255
                continue
            }
            compared += 1
            var delta = 0
            for c in 0..<4 { delta = max(delta, abs(Int(a[i + c]) - Int(b[i + c]))) }
            maxDelta = max(maxDelta, delta)
            if delta > o.channelTolerance {
                differing += 1
                diff[i] = 255; diff[i + 1] = 0; diff[i + 2] = 0; diff[i + 3] = 255
            } else {
                // Dimmed greyscale of the actual pixel, so the change has context.
                let grey = UInt8((Int(b[i]) + Int(b[i + 1]) + Int(b[i + 2])) / 3 / 3)
                diff[i] = grey; diff[i + 1] = grey; diff[i + 2] = grey; diff[i + 3] = 255
            }
        }
        return Result(width: w, height: h, sizeMismatch: false, differing: differing, compared: compared,
                      maxDelta: maxDelta, diffImage: image(rgba: diff, width: w, height: h))
    }

    static func loadPNG(_ url: URL) -> CGImage? {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
        return CGImageSourceCreateImageAtIndex(src, 0, nil)
    }

    static func pngData(_ image: CGImage) -> Data? {
        let out = NSMutableData()
        guard let dst = CGImageDestinationCreateWithData(out, UTType.png.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dst, image, nil)
        return CGImageDestinationFinalize(dst) ? out as Data : nil
    }

    static func writePNG(_ image: CGImage, to url: URL) throws {
        guard let data = pngData(image) else { throw CocoaError(.fileWriteUnknown) }
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: url, options: .atomic)
    }
}
