# EdUHK Robotics Finance

队伍报销与采购系统：Rust 桌面客户端（macOS / Windows / Debian）+ Docker 服务端。

| 目录 | 内容 |
| --- | --- |
| `crates/core` | 两端共用的规则：编号、状态机、汇率折算、BOM 解析、凭证压缩、PDF / Excel / FO 表导出 |
| `crates/server` | API、SQLite 数据库、Google 登录、汇率抓取、备份、管理控制台 |
| `crates/client` | 桌面客户端 |
| `crates/secret` | 用系统钥匙串保存登录令牌；记住本机资料放在哪里 |
| `crates/i18n`、`crates/i18n-macro` | 界面文字简转繁；改了界面文字后运行 `tools/update-s2hk.py`，漏了测试会报错 |
| `crates/cli` | 供 AI 助手调用的命令行接口 `eduhk-finance-cli` |
| `deploy` | Dockerfile、compose、环境变量样例 |
| `packaging`、`.github/workflows` | 三个平台的安装包 |

- [部署、Google 登录与管理](docs/部署与管理.md)
- [业务规则](docs/业务规则.md)
- [架构设计](docs/架构设计.md) · [界面设计](docs/界面设计.md) · [设计决策](docs/设计决策.md)
- [开发指南](docs/开发指南.md) · [分支管理与版本发布](docs/分支管理.md)；开发约定见 [AGENTS.md](AGENTS.md)
- [安全说明](docs/安全说明.md) · [报告漏洞](SECURITY.md)（请不要在公开 Issue 里描述漏洞）

## 开发

```sh
cargo test          # 包含启动真实服务端的端到端测试
cargo run -p finance-server -- add-user you@example.com "Your Name" finance
cargo run -p finance-server                                # http://127.0.0.1:8080
cargo run -p finance-server -- client-token you@example.com  # 未配置 Google 时的登录口令
cargo run -p finance-client
```

同一台电脑测试多个账号时，用 `FINANCE_DATA_DIR` 给每个客户端指定不同的资料文件夹；设置后不会出现首次选择位置的画面。

## 打包

- Debian：`cargo build --release -p finance-client -p finance-cli && packaging/build-deb.sh`
- macOS 通用版（Apple Silicon + Intel）：`packaging/build-macos.sh`，需要 Rust 和 Xcode Command Line Tools（`xcode-select --install`）。DMG 打开后是带队徽和拖拽指引的安装窗口，背景图与布局在 `packaging/macos/`
- Windows：在 Linux 上运行 `packaging/build-msi.sh <放 exe 的文件夹>` 生成 MSI，需要 `apt install wixl msitools imagemagick`（Debian 13）。界面和文件清单在 `packaging/windows/`
- 全部平台：推送 `v0.2.0` 这样的版本号标签后，由 GitHub 的 `release` 工作流检查并生成草稿 Release。编译时设置 `FINANCE_SERVER_URL` 可预填服务器地址。

安装包没有购买代码签名证书。首次打开时，macOS 需要在“系统设置 → 隐私与安全性”中允许，Windows 需要在 SmartScreen 中选择“仍要运行”。

## 许可

Copyright © 2026 Steven Zhang Yancheng

代码以 [GNU AGPL 3.0](LICENSE) 授权（`AGPL-3.0-only`）。修改后分发，或作为网络服务提供给他人使用时，必须以同样的许可提供对应的源代码。队徽、字体等第三方素材按各自的授权。

队徽来自 [brand-assets](https://github.com/EdUHK-Robotics-Team/brand-assets)，仅限队伍使用。字体为 Noto Sans SC（SIL OFL 1.1）。
