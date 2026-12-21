import AppKit
import ScreenCaptureKit
import ImageIO
import UniformTypeIdentifiers
import Vision

struct Shot {
    let image: CGImage
    let rect: CGRect
    let window: CGWindowID
    let pid: pid_t
    let token = UUID().uuidString
    let created = ProcessInfo.processInfo.systemUptime

    func png() throws -> Data {
        let out = NSMutableData()
        guard let sink = CGImageDestinationCreateWithData(out, UTType.png.identifier as CFString, 1, nil)
        else { throw Issue("PNG 编码器不可用。") }
        CGImageDestinationAddImage(sink, image, nil)
        guard CGImageDestinationFinalize(sink) else { throw Issue("无法生成 PNG。") }
        return out as Data
    }

    func ocr() throws -> [Map] {
        let req = VNRecognizeTextRequest()
        req.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US"]
        req.usesLanguageCorrection = false
        try VNImageRequestHandler(cgImage: image).perform([req])
        return (req.results ?? []).compactMap { row -> Map? in
            guard let line = row.topCandidates(1).first else { return nil }
            return ["text": line.string, "x": Int(row.boundingBox.midX * CGFloat(image.width)),
                    "y": Int((1 - row.boundingBox.midY) * CGFloat(image.height))]
        }
    }

    func point(_ x: Int, _ y: Int) throws -> CGPoint {
        guard x >= 0, x < image.width, y >= 0, y < image.height else { throw Issue("坐标超出截图范围。") }
        let dx = (CGFloat(x) + 0.5) * rect.width / CGFloat(image.width)
        let dy = (CGFloat(y) + 0.5) * rect.height / CGFloat(image.height)
        guard dx > 9, dx < rect.width-9, dy > 40, dy < rect.height-12 else { throw Issue("禁止操作窗口边缘或标题栏。") }
        return CGPoint(x: rect.minX + dx, y: rect.minY + dy)
    }

    // 同时核对整页和局部，防止翻页后点到原坐标上的其他按钮。
    private func gray(_ area: CGRect) throws -> [UInt8] {
        guard let part = image.cropping(to: area),
              let ctx = CGContext(data: nil, width: 48, height: 64, bitsPerComponent: 8,
                                  bytesPerRow: 48, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: 0)
        else { throw Issue("无法比较两次截图。") }
        ctx.draw(part, in: CGRect(x: 0, y: 0, width: 48, height: 64))
        guard let ptr = ctx.data else { throw Issue("没有有效图像数据。") }
        return Array(UnsafeBufferPointer(start: ptr.assumingMemoryBound(to: UInt8.self), count: 48*64))
    }

    func verify(_ other: Shot, x: Int, y: Int) throws {
        guard window == other.window, pid == other.pid, rect == other.rect,
              image.width == other.image.width, image.height == other.image.height else {
            throw Issue("镜像窗口或比例已改变，请重新查看。")
        }
        let full = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        for area in [full, CGRect(x: x-44, y: y-28, width: 88, height: 56).intersection(full)] {
            let a = try gray(area), b = try other.gray(area)
            let changed = zip(a,b).filter { abs(Int($0.0) - Int($0.1)) > 25 }.count
            if changed > a.count / 12 { throw Issue("当前画面与预览不同，请重新查看并定位。") }
        }
    }
}

#if !SIMULATED
enum Backend {
    static let bundle = "com.apple.ScreenContinuity"
    static var app: NSRunningApplication? {
        NSRunningApplication.runningApplications(withBundleIdentifier: bundle).first {
            $0.bundleURL?.path.hasPrefix("/System/Applications/") == true
        }
    }
    static var store: Store { Store(downloads: FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Downloads")) }

    static func status() -> Map {
        ["running": app != nil, "front": app?.isActive ?? false,
         "screenAccess": CGPreflightScreenCaptureAccess(), "accessibility": AXIsProcessTrusted()]
    }
    static func focus() throws {
        guard let app = app, app.isActive || app.activate(options: []) else {
            throw Issue("请在 Mac 打开 iPhone 镜像，连接后切到前台。")
        }
    }
    static func capture() async throws -> Shot {
        guard let app = app else { throw Issue("请打开 Mac 自带的 iPhone 镜像并连接手机。") }
        guard CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() else {
            throw Issue("缺少屏幕录制权限。请本人检查系统设置中实际启动工具的客户端权限，重启后再试。")
        }
        let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
        let matches = content.windows.filter {
            $0.owningApplication?.bundleIdentifier == bundle && $0.owningApplication?.processID == app.processIdentifier &&
            $0.windowLayer == 0 && $0.frame.width >= 200 && $0.frame.height >= 400 &&
            $0.frame.height > $0.frame.width * 1.35
        }
        guard matches.count == 1, let win = matches.first else {
            throw Issue("未找到唯一可见的竖屏镜像窗口。请退出最小化或横屏，关闭弹窗，必要时移至内建显示器。")
        }
        let filter = SCContentFilter(desktopIndependentWindow: win)
        let config = SCStreamConfiguration()
        config.width = Int((win.frame.width * CGFloat(filter.pointPixelScale)).rounded())
        config.height = Int((win.frame.height * CGFloat(filter.pointPixelScale)).rounded())
        config.showsCursor = false
        config.ignoreShadowsSingleWindow = true
        guard config.width > 0, config.height > 0, config.width <= 4096, config.height <= 8192 else {
            throw Issue("镜像画面尺寸异常，请恢复标准大小。")
        }
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        return Shot(image: image, rect: win.frame, window: win.windowID, pid: app.processIdentifier)
    }

    static func checkTarget(_ shot: Shot, point: CGPoint) throws {
        guard AXIsProcessTrusted(), let app = app, app.processIdentifier == shot.pid,
              NSWorkspace.shared.frontmostApplication?.processIdentifier == shot.pid else {
            throw Issue("需要辅助功能权限和位于前台的镜像窗口。请本人核实后重新查看。")
        }
        guard let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [Map] else {
            throw Issue("不能验证窗口。")
        }
        guard let target = rows.first(where: {
            $0[kCGWindowNumber as String] as? UInt32 == shot.window &&
            $0[kCGWindowOwnerPID as String] as? Int32 == shot.pid
        }), let bounds = target[kCGWindowBounds as String] as? Map,
              let rect = CGRect(dictionaryRepresentation: bounds as CFDictionary),
              rect == shot.rect, rect.contains(point),
              (target[kCGWindowAlpha as String] as? Double ?? 1) > 0 else {
            throw Issue("镜像位置发生改变，请重新查看。")
        }
        // 透明浮层可能排在镜像前面，窗口顺序无法说明谁会收到输入。
        // 仅接受指针落在镜像主窗口内的情况。
        var hit: AXUIElement?
        var owner: pid_t = 0
        guard AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(), Float(point.x), Float(point.y), &hit) == .success,
              let element = hit, AXUIElementGetPid(element, &owner) == .success, owner == shot.pid else {
            throw Issue("目标被遮挡或无法确定接收输入的窗口。")
        }
        var parent: CFTypeRef?
        let window: AXUIElement
        if AXUIElementCopyAttributeValue(element, kAXWindowAttribute as CFString, &parent) == .success,
           let parent = parent, CFGetTypeID(parent) == AXUIElementGetTypeID() {
            window = parent as! AXUIElement
        } else { window = element }
        var identifier: CFTypeRef?
        guard AXUIElementCopyAttributeValue(window, kAXIdentifierAttribute as CFString, &identifier) == .success,
              identifier as? String == "iphone-mirroring-main" else {
            throw Issue("无法核实镜像主窗口，停止输入。")
        }
    }

    // 前台模式会移动系统指针，只允许本人在启动时主动选择。
    private static func pointerInput(_ action: String, shot: Shot, point: CGPoint, value: String) throws {
        let tap = action == "mirror_tap" && value == "tap"
        let scroll = action == "mirror_scroll" && ["up", "down"].contains(value)
        guard tap || scroll else { throw Issue("前台指针模式只支持单击和滚动。") }
        func nearTarget() -> Bool {
            guard let cursor = CGEvent(source: nil)?.location else { return false }
            return hypot(point.x - cursor.x, point.y - cursor.y) < 2
        }
        func validate() throws {
            try checkTarget(shot, point: point)
            let modifiers: CGEventFlags = [.maskShift, .maskControl, .maskAlternate, .maskCommand]
            guard CGEventSource.flagsState(.combinedSessionState).intersection(modifiers).isEmpty,
                  !CGEventSource.buttonState(.combinedSessionState, button: .left),
                  !CGEventSource.buttonState(.combinedSessionState, button: .right) else {
                throw Issue("检测到按键或鼠标操作，已停止。")
            }
        }
        func prepare(_ event: CGEvent?) throws -> CGEvent {
            guard let event = event else { throw Issue("无法生成指针事件。") }
            event.location = point
            event.setIntegerValueField(.mouseEventWindowUnderMousePointer, value: Int64(shot.window))
            event.setIntegerValueField(.mouseEventWindowUnderMousePointerThatCanHandleThisEvent, value: Int64(shot.window))
            return event
        }
        func mouse(_ type: CGEventType) throws -> CGEvent {
            try prepare(CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left))
        }
        let move = try mouse(.mouseMoved)
        let start: CGEvent
        var end: CGEvent?
        if tap {
            start = try mouse(.leftMouseDown)
            end = try mouse(.leftMouseUp)
            start.setIntegerValueField(.mouseEventClickState, value: 1)
            end?.setIntegerValueField(.mouseEventClickState, value: 1)
        } else {
            start = try prepare(CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1,
                                        wheel1: value == "down" ? -230 : 230, wheel2: 0, wheel3: 0))
        }
        try validate()
        guard let initial = CGEvent(source: nil)?.location, CGWarpMouseCursorPosition(point) == .success else {
            throw Issue("无法将指针移动到镜像窗口。")
        }
        defer {
            if nearTarget() {
                usleep(140000)
                if nearTarget() { CGWarpMouseCursorPosition(initial) }
            }
        }
        try validate()
        guard nearTarget() else { throw Issue("指针已移动，停止输入。") }
        move.post(tap: .cghidEventTap)
        usleep(130000)
        try validate()
        guard nearTarget() else { throw Issue("指针已移动，停止输入。") }
        start.post(tap: .cghidEventTap)
        if let end = end {
            // 按下后必须释放，避免留下持续按住的鼠标状态。
            usleep(65000)
            end.post(tap: .cghidEventTap)
        }
    }

    static func input(_ action: String, shot: Shot, point: CGPoint, value: String, foreground: Bool) throws {
        if foreground { return try pointerInput(action, shot: shot, point: point, value: value) }
        try checkTarget(shot, point: point)
        // 普通模式只向镜像进程发送事件，失败也不会自动改用系统指针。
        func post(_ event: CGEvent?) throws {
            guard let event = event else { throw Issue("无法生成输入事件。") }
            event.postToPid(shot.pid)
        }
        switch action {
        case "mirror_tap":
            let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: point, mouseButton: .left)
            let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: point, mouseButton: .left)
            down?.setIntegerValueField(.mouseEventClickState, value: 1)
            up?.setIntegerValueField(.mouseEventClickState, value: 1)
            try post(down)
            usleep(value == "hold" ? 740000 : 65000)
            try post(up)
        case "mirror_scroll":
            let ev = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1,
                             wheel1: value == "down" ? -230 : 230, wheel2: 0, wheel3: 0)
            ev?.location = point
            try post(ev)
        case "mirror_order_number":
            let keys: [Character:CGKeyCode] = ["0":29,"1":18,"2":19,"3":20,"4":21,"5":23,"6":22,"7":26,"8":28,"9":25,"-":27]
            for c in value {
                try checkTarget(shot, point: point)
                guard let key = keys[c] else { throw Issue("订单号错误。") }
                try post(CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: true))
                try post(CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: false))
                usleep(34000)
            }
        default: throw Issue("未知输入。")
        }
    }
}
#endif
