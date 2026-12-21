# EdUHK Robotics Finance

队员在 macOS、Windows 或 Debian 客户端申请采购、填写报销和补交凭证。财务在同一客户端审核、查看预算并导出报账材料。

[下载客户端](https://github.com/EdUHK-Robotics-Team/Finance-system/releases) · [macOS 一键安装](#macos-一键安装) · [镜像助手](tools/receipts-mac/README.md) · [部署与管理](docs/部署与管理.md) · [开发指南](docs/开发指南.md)

## 第一次填报

登录后点 **＋ 新建**，按需要选择入口。

| 我要做什么 | 选择 | 准备什么 |
| --- | --- | --- |
| 已付款，申请报销 | **报销** | 每次付款建一笔。准备送达截图、付款记录和实物照片，缺图可后补 |
| 还没买，申请批准 | **采购申请** | 填商品和预计金额，获批并付款后再补实付和凭证 |
| 让 AI 整理资料 | **让 AI 帮我填** | 复制提示词给能运行本机命令的 AI，附上商品链接和凭证位置 |

**商品标题须逐字复制商品页全文。** 文件简称只用于找图。提交前请逐项核对标题、规格、数量和实付金额。

### 用 Mac 从 iPhone 取图（可选）

需要从手机取图时，另装 [镜像助手（MCP）](tools/receipts-mac/README.md)。把下面这段话附在 Finance 提示词后面。

> 只处理我指定的这笔订单。用 iPhone 镜像分别保存送达截图和付款记录。商品页标题看不全就问我。先查重并核对金额，再保存 Finance 草稿。列出全部明细和缺少的凭证，不要提交。

镜像助手默认由你翻页。截图保存在本机，画面或识别文字可能发给你使用的 AI 服务。**保存 Finance 草稿时会上传所附凭证。**

<!-- macos-install:start -->
## macOS 一键安装

保存工作并退出 Finance，在终端运行以下命令。它会安装**最新版本（含预发布版）**，然后尝试启动应用。

```sh
curl -fsSL https://raw.githubusercontent.com/EdUHK-Robotics-Team/Finance-system/main/packaging/macos/install.sh | sh -s -- --prerelease
```

命令会直接运行仓库 `main` 分支的安装脚本。要安装指定版本，请从对应的 [Release](https://github.com/EdUHK-Robotics-Team/Finance-system/releases) 下载 `.dmg`。首次打开时，macOS 仍可能要求确认。
<!-- macos-install:end -->

首次安装请确认版本与团队服务器兼容。应用尚未公证，遇到提示请参阅 [Apple 说明](https://support.apple.com/zh-cn/102445)，来源或校验有问题时请停止安装。后续升级优先使用客户端内更新。

[指定版本和安装位置](docs/开发指南.md#macos-安装选项)

## 项目文档

- **使用与管理**　[业务规则](docs/业务规则.md) · [部署与管理](docs/部署与管理.md) · [安全说明](docs/安全说明.md) · [私密报告漏洞](SECURITY.md)
- **开发与发布**　[开发约定](AGENTS.md) · [本地运行与打包](docs/开发指南.md) · [架构](docs/架构设计.md) · [界面](docs/界面设计.md) · [设计决策](docs/设计决策.md) · [分支与发布](docs/分支管理.md)

## 许可

Copyright © 2026 Steven Zhang Yancheng

代码以 [GNU AGPL 3.0](LICENSE) 授权（`AGPL-3.0-only`）。修改后分发，或作为网络服务提供给他人使用时，必须以同样的许可提供对应的源代码。队徽、字体等第三方素材按各自的授权。

队徽来自 [brand-assets](https://github.com/EdUHK-Robotics-Team/brand-assets)，仅限队伍使用。字体为 Noto Sans SC（SIL OFL 1.1）。
