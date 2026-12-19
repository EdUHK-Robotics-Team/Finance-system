//! 本机资料备份仅导出可恢复的内容，永远不导出认证信息。
use super::*;
use crate::{lang::t, settings::Prefs};
use anyhow::ensure;
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{aead, pbkdf2};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    num::NonZeroU32,
};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"EDUFIN01";
const LIMIT: u64 = 256 * 1024 * 1024;

#[derive(Default)]
pub struct Review {
    pub account: String,
    pub lines: Vec<String>,
    pub matched: Vec<Payment>,
    pub images: Vec<(String, String)>,
}

// 按原文精确比对可编辑内容，不对商品标题裁剪或转换。
pub fn identical(local: &Payment, remote: &Payment) -> bool {
    let mut copy = remote.clone();
    copy.copy_editable_from(local);
    copy == *remote && local.category == remote.category
}

pub fn check_space(target: &Path, bytes: u64) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let parent = target.ancestors().find(|d| d.is_dir()).context(t!("请选择可用的文件夹"))?;
    let path = std::ffi::CString::new(parent.as_os_str().as_bytes())?;
    let mut info = std::mem::MaybeUninit::uninit();
    // SAFETY: statvfs 在返回成功时填写整个结构，路径在调用期间有效。
    let space = unsafe {
        if libc::statvfs(path.as_ptr(), info.as_mut_ptr()) != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        info.assume_init()
    };
    ensure!(
        u64::from(space.f_bavail).saturating_mul(space.f_frsize) >= bytes.saturating_add(1024 * 1024),
        "{}",
        t!("目标磁盘可用空间不足")
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Draft {
    account: String,
    payment: Payment,
}

#[derive(Serialize, Deserialize)]
struct Photo {
    account: String,
    id: String,
    payment: String,
    kind: EvidenceKind,
    data: String,
    digest: String,
}

#[derive(Serialize, Deserialize)]
pub struct Backup {
    pub created: String,
    pub server: String,
    prefs: Prefs,
    drafts: Vec<Draft>,
    photos: Vec<Photo>,
}

impl Store {
    pub fn snapshot(&self) -> Result<Backup> {
        let tx = self.c.unchecked_transaction()?;
        let sound: String = tx.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
        ensure!(sound == "ok", "{}", t!("资料库未通过完整性检查，未生成备份"));
        let counts = self.outstanding()?;
        let mut result = Backup {
            created: chrono::Local::now().to_rfc3339(),
            server: self.get("server").context(t!("缺少服务器地址"))?,
            prefs: self.get("prefs").map(|p| serde_json::from_str(&p)).transpose()?.unwrap_or_default(),
            drafts: vec![],
            photos: vec![],
        };
        let mut size = 0u64;
        {
            let mut st = tx.prepare(
                "SELECT (SELECT value FROM kv WHERE key='account'),id,json FROM payments WHERE dirty
                UNION ALL SELECT account,id,json FROM stash_payments",
            )?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                let data: String = r.get(2)?;
                size += data.len() as u64;
                ensure!(size < LIMIT, "{}", t!("待备份资料超过单次备份上限"));
                let payment: Payment = serde_json::from_str(&data)?;
                ensure!(payment.id == r.get::<_, String>(1)?, "{}", t!("草稿编号不一致"));
                result.drafts.push(Draft { account: r.get(0)?, payment });
            }
        }
        {
            let mut st = tx.prepare(
                "SELECT (SELECT value FROM kv WHERE key='account'),id,payment,kind,jpeg FROM pending
                UNION ALL SELECT account,id,payment,kind,jpeg FROM stash_pending",
            )?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                let jpeg = r.get_ref(4)?.as_blob()?;
                size += (jpeg.len() as u64).div_ceil(3) * 4;
                ensure!(size < LIMIT, "{}", t!("待备份资料超过单次备份上限"));
                result.photos.push(Photo {
                    account: r.get(0)?,
                    id: r.get(1)?,
                    payment: r.get(2)?,
                    kind: r.get::<_, String>(3)?.parse().map_err(anyhow::Error::msg)?,
                    data: STANDARD.encode(jpeg),
                    digest: sha256(jpeg),
                });
            }
        }
        ensure!(result.counts() == counts, "{}", t!("备份条目数量不一致"));
        tx.commit()?;
        result.validate()?;
        Ok(result)
    }
}

fn cipher(password: &str, salt: &[u8]) -> Result<aead::LessSafeKey> {
    let mut key = Zeroizing::new([0u8; 32]);
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(600_000).unwrap(), salt, password.as_bytes(), &mut *key);
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, &*key).map_err(|_| anyhow::anyhow!(t!("无法初始化备份加密")))?,
    ))
}

impl Backup {
    pub fn counts(&self) -> Outstanding {
        Outstanding { drafts: self.drafts.len(), images: self.photos.len() }
    }

    fn accounts(&self) -> BTreeSet<&str> {
        self.drafts.iter().map(|d| d.account.as_str()).chain(self.photos.iter().map(|p| p.account.as_str())).collect()
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            server_ok(&self.server) && chrono::DateTime::parse_from_rfc3339(&self.created).is_ok(),
            "{}",
            t!("备份来源或日期无效")
        );
        let valid = |v: &str| {
            !v.is_empty() && v.len() <= 128 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        };
        let mut seen = BTreeSet::new();
        ensure!(self.accounts().iter().all(|a| !a.is_empty() && a.to_lowercase() == *a), "{}", t!("缺少原始账号信息"));
        for d in &self.drafts {
            ensure!(
                valid(&d.payment.id) && seen.insert((&d.account, &d.payment.id)),
                "{}",
                t!("备份内有重复或无效的草稿编号")
            );
        }
        seen.clear();
        for photo in &self.photos {
            ensure!(
                valid(&photo.id) && valid(&photo.payment) && seen.insert((&photo.account, &photo.id)),
                "{}",
                t!("备份内有重复或无效的凭证编号")
            );
            ensure!(sha256(&STANDARD.decode(&photo.data)?) == photo.digest, "{}", t!("备份中的凭证校验失败"));
        }
        Ok(())
    }

    pub fn write(&self, path: &Path, password: &str, source: &Path) -> Result<()> {
        ensure!(password.trim().chars().count() >= 12, "{}", t!("备份密码至少需要 12 个字符"));
        ensure!(!path.try_exists()?, "{}", t!("请选择新的文件名，已有备份不会被覆盖"));
        let parent = path.parent().context(t!("请选择备份文件夹"))?.canonicalize()?;
        ensure!(
            !parent.starts_with(source.canonicalize()?)
                && !place::default_dir().and_then(|p| p.canonicalize().ok()).is_some_and(|d| parent.starts_with(d)),
            "{}",
            t!("请把备份保存在本机资料文件夹之外")
        );
        let mut payload = Zeroizing::new(serde_json::to_vec(self)?);
        ensure!(payload.len() as u64 <= LIMIT, "{}", t!("备份内容超过 256 MiB，请先同步部分资料"));
        check_space(&parent, payload.len() as u64)?;
        let expected = sha256(&payload);
        let salt = rand::random::<[u8; 32]>();
        let nonce = rand::random::<[u8; 12]>();
        cipher(password, &salt)?
            .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::from(MAGIC), &mut *payload)
            .map_err(|_| anyhow::anyhow!(t!("加密备份失败")))?;
        let mut out = tempfile::NamedTempFile::new_in(&parent)?;
        for part in [MAGIC.as_slice(), &salt, &nonce, &payload] {
            out.write_all(part)?;
        }
        out.as_file().sync_all()?;
        drop(payload);
        // 校验磁盘上的密文及每张图片。只在校验成功后发布，禁止覆盖已有文件。
        let (verified, hash) = Self::read(out.path(), password)?;
        ensure!(hash == expected && verified.counts() == self.counts(), "{}", t!("备份回读校验失败"));
        out.persist_noclobber(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn read(path: &Path, password: &str) -> Result<(Self, String)> {
        let mut f = fs::File::open(path)?;
        let mut header = [0u8; 52];
        ensure!(
            f.metadata()?.is_file() && f.read_exact(&mut header).is_ok() && &header[..8] == MAGIC,
            "{}",
            t!("文件不完整或备份版本不支持")
        );
        let mut bytes = Zeroizing::new(Vec::new());
        f.take(LIMIT + 17).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= LIMIT + 16, "{}", t!("备份文件过大"));
        let plain = cipher(password, &header[8..40])?
            .open_in_place(
                aead::Nonce::try_assume_unique_for_key(&header[40..]).unwrap(),
                aead::Aad::from(MAGIC),
                &mut bytes,
            )
            .map_err(|_| anyhow::anyhow!(t!("密码错误或备份已损坏，原资料未改变")))?;
        let result: Self = serde_json::from_slice(plain).context(t!("无法读取这个版本的备份"))?;
        result.validate()?;
        Ok((result, sha256(plain)))
    }

    // 重新建库并按账号暂存，避免把备份文件里的任意 SQLite 结构或会话带进客户端。
    pub fn restore(
        &self,
        target: &Path,
        active: Option<&Path>,
        remember: impl FnOnce(&Path) -> std::io::Result<()>,
    ) -> Result<Store> {
        self.validate()?;
        let parent = target.parent().context(t!("请选择恢复目录"))?.canonicalize()?;
        ensure!(
            !place::looks_synced(&parent) && !place::looks_synced(target) && !target.try_exists()?,
            "{}",
            t!("请在本机选择一个全新的恢复目录")
        );
        if let Some(active) = active {
            ensure!(!parent.starts_with(active.canonicalize()?), "{}", t!("不能恢复到原资料目录里面"));
        }
        check_space(&parent, serde_json::to_vec(self)?.len() as u64 * 2)?;
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(target)?;
        let result = (|| -> Result<Store> {
            let mut s = Store::open(&target.join(DB))?;
            let tx = s.c.transaction()?;
            for (key, value) in [
                ("server", &self.server),
                ("restore_server", &self.server),
                ("prefs", &serde_json::to_string(&self.prefs)?),
            ] {
                tx.execute("INSERT INTO kv VALUES(?1,?2)", params![key, value])?;
            }
            for account in self.accounts() {
                tx.execute("INSERT INTO kv VALUES(?1,'1')", [format!("review:{account}")])?;
            }
            for d in &self.drafts {
                tx.execute(
                    "INSERT INTO stash_payments VALUES(?1,?2,?3)",
                    params![d.account, d.payment.id, serde_json::to_string(&d.payment)?],
                )?;
            }
            for p in &self.photos {
                tx.execute(
                    "INSERT INTO stash_pending VALUES(?1,?2,?3,?4,?5)",
                    params![p.account, p.id, p.payment, p.kind.code(), STANDARD.decode(&p.data)?],
                )?;
            }
            tx.commit()?;
            s.c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
            ensure!(s.outstanding()? == self.counts(), "{}", t!("恢复后的数量不一致"));
            let check = s.snapshot()?;
            for p in &self.photos {
                ensure!(
                    check.photos.iter().any(|q| q.account == p.account && q.id == p.id && q.digest == p.digest),
                    "{}",
                    t!("恢复后的凭证不完整")
                );
            }
            fs::File::open(target.join(DB))?.sync_all()?;
            remember(target)?;
            Ok(s)
        })();
        if result.is_err() {
            remove_db(target);
            let _ = fs::remove_dir(target);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn user(email: &str) -> User {
        User { id: 1, email: email.into(), name: "A".into(), abbr: "A".into(), is_finance: false, is_admin: false, is_sysadmin: false }
    }

    #[test]
    fn backup_is_private_verified_and_never_replaces_existing_work() {
        std::env::set_var("FINANCE_NO_KEYCHAIN", "1");
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("original");
        let b = tmp.path().join("restored");
        place::create(&a).unwrap();
        let file = tmp.path().join("test.enc");
        let mut s = Store::open(&a.join(DB)).unwrap();
        let server = "https://example.com";
        let password = "test-only passphrase";
        for name in ["alice@example.com", "bob@example.com"] {
            s.sign_in(server, &user(name), "SECRET-token").unwrap();
            let mut p: Payment =
                serde_json::from_str(include_str!("../../../core/tests/fixtures/payment-0.1.0.json")).unwrap();
            p.id = "draft".into();
            p.products[0].title = "螺丝钉【包邮】".into();
            p.note = name.into();
            s.save_local(&p).unwrap();
            s.add_pending("draft", EvidenceKind::Photo, name.as_bytes()).unwrap();
        }
        let raw = s.snapshot().unwrap();
        assert!(!serde_json::to_string(&raw).unwrap().contains("SECRET-token"));
        assert!(raw.write(&a.join("test.enc"), password, &a).is_err());
        raw.write(&file, password, &a).unwrap();
        let packed = fs::read(&file).unwrap();
        assert!(!String::from_utf8_lossy(&packed).contains("alice@"));
        assert!(raw.write(&file, password, &a).is_err());
        assert!(Backup::read(&file, "wrong-password").is_err());
        let (v, _) = Backup::read(&file, password).unwrap();
        let mut damaged = packed;
        damaged[60] ^= 1;
        fs::write(&file, damaged).unwrap();
        assert!(Backup::read(&file, password).is_err());
        assert!(v.restore(&a, None, |_| Ok(())).is_err());
        assert!(v.restore(&b, Some(&a), |_| Err(std::io::Error::other("位置记录失败"))).is_err());
        assert!(!b.exists());
        let mut r = v.restore(&b, Some(&a), |_| Ok(())).unwrap();
        assert_eq!(r.outstanding().unwrap(), Outstanding { drafts: 2, images: 2 });
        assert!(r.token().is_none() && r.get("me").is_none() && r.payments().unwrap().is_empty());
        assert!(r.sign_in("https://other.example.com", &user("alice@example.com"), "t").is_err());
        for name in ["alice@example.com", "bob@example.com"] {
            r.sign_in(server, &user(name), "t").unwrap();
            assert!(r.needs_review().unwrap());
            let p = r.payment("draft").unwrap().unwrap().0;
            assert_eq!(p.note, name);
            assert_eq!(p.products[0].title, "螺丝钉【包邮】");
            assert_eq!(r.pending().unwrap()[0].jpeg, name.as_bytes());
            r.allow_upload(&Review { account: name.into(), ..Default::default() }).unwrap();
            assert!(!r.needs_review().unwrap());
            r.wipe().unwrap();
        }
        assert_eq!(s.outstanding().unwrap().total(), 4);
    }
}
