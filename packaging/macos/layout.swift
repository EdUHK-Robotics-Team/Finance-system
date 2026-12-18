// 在仓库根目录运行 swift packaging/macos/layout.swift，同时排版普通屏和 Retina 的 Finder 安装窗口。
import AppKit

let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
let logo = NSImage(contentsOf: root.appendingPathComponent("crates/client/assets/team-logo-medium.png"))!
let source = try String(contentsOf: root.appendingPathComponent("crates/client/src/setup.rs"), encoding: .utf8)
let credit = source.components(separatedBy: "pub const CREDIT: &str = \"")[1].components(separatedBy: "\"")[0]
let team = "by EdUHK Robotics Team"
precondition(credit.hasPrefix(team + " "))

for scale in [1, 2] {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 660 * scale, pixelsHigh: 440 * scale,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    rep.size = NSSize(width: 660, height: 440)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSGraphicsContext.current?.imageInterpolation = .high
    NSColor.white.setFill()
    NSRect(origin: .zero, size: rep.size).fill()

    // 把队徽和署名放在同一栏，最右端对齐。窗口下缘被裁切时仍能看到完整署名。
    let width: CGFloat = 196
    let height = width * logo.size.height / logo.size.width
    let frame = NSRect(x: (660 - width) / 2, y: 440 - 12 - height, width: width, height: height)
    logo.draw(in: frame)
    func line(_ text: String, top: CGFloat, font: NSFont, color: NSColor) {
        let style: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
        let size = (text as NSString).size(withAttributes: style)
        precondition(size.width <= frame.width)
        (text as NSString).draw(at: NSPoint(x: frame.maxX - size.width, y: 440 - top - size.height), withAttributes: style)
    }
    line(team, top: 101, font: .systemFont(ofSize: 10.5), color: NSColor(srgbRed: 0.36, green: 0.43, blue: 0.40, alpha: 1))
    let author = credit.dropFirst(team.count + 1).components(separatedBy: ", ")
    line(author[0], top: 115, font: .systemFont(ofSize: 12.5, weight: .semibold),
         color: NSColor(srgbRed: 0.25, green: 0.31, blue: 0.29, alpha: 1))
    line(author[1], top: 133, font: .systemFont(ofSize: 10.5, weight: .medium),
         color: NSColor(srgbRed: 0.36, green: 0.43, blue: 0.40, alpha: 1))

    NSColor(srgbRed: 0.83, green: 0.87, blue: 0.85, alpha: 1).setFill()
    NSRect(x: 50, y: 440 - 160, width: 560, height: 1).fill()
    // DMG 只能拖拽复制，提前告诉用户到哪里选择资料位置。
    let hint = "首次開啟應用程式時，可選擇語言、外觀和資料存放位置。" as NSString
    let style: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: 13),
        .foregroundColor: NSColor(srgbRed: 0.36, green: 0.43, blue: 0.40, alpha: 1)]
    let size = hint.size(withAttributes: style)
    hint.draw(at: NSPoint(x: (660 - size.width) / 2, y: 440 - 184 - size.height / 2), withAttributes: style)

    let arrow = NSBezierPath()
    arrow.lineWidth = 3
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    arrow.move(to: NSPoint(x: 288, y: 170))
    arrow.line(to: NSPoint(x: 372, y: 170))
    arrow.move(to: NSPoint(x: 345, y: 197))
    arrow.line(to: NSPoint(x: 372, y: 170))
    arrow.line(to: NSPoint(x: 345, y: 143))
    NSColor(srgbRed: 0.61, green: 0.69, blue: 0.65, alpha: 1).setStroke()
    arrow.stroke()
    NSGraphicsContext.restoreGraphicsState()
    let suffix = scale == 2 ? "@2x" : ""
    try rep.representation(using: .png, properties: [:])!.write(to: root.appendingPathComponent("packaging/macos/background\(suffix).png"))
}
