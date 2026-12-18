# dmgbuild 设置：窗口、背景与图标位置。坐标单位是点，需与 background.png 上的箭头对齐。
import os.path

app = defines["app"]  # noqa: F821  由 dmgbuild -D 传入
here = defines["here"]  # noqa: F821

# LZMA 压缩，macOS 10.15 起支持；应用本身要求 11。
format = "ULMO"
files = [app]
symlinks = {"Applications": "/Applications"}
icon = os.path.join(app, "Contents/Resources/icon.icns")

# 同目录的 background@2x.png 会自动合并，Retina 屏幕上保持清晰。
background = os.path.join(here, "background.png")
# 高度比背景多 28 点，留给标题栏。
window_rect = ((200, 160), (660, 468))
default_view = "icon-view"
icon_size = 120
text_size = 13
icon_locations = {
    os.path.basename(app): (155, 270),
    "Applications": (505, 270),
}
