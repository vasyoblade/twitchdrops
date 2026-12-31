// Rasterize the same purple drop and check mark as src/gui.rs at each ICNS scale.
import CoreGraphics
import Foundation
import ImageIO

let output = URL(fileURLWithPath: CommandLine.arguments[1])
let space = CGColorSpace(name: CGColorSpace.sRGB)!

func icon(pixels: Int) -> CGImage {
    let context = CGContext(
        data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
        space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    )!
    let scale = CGFloat(pixels) / 1024
    context.translateBy(x: 0, y: CGFloat(pixels))
    context.scaleBy(x: scale, y: -scale)

    let tile = CGRect(x: 100, y: 100, width: 824, height: 824)
    context.addPath(CGPath(roundedRect: tile, cornerWidth: 182, cornerHeight: 182, transform: nil))
    context.clip()
    let background = CGGradient(
        colorsSpace: space,
        colors: [
            CGColor(red: 0.21, green: 0.19, blue: 0.30, alpha: 1),
            CGColor(red: 0.06, green: 0.06, blue: 0.10, alpha: 1)
        ] as CFArray,
        locations: [0, 1]
    )!
    context.drawLinearGradient(background, start: CGPoint(x: 512, y: 100),
                               end: CGPoint(x: 512, y: 924), options: [])

    context.translateBy(x: 184, y: 190)
    context.scaleBy(x: 656, y: 656)
    let drop = CGMutablePath()
    drop.move(to: CGPoint(x: 0.5, y: 0.01))
    drop.addArc(center: CGPoint(x: 0.5, y: 0.58), radius: 0.39,
                startAngle: -.pi / 5, endAngle: .pi * 1.2, clockwise: false)
    drop.closeSubpath()
    context.addPath(drop)
    context.setFillColor(red: 128.0 / 255, green: 78.0 / 255, blue: 237.0 / 255, alpha: 1)
    context.fillPath()

    context.setStrokeColor(red: 1, green: 1, blue: 1, alpha: 1)
    context.setLineCap(.round)
    context.setLineJoin(.round)
    context.setLineWidth(pixels <= 32 ? 0.107 : 0.083)
    context.move(to: CGPoint(x: 0.32, y: 0.58))
    context.addLine(to: CGPoint(x: 0.45, y: 0.71))
    context.addLine(to: CGPoint(x: 0.68, y: 0.48))
    context.strokePath()
    return context.makeImage()!
}

// ICNS contains tagged PNG records. Lengths include each record's 8-byte header.
func record(_ tag: String, _ payload: Data) -> Data {
    var data = Data(tag.utf8)
    var length = UInt32(8 + payload.count).bigEndian
    withUnsafeBytes(of: &length) { data.append(contentsOf: $0) }
    data.append(payload)
    return data
}
let sizes = [("icp4",16), ("ic11",32), ("icp5",32), ("ic12",64),
             ("ic07",128), ("ic13",256), ("ic08",256), ("ic14",512),
             ("ic09",512), ("ic10",1024)]
var records = Data()
for (tag, pixels) in sizes {
    let data = NSMutableData()
    let png = CGImageDestinationCreateWithData(data, "public.png" as CFString, 1, nil)!
    CGImageDestinationAddImage(png, icon(pixels: pixels), nil)
    guard CGImageDestinationFinalize(png) else { fatalError("PNG encoding failed") }
    records.append(record(tag, data as Data))
}
try record("icns", records).write(to: output)
