# 用 Mac 收集 Finance 报销凭证

手机上的拼多多订单和微信账单可用 **iPhone 镜像**查看。淘宝订单优先用已登录的电脑浏览器。已有图片时，直接在 Finance 选 **＋ 新建 → 让 AI 帮我填**，可以跳过安装。

## 1. 选一种取图方式

| 你的 AI 客户端能做什么 | 需要安装什么 |
| --- | --- |
| 已能操作 Mac、查看窗口并保存图片 | 可只装 Skill，让 AI 按队伍的步骤取图 |
| 支持本地 stdio MCP，能接收图片 | 安装 MCP。可搭配 Skill，也可以直接使用下方提示词 |

打开 Mac 的「iPhone 镜像」，由本人完成验证。保持 iPhone 在附近并锁屏，确认 Mac 能看到手机画面。MCP 需要 macOS 15 或更高版本。首次使用请先打开无敏感内容的页面。

### 直接安装 MCP（推荐）

1. 从 [GitHub Releases](https://github.com/EdUHK-Robotics-Team/Finance-system/releases) 下载 `EdUHK-Finance-MCP_版本号_macOS_universal.zip`。通用版包含 Apple 芯片和 Intel 两种架构，无需 Xcode 或管理员权限。
2. 核对来源及发布页的 `SHA256SUMS.txt`，完整解压，双击 **Install MCP.command**。工具尚未获 Apple 公证，若系统提示风险请先查阅 [Apple 说明](https://support.apple.com/zh-cn/102445)。不要关闭系统保护。
3. 在 AI 客户端添加本地 stdio 服务器 `iphone-receipts`，命令用安装器输出的完整路径，参数留空。也可以合并安装目录里的 `codex.toml` 或 `mcp.json` 配置片段。安装器不会更改客户端配置或系统权限。

### 可选安装 Skill 或从源码编译

在终端进入解压后含 `setup.sh` 的目录。仓库内的路径是 `tools/receipts-mac`。源码编译需要 Xcode Command Line Tools，已安装通用版可跳过编译。

```sh
bash setup.sh skill   # 为 Codex 安装操作说明
bash setup.sh mcp     # 编译本机工具并生成配置示例
```

- **Skill** 安装后新开对话，输入 `$iphone-receipts`。安装说明本身不会授予电脑操作权限。
- **MCP** 源码安装也按上面第 3 步配置。重启客户端，用 `mirror_status` 检查权限，再用 `mirror_view` 查看当前画面。
- 若 `screenAccess` 为 false，在「系统设置 → 隐私与安全性 → 屏幕与系统音频录制」检查**实际启动 MCP 的应用**。原生电脑操作工具可能另有授权。本人授权后重启该应用再试。

默认由你翻页，MCP 只查看、保存和配对。需要由 AI 导航时，先读 [控制模式和限制](iphone-receipts/references/control.md)。工具只在本机运行，镜像内容或识别文字可能随对话发送给 AI 服务。请先收起通知，只打开本次所需页面。

## 2. 先试一笔

> 只整理我指定的这一笔订单和对应的付款记录。核对交易后，用同一个五字以内的简称分别保存两张图。列出日期、金额、匹配依据和缺项。先不要上传或建草稿。

| 凭证 | 保存位置或来源 | 放入 Finance 的条件 |
| --- | --- | --- |
| 送达截图 | `~/Downloads/原始记录/` | 平台明确显示送达或签收，填入 `delivered` |
| 付款记录 | `~/Downloads/付款记录/` | 支付渠道显示付款成功，核对交易号、时间和实付，填入 `payment` |
| 实物照片 | 本人另拍 | 填入 `photo`，没有可先留空 |

拼多多尽量展开物流单号和各项时间。[淘宝订单详情](iphone-receipts/references/taobao.md)必须显示收货信息。同名只方便找图，无法唯一匹配时请本人确认。一张图只能用于一类凭证。

## 3. 在 Finance 检查后存草稿

登录 Finance，点击 **＋ 新建 → 让 AI 帮我填 → 复制**。把提示词交给能运行本机命令的 AI，再附上选定的文件简称和以下要求。

> 只填写我选中的付款，每次付款建一笔。商品标题从商品页逐字复制，看不全就问我。先查已有申请并核对金额，通过检查后保存草稿。列出全部商品标题、规格、数量、实付、运费、优惠、合计及待补凭证，不要提交。

AI 按 [填报步骤](iphone-receipts/references/finance.md) 将已核对的图片路径交给 Finance CLI。`check` 在本机检查，`create` 会保存草稿并上传所附凭证。收到疑似重复提示时先核对原申请。队员核对完毕后再决定是否提交。

<details>
<summary>测试、更新与移除</summary>

运行 `bash test.sh` 使用模拟窗口自检。另需验证 Finance 时，设置 `FINANCE_CLI` 为本机 `eduhk-finance-cli` 可执行文件的绝对路径。自检只调用模板和本地检查，真机取图需单独确认。

安装脚本遇到已有版本会停止。更新前退出客户端，备份对应目录。移除时先从客户端移除该 MCP 配置，再移走 `~/Library/Application Support/iPhone-Receipts` 和 `~/.agents/skills/iphone-receipts` 中已安装的组件，保留自己的凭证。

</details>
