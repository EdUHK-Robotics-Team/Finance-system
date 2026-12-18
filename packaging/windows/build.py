"""由 build-msi.sh 调用：生成 MSI，并补上 wixl 做不到的部分。

wixl 遇到中文会崩溃或报错，所以先用 ASCII 占位编译，再把文字写回各个表。
用法：python3 build.py 输出.msi 版本号 exe文件夹 横幅.bmp
"""
import pathlib, re, shutil, subprocess, sys, tempfile

out, version, exes, banner = sys.argv[1:]
out, exes, banner = (str(pathlib.Path(p).resolve()) for p in (out, exes, banner))
here = pathlib.Path(__file__).resolve().parent
assets = here.parent.parent / "crates/client/assets"
tmp = pathlib.Path(tempfile.mkdtemp(dir=pathlib.Path(out).parent))
PAGE = "936"


def run(*a):
    # msiinfo 导出时会把图片写进当前文件夹，所以在临时文件夹里运行。
    r = subprocess.run([str(x) for x in a], capture_output=True, cwd=tmp)
    # wixl 出错时不一定返回非零，所以有任何警告都当作失败。
    if r.returncode or b"CRITICAL" in r.stderr or b"ERROR" in r.stderr:
        sys.exit(f"{a[0]} 失败（{r.returncode}）：{r.stderr.decode(errors='replace')[-2000:]}")
    return r.stdout


# 界面表只有启用 ui 扩展才会生成；给它一个空壳，就不会混进 wixl 自带的英文对话框和图片。
(tmp / "ui").mkdir()
for name in ("CancelDlg", "Common"):
    (tmp / f"ui/{name}.wxs").write_text('<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi"><Fragment /></Wix>')

src = re.sub(r"<!--.*?-->", "", (here / "finance.wxs").read_text("utf-8"), flags=re.S)
texts = []


def hold(m):
    texts.append(m.group(1))
    return f'"@@{len(texts) - 1:03}@@"'


src = re.sub(r'"([^"]*[^\x00-\x7f][^"]*)"', hold, src)
src.encode("ascii")
(tmp / "a.wxs").write_text(src, "ascii")
run("wixl", "-a", "x64", "--ext", "ui", "--extdir", tmp, "-D", f"Version={version}", "-D", f"Bin={exes}", "-D", f"Assets={assets}",
    "-D", f"Icon={assets / 'app-icon.ico'}", "-D", f"Banner={banner}", "-o", out, tmp / "a.wxs")

# 代码页要最先设定。之后用 UTF-8 导入，msibuild 会按代码页存成 GBK。
(tmp / "_ForceCodepage.idt").write_bytes(f"\r\n\r\n{PAGE}\t_ForceCodepage\r\n".encode())
run("msibuild", out, "-i", tmp / "_ForceCodepage.idt")


def fix_controls(idt):
    """列依次为：对话框、控件、类型、X、Y、宽、高、属性、Property、文字、下一个控件、帮助。"""
    rows = [r.split("\t") for r in idt.split("\r\n")]
    order = {}
    for c in rows[3:]:
        if len(c) < 11:
            continue
        if c[1] == "CreditText":
            c[7] = str(int(c[7]) | 0x40)  # 靠右
        if c[2] == "DirectoryCombo":
            c[7] = str(int(c[7]) | 0x70000)  # 列出移动、固定和网络磁盘
        c[10] = ""  # wixl 会给队徽也加指针，先全部清掉
        # Tab 顺序按位置从上到下、从左到右；wixl 会漏掉路径框。错误对话框由系统排列。
        if c[2] in TABBABLE and c[0] != "FinErrorDlg":
            order.setdefault(c[0], []).append(((int(c[4]), int(c[3])), c))
    for cs in order.values():
        cs.sort(key=lambda x: x[0])
        if len(cs) > 1:
            for i, (_, c) in enumerate(cs):
                c[10] = cs[(i + 1) % len(cs)][1][1]
    first.update({d: [c[1] for _, c in cs] for d, cs in order.items()})
    return "\r\n".join("\t".join(c) for c in rows)


def fix_dialogs(idt):
    """起始控件必须在 Tab 环里；wixl 会选中说明文字。"""
    rows = [r.split("\t") for r in idt.split("\r\n")]
    for d in rows[3:]:
        if d[0] in first and d[7] not in first[d[0]]:
            d[7] = d[8] or first[d[0]][0]
    return "\r\n".join("\t".join(d) for d in rows)


TABBABLE = ("PushButton", "PathEdit", "DirectoryCombo", "DirectoryList", "ListBox")
left = set(range(len(texts)))
first = {}  # 对话框 → 按顺序排好的可操作控件，由 fix_controls 填写
# 对话框的起始控件取决于控件顺序，所以 Dialog 要排在 Control 之后。
for table in sorted(run("msiinfo", "tables", out).decode().split(), key=lambda t: t == "Dialog"):
    if table.startswith("_"):
        continue
    idt = run("msiinfo", "export", out, table).decode("utf-8")
    new = idt
    if "@@" in idt:
        new = re.sub(r"@@(\d{3})@@", lambda m: (left.discard(int(m[1])), texts[int(m[1])])[1], idt)
    if table == "Control":
        new = fix_controls(new)
    if table == "Dialog":
        new = fix_dialogs(new)
    if new != idt:
        f = tmp / f"{table}.idt"
        f.write_bytes(new.encode("utf-8"))
        run("msibuild", out, "-i", f)
if left:
    sys.exit(f"这些文字没有写进安装包：{[texts[i] for i in left]}")


def check_tab_order():
    """Tab 顺序必须是经过全部可操作控件的一个环，否则 Windows 打开安装界面时报错 2810。"""
    rows = lambda t: [r.split("\t") for r in run("msiinfo", "export", out, t).decode("utf-8").split("\r\n")[3:] if r]
    controls = rows("Control")
    for d in rows("Dialog"):
        if d[0] == "FinErrorDlg":
            continue
        step = {c[1]: c[10] for c in controls if c[0] == d[0] and c[10]}
        # 只有一个控件时不需要指针。
        seen, at = [], d[7]
        while step and at in step and at not in seen:
            seen.append(at)
            at = step[at]
        if len(seen) != len(step) or (step and at != d[7]):
            sys.exit(f"{d[0]} 的 Tab 顺序不是一个环：从 {d[7]} 开始，{step}")
        if d[7] not in [c[1] for c in controls if c[0] == d[0] and c[2] in TABBABLE]:
            sys.exit(f"{d[0]} 的起始控件 {d[7]} 不能获得焦点")


check_tab_order()
uuid = re.search(r"\{[0-9A-F-]{36}\}", run("msiinfo", "suminfo", out).decode(errors="replace")).group(0)
run("msibuild", out, "-s", "EdUHK Robotics Finance", "EdUHK Robotics Team", "x64;2052", uuid)
shutil.rmtree(tmp)
