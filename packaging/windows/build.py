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
        # Tab 顺序按位置从上到下、从左到右；wixl 会漏掉路径框。错误对话框由系统排列。
        if c[2] in ("PushButton", "PathEdit", "DirectoryCombo", "DirectoryList", "ListBox") and c[0] != "FinErrorDlg":
            order.setdefault(c[0], []).append(((int(c[4]), int(c[3])), c))
    for cs in order.values():
        cs.sort(key=lambda x: x[0])
        for i, (_, c) in enumerate(cs):
            c[10] = cs[(i + 1) % len(cs)][1][1]
    return "\r\n".join("\t".join(c) for c in rows)


left = set(range(len(texts)))
for table in run("msiinfo", "tables", out).decode().split():
    if table.startswith("_"):
        continue
    idt = run("msiinfo", "export", out, table).decode("utf-8")
    new = idt
    if "@@" in idt:
        new = re.sub(r"@@(\d{3})@@", lambda m: (left.discard(int(m[1])), texts[int(m[1])])[1], idt)
    if table == "Control":
        new = fix_controls(new)
    if new != idt:
        f = tmp / f"{table}.idt"
        f.write_bytes(new.encode("utf-8"))
        run("msibuild", out, "-i", f)
if left:
    sys.exit(f"这些文字没有写进安装包：{[texts[i] for i in left]}")

uuid = re.search(r"\{[0-9A-F-]{36}\}", run("msiinfo", "suminfo", out).decode(errors="replace")).group(0)
run("msibuild", out, "-s", "EdUHK Robotics Finance", "EdUHK Robotics Team", "x64;2052", uuid)
shutil.rmtree(tmp)
