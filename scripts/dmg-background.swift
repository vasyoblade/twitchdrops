// Finder will draw the two icons at (132, 155) and (428, 155) from the top.
import AppKit

let dir = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let size = NSSize(width: 560, height: 308)
let purple = NSColor(srgbRed: 0.46, green: 0.24, blue: 0.88, alpha: 1)
let ink = NSColor(srgbRed: 0.14, green: 0.12, blue: 0.23, alpha: 1)

for scale in [1, 2] {
    let image = NSBitmapImageRep(bitmapDataPlanes: nil,
        pixelsWide: Int(size.width) * scale, pixelsHigh: Int(size.height) * scale,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    image.size = size
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)
    NSGradient(starting: NSColor(srgbRed: 0.93, green: 0.91, blue: 1, alpha: 1),
               ending: NSColor(srgbRed: 0.99, green: 0.99, blue: 1, alpha: 1))!
        .draw(in: NSRect(origin: .zero, size: size), angle: 90)

    func label(_ string: String, y: CGFloat, font: NSFont, color: NSColor) {
        let text = NSAttributedString(string: string,
            attributes: [.font: font, .foregroundColor: color])
        text.draw(at: NSPoint(x: (size.width - text.size().width) / 2, y: y))
    }

    label("Перетащите Drops в «Программы»", y: 247,
          font: .systemFont(ofSize: 22, weight: .semibold), color: ink)
    label("Если Drops уже установлен, выберите «Заменить».", y: 25,
          font: .systemFont(ofSize: 13), color: ink.withAlphaComponent(0.78))

    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 246, y: 153))
    arrow.line(to: NSPoint(x: 314, y: 153))
    arrow.move(to: NSPoint(x: 298, y: 169))
    arrow.line(to: NSPoint(x: 314, y: 153))
    arrow.line(to: NSPoint(x: 298, y: 137))
    arrow.lineWidth = 5
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    purple.setStroke()
    arrow.stroke()
    NSGraphicsContext.restoreGraphicsState()

    let name = scale == 1 ? "installer.png" : "installer@2x.png"
    try image.representation(using: .png, properties: [:])!.write(to: dir.appendingPathComponent(name))
}
