// client/scripts/app-icon.swift OUT.iconset: draws Claude Code Manager Rune's app icon at every size an .icns holds (the
// Tauri app's dark "ccm" tile, crates/app/icons/icon.svg, with an amber "rune" under it so the two tell apart in the Dock)
// into OUT.iconset, for `iconutil -c icns`. CoreGraphics, CoreText and ImageIO only: it opens no window and never
// registers with LaunchServices.
import CoreGraphics
import CoreText
import Foundation
import ImageIO
import UniformTypeIdentifiers

func rgb(_ hex: UInt32) -> CGColor {
    CGColor(srgbRed: CGFloat((hex >> 16) & 0xff) / 255, green: CGFloat((hex >> 8) & 0xff) / 255,
            blue: CGFloat(hex & 0xff) / 255, alpha: 1)
}

/// `text` in the system's bold monospaced face, tracked by `kern` em.
func line(_ text: String, size: CGFloat, color: CGColor, kern: CGFloat) -> CTLine {
    let plain = CTFontCreateUIFontForLanguage(.userFixedPitch, size, nil) ?? CTFontCreateWithName("Menlo-Bold" as CFString, size, nil)
    let font = CTFontCreateCopyWithSymbolicTraits(plain, size, nil, .traitBold, .traitBold) ?? plain
    let attributes: [NSAttributedString.Key: Any] = [
        NSAttributedString.Key(kCTFontAttributeName as String): font,
        NSAttributedString.Key(kCTForegroundColorAttributeName as String): color,
        NSAttributedString.Key(kCTKernAttributeName as String): kern * size,
    ]
    return CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attributes))
}

/// Draws `text` centred across `side` with its baseline `fromTop` of the way down.
func centred(_ text: CTLine, in cx: CGContext, side: CGFloat, fromTop: CGFloat) {
    let width = CGFloat(CTLineGetTypographicBounds(text, nil, nil, nil))
    cx.textPosition = CGPoint(x: (side - width) / 2, y: side * (1 - fromTop))
    CTLineDraw(text, cx)
}

func draw(side: Int) -> CGImage? {
    let s = CGFloat(side)
    guard let space = CGColorSpace(name: CGColorSpace.sRGB),
          let cx = CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0, space: space,
                             bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
    // Apple's icon grid: an 824 pt tile centred on 1024, corner radius about 185.
    let inset = s * 100 / 1024
    let tile = CGRect(x: inset, y: inset, width: s - 2 * inset, height: s - 2 * inset)
    cx.saveGState()
    cx.setShadow(offset: CGSize(width: 0, height: -s * 10 / 1024), blur: s * 28 / 1024, color: CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.3))
    cx.addPath(CGPath(roundedRect: tile, cornerWidth: s * 185 / 1024, cornerHeight: s * 185 / 1024, transform: nil))
    cx.setFillColor(rgb(0x0d1117))
    cx.fillPath()
    cx.restoreGState()
    let rim = tile.insetBy(dx: s * 38 / 1024, dy: s * 38 / 1024)
    cx.addPath(CGPath(roundedRect: rim, cornerWidth: s * 155 / 1024, cornerHeight: s * 155 / 1024, transform: nil))
    cx.setStrokeColor(rgb(0x30363d))
    cx.setLineWidth(max(1, s * 10 / 1024))
    cx.strokePath()
    centred(line("ccm", size: s * 0.27, color: rgb(0x58a6ff), kern: -0.045), in: cx, side: s, fromTop: 0.55)
    centred(line("rune", size: s * 0.12, color: rgb(0xf0883e), kern: 0.02), in: cx, side: s, fromTop: 0.71)
    return cx.makeImage()
}

func write(_ image: CGImage, to url: URL) -> Bool {
    guard let out = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil) else { return false }
    CGImageDestinationAddImage(out, image, nil)
    return CGImageDestinationFinalize(out)
}

guard CommandLine.arguments.count == 2, CommandLine.arguments[1].hasSuffix(".iconset") else {
    FileHandle.standardError.write(Data("usage: app-icon OUT.iconset\n".utf8))
    exit(2)
}
let dir = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
for points in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let name = scale == 1 ? "icon_\(points)x\(points).png" : "icon_\(points)x\(points)@2x.png"
        guard let image = draw(side: points * scale), write(image, to: dir.appendingPathComponent(name)) else {
            FileHandle.standardError.write(Data("app-icon: could not write \(name)\n".utf8))
            exit(1)
        }
    }
}
