// Makes the pictures of the program's icon from the logo: `swift icon.swift logo.png Pane.iconset`
import AppKit
let logo = NSImage(contentsOfFile: CommandLine.arguments[1])!
let dir = CommandLine.arguments[2]
for (points, scale) in [(16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2)] {
    let n = points * scale
    let r = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: n, pixelsHigh: n, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: r)
    NSGraphicsContext.current!.imageInterpolation = .high
    // The measures of Apple's grid: a tile of 824 in 1024, with a shadow under it.
    let k = CGFloat(n) / 1024
    let tile = NSBezierPath(roundedRect: NSRect(x: 100 * k, y: 100 * k, width: 824 * k, height: 824 * k), xRadius: 185 * k, yRadius: 185 * k)
    NSGraphicsContext.saveGraphicsState()
    let s = NSShadow()
    s.shadowOffset = NSSize(width: 0, height: -10 * k)
    s.shadowBlurRadius = 20 * k
    s.shadowColor = NSColor.black.withAlphaComponent(0.3)
    s.set()
    NSColor.white.setFill()
    tile.fill()
    NSGraphicsContext.restoreGraphicsState()
    tile.addClip()
    logo.draw(in: NSRect(x: 112 * k, y: 112 * k, width: 800 * k, height: 800 * k))
    NSGraphicsContext.current!.flushGraphics()
    let name = scale == 1 ? "icon_\(points)x\(points).png" : "icon_\(points)x\(points)@2x.png"
    try! r.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: dir + "/" + name))
}
