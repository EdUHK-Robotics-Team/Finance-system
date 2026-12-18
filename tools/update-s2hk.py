#!/usr/bin/env python3
"""更新 crates/i18n/src/s2hk.txt。新增或修改界面文字后运行一次。

需要：pip install opencc-python-reimplemented（仅开发时使用，程序本身不依赖）
对照表列出源码里出现的每一个汉字；测试会检查有没有遗漏。
"""
import pathlib, re
from opencc import OpenCC

ROOT = pathlib.Path(__file__).resolve().parent.parent
# 香港习惯用语，以及单字转换会出错的词。
PHRASES = {
    "服务器": "伺服器", "登录": "登入", "退出登录": "登出", "账号": "帳號", "文件夹": "資料夾", "文件": "檔案", "默认": "預設", "网络": "網絡",
    "汇丰": "滙豐", "保存": "儲存", "缓存": "快取", "邮箱": "電郵", "软件": "軟件", "打开": "開啟", "截图": "截圖", "信息": "資料", "复制": "複製",
    "只需": "只需", "只有": "只有", "之后": "之後", "以后": "以後", "然后": "然後", "最后": "最後", "系统": "系統", "联系": "聯絡", "关系": "關係",
    "准确": "準確", "准备": "準備", "批准": "批准", "核准": "核准", "里": "裏", "杯头": "杯頭", "发给": "發給", "重复": "重複", "恢复": "恢復", "回复": "回覆",
    "运行": "執行", "支持": "支援", "识别": "識別", "粘贴": "貼上", "链接": "連結", "导入": "匯入", "导出": "匯出", "搜索": "搜尋", "设置": "設定",
    "分钟": "分鐘", "签收": "簽收", "注明": "註明", "备注": "備註", "程序": "程式", "字段": "欄位", "丢失": "遺失", "超时": "逾時", "点击": "按一下",
    "说": "說", "阅": "閱", "启": "啟", "兑": "兌", "为": "為", "线": "線", "众": "眾", "群": "群",
}
src = "".join(p.read_text("utf-8") for d in ("core", "server", "client") for p in (ROOT / "crates" / d / "src").rglob("*.rs"))
cc = OpenCC("s2hk")
han = sorted(set(re.findall(r"[\u4e00-\u9fff]", src)))
out = ["# 由 tools/update-s2hk.py 生成，请勿手改。字形对照来自 OpenCC（Apache-2.0）。"]
out += [f"{k} {v}" for k, v in sorted(PHRASES.items()) if len(k) > 1]
out += [f"{c} {PHRASES.get(c) or cc.convert(c)}" for c in han]
(ROOT / "crates/i18n/src/s2hk.txt").write_text("\n".join(out) + "\n", "utf-8")
print(f"{len(han)} 字，{len(PHRASES)} 词")
