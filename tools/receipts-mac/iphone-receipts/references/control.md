# 操作说明

## MCP

先用 `mirror_status` 查看权限。若 `screenAccess` 为 false，请本人检查启动 MCP 的应用的录屏权限并重启该应用。请勿改截整个桌面。镜像画面不可用时停止输入。

| 客户端启动参数 | 可用操作 |
| --- | --- |
| `[]`（默认） | 查看、识别、保存、按文件名配对。由本人翻页 |
| `["--control"]` | 增加聚焦、进程内点按或长按、滚动、拼多多订单号输入。部分系统可能忽略输入 |
| `["--control", "--foreground"]` | 查看和保存，另可聚焦、单击和滚动。会短暂移动 Mac 指针，关闭长按和订单号输入 |

控制模式需辅助功能权限，仅由本人选择并重启客户端生效。前台指针模式下 `foregroundPointer` 为 true。系统鼠标事件可能受弹窗、焦点和指针移动影响。仅限本人在场、未同时操作 Mac、镜像无遮挡且无交易风险的场合。禁止擅自切换模式或模拟其他输入。

1. 若有 mirror_status 就先查看，缺少时直接用 mirror_view。running 只说明镜像程序在运行。让本人在 Mac 打开并连接 iPhone 镜像，手机在附近且上锁。本人处理 Touch ID 和系统授权。连接后查看 mirror_view，确认目标应用，勿进入无关记录。
2. 默认无输入工具。若本人已在客户端启用 --control 且要求代操作，可用 mirror_focus 将已打开的镜像带到前台，再查看。每次只做一个动作，之后重新查看。坐标传整数，按镜像窗口整张图片计算，包含上边距。不要将示例坐标跨窗口复用。
3. mirror_tap 接受 frame、x、y 和可选 gesture（tap 或 hold）。mirror_scroll 接受 frame、x、y 和 direction（down 或 up），方向以看到的新内容为准。mirror_order_number 仅在已经点中且确认为空白的拼多多订单搜索框中使用，传最新 frame、框中心 x、y 和 order，格式为六位数字、短横线、十二至二十位数字。该动作不会点击或提交。重新读回完整号码，逐字一致才点搜索。不支持任意文字、通用按键、解锁、读剪贴板或切换手机应用，让本人切换或用客户端允许的原生工具。
4. 镜像获焦可能改变画面。点击没有效果时重新查看，确认滚动已停、无弹窗且焦点正确，仍无变化就交由本人导航。不要用系统范围的鼠标事件兜底。截图及 OCR 可能含来自别的应用的横幅通知，等通知消失再取凭证。
5. 用 mirror_save 保存核对过的预览，例为 `{"kind":"order","name":"电机座","frame":"替换为本次返回值"}`。成功返回本机路径。新图需重新调用 mirror_view。保存的是上次取到的整张窗口图，不是调用保存时的实时新图。遇到限制不要覆写或将第二类凭证冒充为第一类。

## 原生电脑工具

遵循客户端当前提供的文档。对支持 cua_repl 的 Mac 客户端，优先通过应用状态找窗口，必要时用窗口截图重新定位。观察窗口移动或缩放后的新尺寸。不要通过命令行或脚本模拟 UI 操作来规避客户端限制。

如果当前工具允许在 REPL 中处理截图文件，可按下例保存。先按工具文档独立获取镜像应用对象 phone，再在一次调用中预览原始字节，核实内容后才执行下一段。不要使用剪贴板传输截图。若工具要求审批，遵守其写入范围与审批流程。

```js
await phone.getAXState({emit:false})
var receiptImage = await phone.getScreenshot({emit:false})
await nodeRepl.emitImage(receiptImage)
```

只在用户要求的目录内以不覆盖方式写入，示例适用默认下载目录。切换页面后重新预览。

```js
var saveReceipt = async (bytes,kind,name)=>{
  const fs=await import('node:fs/promises'), os=await import('node:os'), path=await import('node:path')
  if (!['原始记录','付款记录'].includes(kind) || !/^[\p{L}\p{N}_-]{1,5}$/u.test(name)) throw Error('检查类型和简称')
  const base=path.join(os.homedir(),'Downloads'), dir=path.join(base,kind)
  if (!(await fs.lstat(base)).isDirectory()) throw Error('下载目录异常')
  await fs.mkdir(dir,{recursive:true,mode:0o700})
  if (!(await fs.lstat(dir)).isDirectory()) throw Error('凭证目录异常')
  const ext=bytes[0]===255&&bytes[1]===216?'jpg':bytes[0]===137&&bytes[1]===80?'png':null
  if(!ext) throw Error('未知图片格式')
  if((await fs.readdir(dir)).some(f=>path.parse(f).name.toLowerCase()===name.toLowerCase())) throw Error('存在同名文件')
  const file=path.join(dir,name+'.'+ext)
  await fs.writeFile(file,bytes,{flag:'wx',mode:0o600})
  return file
}
nodeRepl.write(await saveReceipt(receiptImage,'原始记录','电机座'))
```

## 故障处理

- 出现 iPhone in Use 时请本人锁上手机。iPhone Mirroring Is Locked 表示 Mac 上仍需独立认证。手机或 Mac 已解锁并不能证明镜像已连接。
- noWindowsAvailable 或点击偏移时，先重新获取窗口状态。把镜像恢复为竖屏、标准大小、取消最小化，若使用外接屏幕，可在镜像的“窗口”菜单选择移至内建显示器，再读图定位。无内建屏幕时移到主显示器。
- 出现受保护的空白图片，停止自动采集并请本人提供允许使用的凭证。截图权限与辅助功能权限分别检查，勿尝试绕开。
- 本人同时在操作手机、元素失效、订单不符时，丢弃旧坐标，确认当前页面再继续。已进入用户指定页面就不要来回翻找。
