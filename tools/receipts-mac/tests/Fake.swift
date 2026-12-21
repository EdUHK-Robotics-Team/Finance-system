#if SIMULATED
import Foundation
import CoreGraphics
import CoreText

enum Backend {
    static var store: Store {
        let path = ProcessInfo.processInfo.environment["TEST_OUTPUT"]!
        return Store(downloads: URL(fileURLWithPath: path))
    }
    static func status() -> Map { ["simulated":true] }
    static func focus() throws {}
    static func capture() async throws -> Shot {
        let ctx = CGContext(data:nil,width:640,height:1280,bitsPerComponent:8,bytesPerRow:640*4,space:CGColorSpaceCreateDeviceRGB(),bitmapInfo:CGImageAlphaInfo.premultipliedLast.rawValue)!
        ctx.setFillColor(gray:0.8,alpha:1)
        ctx.fill(CGRect(x:0,y:0,width:640,height:1280))
        ctx.setFillColor(gray:0.1,alpha:1)
        ctx.fill(CGRect(x:20,y:650,width:600,height:300))
        let font = CTFontCreateWithName("Helvetica" as CFString, 56, nil)
        let row = NSAttributedString(string: "DEMO 120.00", attributes: [NSAttributedString.Key(kCTFontAttributeName as String):font])
        ctx.setFillColor(gray:0,alpha:1)
        ctx.textPosition = CGPoint(x:40,y:380)
        CTLineDraw(CTLineCreateWithAttributedString(row),ctx)
        let dir = store.downloads.deletingLastPathComponent()
        if FileManager.default.fileExists(atPath:dir.appendingPathComponent("changed").path) {
            ctx.fill(CGRect(x:0,y:0,width:640,height:270))
        }
        let moved = FileManager.default.fileExists(atPath:dir.appendingPathComponent("moved").path)
        return Shot(image:ctx.makeImage()!,rect:CGRect(x:moved ? 1 : -640,y:10,width:320,height:640),window:17,pid:42)
    }
    static func input(_ action:String,shot:Shot,point:CGPoint,value:String,foreground:Bool) throws {
        guard point == CGPoint(x:-479.75,y:330.25) else { throw Issue("Incorrect display mapping") }
        // 输入测试只验证坐标换算，避免发送真实输入。
    }
}
#endif
