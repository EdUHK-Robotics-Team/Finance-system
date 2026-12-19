//! 软件更新：版本比较、从 GitHub Releases 里挑选版本和安装包。客户端和服务端共用一个版本号。
use serde::Deserialize;

pub const RELEASES_API: &str = "https://api.github.com/repos/EdUHK-Robotics-Team/Finance-system/releases?per_page=20";
pub const RELEASES_PAGE: &str = "https://github.com/EdUHK-Robotics-Team/Finance-system/releases";
/// 只接受这个地址下的安装包。
pub const DOWNLOADS: &str = "https://github.com/EdUHK-Robotics-Team/Finance-system/releases/download/";

type Key = (Vec<u64>, bool, Vec<(bool, u64, String)>);

/// 0.3.0-rc.2 < 0.3.0-rc.10 < 0.3.0；不是版本号时返回 None。
fn key(v: &str) -> Option<Key> {
    let (num, pre) = v.split_once('-').map_or((v, None), |(a, b)| (a, Some(b)));
    let num = num.split('.').map(|x| x.parse().ok()).collect::<Option<Vec<u64>>>()?;
    let pre_ids = pre.map(|p| p.split('.').map(|x| x.parse().map_or_else(|_| (true, 0, x.to_string()), |n| (false, n, String::new()))).collect()).unwrap_or_default();
    Some((num, pre.is_none(), pre_ids))
}

/// 版本号比较，用于判断客户端、服务端是否过旧。认不出的版本号不算过旧。
pub fn older_than(have: &str, need: &str) -> bool { matches!((key(have), key(need)), (Some(a), Some(b)) if a < b) }

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
    /// “sha256:…”，由 GitHub 计算。
    #[serde(default)]
    pub digest: Option<String>,
}

impl Release {
    pub fn version(&self) -> &str { self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name) }
    /// 适合这台电脑的安装包；没有校验值或不在本仓库的一律不用。
    pub fn package(&self, os: &str, arch: &str) -> Option<&Asset> {
        let end = match (os, arch) {
            ("windows", _) => "_windows_x64.msi",
            ("macos", _) => "_universal.dmg",
            ("linux", "x86_64") => "_amd64.deb",
            ("linux", "aarch64") => "_arm64.deb",
            _ => return None,
        };
        self.assets.iter().find(|a| a.name.ends_with(end) && a.browser_download_url.starts_with(DOWNLOADS) && a.sha256().is_some())
    }
}
impl Asset {
    pub fn sha256(&self) -> Option<&str> {
        self.digest.as_deref()?.strip_prefix("sha256:").filter(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    }
}

/// 比 `have` 新的最高版本。正在用正式版的不推荐预发布版。
/// `limit` 是服务端的版本：客户端不能比服务端新，所以要等服务端先升级。空白表示不限制。
pub fn latest<'a>(list: &'a [Release], have: &str, limit: &str) -> Option<&'a Release> {
    let stable = !have.contains('-');
    list.iter().filter(|r| !r.draft && older_than(have, r.version()) && !older_than(limit, r.version()) && !(stable && r.version().contains('-')))
        .max_by_key(|r| key(r.version()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rel(v: &str) -> Release {
        let a = |end: &str| Asset { name: format!("EdUHK-Finance_{v}{end}"), size: 1, browser_download_url: format!("{DOWNLOADS}v{v}/x{end}"), digest: Some(format!("sha256:{}", "a".repeat(64))) };
        Release { tag_name: format!("v{v}"), draft: false, assets: vec![a("_windows_x64.msi"), a("_universal.dmg"), a("_amd64.deb"), a("_arm64.deb")] }
    }
    #[test]
    fn versions_are_ordered() {
        for (a, b) in [("0.3.0-rc.5", "0.3.0"), ("0.3.0-rc.9", "0.3.0-rc.10"), ("0.2.9", "0.3.0-rc.1"), ("0.3.0", "0.3.1-rc.1"), ("0.3.0-beta.2", "0.3.0-rc.1")] {
            assert!(older_than(a, b) && !older_than(b, a), "{a} < {b}");
        }
        assert!(!older_than("0.3.0-rc.5", "0.3.0-rc.5") && !older_than("0.3.0-rc.5", "") && !older_than("", "0.3.0"));
    }
    #[test]
    fn offers_only_suitable_versions() {
        let mut list = vec![rel("0.3.0-rc.10"), rel("0.3.0-rc.9"), rel("0.3.0"), rel("0.3.1-rc.1"), rel("0.4.0")];
        list[4].draft = true;
        let pick = |have: &str, limit: &str| latest(&list, have, limit).map(|r| r.version().to_string());
        assert_eq!(pick("0.3.0-rc.5", "").as_deref(), Some("0.3.1-rc.1"));
        assert_eq!(pick("0.3.0-rc.5", "0.3.0-rc.10").as_deref(), Some("0.3.0-rc.10"), "不超过服务端的版本");
        assert_eq!(pick("0.2.0", "").as_deref(), Some("0.3.0"), "正式版用户不收到预发布版");
        assert_eq!(pick("0.3.0", ""), None);
    }
    #[test]
    fn packages_must_be_ours_and_verifiable() {
        let mut r = rel("0.3.0");
        assert!(r.package("windows", "x86_64").unwrap().name.ends_with(".msi") && r.package("macos", "aarch64").unwrap().name.ends_with(".dmg"));
        assert!(r.package("linux", "aarch64").unwrap().name.ends_with("_arm64.deb") && r.package("linux", "riscv64").is_none());
        r.assets[0].browser_download_url = "https://github.com/someone/else/releases/download/x.msi".into();
        r.assets[1].digest = None;
        assert!(r.package("windows", "x86_64").is_none() && r.package("macos", "x86_64").is_none());
    }
}
