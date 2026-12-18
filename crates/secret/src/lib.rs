//! 登录令牌存放在系统钥匙串：macOS 钥匙串、Windows 凭据管理器、Linux Secret Service。
//! 桌面客户端与命令行工具共用同一条目，按数据目录区分。
pub mod place;

use std::{path::Path, sync::mpsc::channel, time::Duration};

const SERVICE: &str = "EdUHK Robotics Finance";

/// 系统可能弹窗等待用户允许；超时按不可用处理，不能让程序一直卡住。
fn with<T: Send + 'static>(dir: &Path, f: impl FnOnce(keyring::Entry) -> keyring::Result<T> + Send + 'static) -> Option<T> {
    // 自动测试不碰真正的钥匙串。
    if std::env::var_os("FINANCE_NO_KEYCHAIN").is_some() { return None; }
    let user = dir.canonicalize().unwrap_or_else(|_| dir.into()).to_string_lossy().into_owned();
    let (tx, rx) = channel();
    std::thread::spawn(move || { let _ = tx.send(keyring::Entry::new(SERVICE, &user).and_then(f)); });
    rx.recv_timeout(Duration::from_secs(90)).ok()?.ok()
}

pub fn get(dir: &Path) -> Option<String> { with(dir, |e| e.get_password()) }

/// 写入后读回核对；返回 false 表示此电脑没有可用的钥匙串。
pub fn set(dir: &Path, token: &str) -> bool {
    let t = token.to_string();
    with(dir, move |e| { e.set_password(&t)?; Ok(e.get_password()? == t) }).unwrap_or(false)
}

pub fn delete(dir: &Path) { with(dir, |e| e.delete_credential()); }
