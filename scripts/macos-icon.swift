// Generate the embedded window icon with: swift scripts/macos-icon.swift assets/drops.png
// Generate the Windows executable icon with: swift scripts/macos-icon.swift assets/drops.ico
// The packaging step uses the same drawing for all ten macOS icon records.
import CoreGraphics
import Foundation
import ImageIO

let output = URL(fileURLWithPath: CommandLine.arguments[1])
let space = CGColorSpace(name: CGColorSpace.sRGB)!

func color(_ rgb: Int, _ opacity: CGFloat = 1) -> CGColor {
    CGColor(colorSpace: space, components: [
        CGFloat((rgb >> 16) & 255) / 255, CGFloat((rgb >> 8) & 255) / 255,
        CGFloat(rgb & 255) / 255, opacity
    ])!
}

func icon(pixels: Int) -> CGImage {
    let c = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8,
                      bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    let scale = CGFloat(pixels) / 1024
    c.translateBy(x: 0, y: CGFloat(pixels))
    c.scaleBy(x: scale, y: -scale)

    func gradient(_ colors: [CGColor], _ from: CGPoint, _ to: CGPoint) {
        let g = CGGradient(colorsSpace: space, colors: colors as CFArray, locations: nil)!
        c.drawLinearGradient(g, start: from, end: to, options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    }
    func glow(_ rgb: Int, _ opacity: CGFloat, _ center: CGPoint, _ radius: CGFloat) {
        let g = CGGradient(colorsSpace: space, colors: [color(rgb, opacity), color(rgb, 0)] as CFArray, locations: nil)!
        c.drawRadialGradient(g, startCenter: center, startRadius: 0, endCenter: center, endRadius: radius, options: [])
    }
    let tile = CGPath(roundedRect: CGRect(x: 100, y: 100, width: 824, height: 824),
                      cornerWidth: 189, cornerHeight: 189, transform: nil)
    c.saveGState()
    c.setShadow(offset: CGSize(width: 0, height: -12 * scale), blur: 24 * scale, color: color(0x140528, 0.32))
    c.addPath(tile)
    c.setFillColor(color(0x6324DE))
    c.fillPath()
    c.restoreGState()
    c.addPath(tile)
    c.clip()
    gradient([color(0xA662FF), color(0x873CFF), color(0x5416C6)],
             CGPoint(x: 410, y: 96), CGPoint(x: 640, y: 920))
    glow(0xF2ABFF, 0.48, CGPoint(x: 220, y: 50), 535)
    glow(0x5354FF, 0.75, CGPoint(x: 935, y: 740), 495)
    glow(0xC45AFF, 0.42, CGPoint(x: 120, y: 890), 480)
    c.setLineWidth(10)
    c.addPath(tile)
    c.replacePathWithStrokedPath()
    c.saveGState()
    c.clip()
    gradient([color(0xFFFFFF, 0.55), color(0xFFFFFF, 0.05), color(0x2D0079, 0.35)],
             CGPoint(x: 512, y: 100), CGPoint(x: 512, y: 924))
    c.restoreGState()

    // Angular speech bubble, stepped tail and two high-contrast bars.
    let mark = CGMutablePath()
    func polygon(_ points: [(Int, Int)]) {
        mark.addLines(between: points.map { CGPoint(x: $0.0, y: $0.1) })
        mark.closeSubpath()
    }
    polygon([(311, 231), (786, 231), (786, 555), (634, 707),
             (521, 707), (392, 836), (392, 707), (238, 707), (238, 304)])
    polygon([(321, 295), (720, 295), (720, 525), (612, 633),
             (502, 633), (429, 706), (429, 633), (321, 633)])
    for x in [438, 583] {
        mark.addRect(CGRect(x: x, y: 367, width: 61, height: 166))
    }

    c.saveGState()
    c.translateBy(x: 0, y: 14)
    c.setShadow(offset: CGSize(width: 0, height: -10 * scale), blur: 24 * scale, color: color(0x24026D, 0.6))
    c.addPath(mark)
    c.setFillColor(color(0x4812A8))
    c.fillPath(using: .evenOdd)
    c.restoreGState()

    c.addPath(mark)
    c.clip(using: .evenOdd)
    gradient([color(0xFFFFFF), color(0xFFFDFF), color(0xEDE3FF)],
             CGPoint(x: 512, y: 230), CGPoint(x: 512, y: 830))
    return c.makeImage()!
}

func png(_ pixels: Int) -> Data {
    let data = NSMutableData()
    let destination = CGImageDestinationCreateWithData(data, "public.png" as CFString, 1, nil)!
    CGImageDestinationAddImage(destination, icon(pixels: pixels), nil)
    guard CGImageDestinationFinalize(destination) else { fatalError("PNG encoding failed") }
    return data as Data
}

func windowsIcon() -> Data {
    let sizes = [16, 24, 32, 48, 64, 128, 256]
    var directory = Data()
    var images = Data()
    func append<T: FixedWidthInteger>(_ value: T) {
        withUnsafeBytes(of: value.littleEndian) { directory.append(contentsOf: $0) }
    }
    append(UInt16(0)) // Reserved
    append(UInt16(1)) // Icon
    append(UInt16(sizes.count))
    let firstImage = 6 + 16 * sizes.count
    for size in sizes {
        let data = png(size)
        let dimension = UInt8(size == 256 ? 0 : size)
        directory.append(contentsOf: [dimension, dimension, 0, 0])
        append(UInt16(1)) // Planes
        append(UInt16(32)) // RGBA
        append(UInt32(data.count))
        append(UInt32(firstImage + images.count))
        images.append(data)
    }
    return directory + images
}

if output.pathExtension == "png" {
    try png(512).write(to: output)
} else if output.pathExtension == "ico" {
    try windowsIcon().write(to: output)
} else {
    // Let macOS choose the correct encoding for legacy and Retina representations.
    precondition(output.pathExtension == "iconset")
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: false)
    for size in [16, 32, 128, 256, 512] {
        let name = "icon_\(size)x\(size)"
        try png(size).write(to: output.appendingPathComponent(name + ".png"))
        try png(size * 2).write(to: output.appendingPathComponent(name + "@2x.png"))
    }
}
