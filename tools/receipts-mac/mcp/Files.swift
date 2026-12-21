import Foundation
import Darwin

struct Issue: Error, CustomStringConvertible {
    let description: String
    init(_ text: String) { description = text }
}

typealias Map = [String: Any]

struct Store {
    let downloads: URL
    static let kinds = ["order": "原始记录", "payment": "付款记录"]
    static let extensions = ["png", "jpg", "jpeg", "webp", "heic"]
    static func valid(_ name: String) -> Bool {
        (1...5).contains(name.count) && name.unicodeScalars.allSatisfy {
            CharacterSet.alphanumerics.contains($0) || $0 == "-" || $0 == "_"
        }
    }

    private func folder(_ kind: String, create: Bool) throws -> URL {
        guard let dir = Store.kinds[kind] else { throw Issue("类型只能是 order 或 payment。") }
        let url = downloads.appendingPathComponent(dir, isDirectory: true)
        let fm = FileManager.default
        // 禁止跟随符号链接，避免把私人凭证写到其他位置。
        for path in [downloads.path, url.path] {
            var info = stat()
            if lstat(path, &info) == 0 {
                guard info.st_mode & S_IFMT == S_IFDIR else { throw Issue("文件夹不是普通目录，停止读写。") }
            } else if errno != ENOENT { throw Issue("无法检查下载目录权限。") }
        }
        if create {
            try fm.createDirectory(at: url, withIntermediateDirectories: true,
                                   attributes: [.posixPermissions: 0o700])
        }
        return url
    }

    private func names(_ kind: String) throws -> [String] {
        let url = try folder(kind, create: false)
        guard FileManager.default.fileExists(atPath: url.path) else { return [] }
        return try FileManager.default.contentsOfDirectory(at: url, includingPropertiesForKeys: [.isRegularFileKey, .isSymbolicLinkKey], options: [.skipsHiddenFiles]).compactMap { file in
            let base = file.deletingPathExtension().lastPathComponent
            guard Store.valid(base), Store.extensions.contains(file.pathExtension.lowercased()),
                  let props = try? file.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey]),
                  props.isRegularFile == true, props.isSymbolicLink != true else { return nil }
            return base
        }
    }

    func pairs() throws -> Map {
        let a = try names("order"), b = try names("payment")
        let same = Set(a).intersection(b)
        let duplicates = Set([a,b].flatMap { arr in Dictionary(grouping: arr, by: { $0 }).filter { $0.value.count > 1 }.keys })
        return ["paired": same.subtracting(duplicates).sorted(), "orderOnly": Set(a).subtracting(b).sorted(),
                "paymentOnly": Set(b).subtracting(a).sorted(), "ambiguous": duplicates.sorted(),
                "note": "仅按文件名核对，未验证图片内容或交易。"]
    }

    func save(_ data: Data, kind: String, name: String) throws -> String {
        guard Store.valid(name) else { throw Issue("简称须为 1 至 5 个汉字、字母、数字、下划线或短横线。") }
        let dir = try folder(kind, create: true)
        let fd = open(dir.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW)
        guard fd >= 0 else { throw Issue("无法打开凭证目录。") }
        defer { close(fd) }
        let dest = name + ".png"
        for ext in Store.extensions {
            var info = stat()
            if fstatat(fd, name + "." + ext, &info, AT_SYMLINK_NOFOLLOW) == 0 || errno != ENOENT {
                throw Issue("该类已有同名图片或不可访问。先核对原图，禁止覆盖。")
            }
        }
        guard try !names(kind).contains(where: { $0.lowercased() == name.lowercased() }) else {
            throw Issue("已有同名凭证，停止写入。")
        }
        let file = openat(fd, dest, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
        guard file >= 0 else { throw Issue("无法新建文件，请检查同名文件和下载目录权限。") }
        let handle = FileHandle(fileDescriptor: file, closeOnDealloc: true)
        do {
            try handle.write(contentsOf: data)
            try handle.close()
        } catch {
            try? handle.close()
            unlinkat(fd, dest, 0)
            throw Issue("写入未完成，请检查磁盘空间。")
        }
        return dir.appendingPathComponent(dest).path
    }
}
