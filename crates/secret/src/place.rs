//! 本机资料放在哪里。桌面客户端与命令行工具共用，两边必须找到同一个文件夹。
//!
//! 用户没有选择之前不写任何文件。选了默认位置就只有这一个文件夹；选了别处时，
//! 默认位置只留一个 location.txt 指向它，否则下次启动找不回来。
use std::{fs, io, path::{Path, PathBuf}};

/// 资料一律放在自己的文件夹里，不散落在用户选的位置。
pub const NAME: &str = "EdUHK-Robotics-Finance";
pub const DB: &str = "cache.db";
const POINTER: &str = "location.txt";

#[derive(Debug, PartialEq)]
pub enum Place {
    Ready(PathBuf),
    /// 选过位置，但现在打不开（例如没接上移动硬盘）。不能悄悄新建一份，用户会以为草稿丢了。
    Missing(PathBuf),
    Unset,
}

/// FINANCE_DATA_DIR 便于同一台电脑上测试多个账号，优先于用户的选择。
pub fn forced() -> Option<PathBuf> { std::env::var_os("FINANCE_DATA_DIR").filter(|v| !v.is_empty()).map(Into::into) }
pub fn default_dir() -> Option<PathBuf> { dirs::data_local_dir().map(|d| d.join(NAME)) }

pub fn find() -> Place {
    if let Some(d) = forced() { return Place::Ready(d); }
    default_dir().map_or(Place::Unset, |h| find_in(&h))
}
fn find_in(home: &Path) -> Place {
    // 位置记录不可读时不能退回旧库，恢复到新位置后旧库可能仍在。
    let chosen = match fs::read_to_string(home.join(POINTER)) {
        Ok(s) if s == "-" => return Place::Unset,
        Ok(s) if Path::new(&s).is_absolute() => Some(PathBuf::from(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        _ => return Place::Missing(home.join(POINTER)),
    };
    match chosen {
        Some(p) if p.join(DB).is_file() => Place::Ready(p),
        Some(p) => Place::Missing(p),
        None if home.join(DB).is_file() => Place::Ready(home.into()),
        None if home.join(DB).try_exists().unwrap_or(true) => Place::Missing(home.to_owned()),
        None => Place::Unset,
    }
}

/// 用户选的是上一层文件夹；选中的就是资料文件夹时不再套一层。
pub fn inside(picked: &Path) -> PathBuf { if picked.ends_with(NAME) { picked.into() } else { picked.join(NAME) } }

/// 云盘会在程序写入时同步，可能损坏数据库，也会把凭证传出去。
pub fn looks_synced(p: &Path) -> bool {
    let s = p.to_string_lossy().to_lowercase();
    ["onedrive", "dropbox", "google drive", "googledrive", "icloud", "mobile documents", "cloudstorage", "nutstore", "坚果云"].iter().any(|x| s.contains(x))
}

/// 新建只有本人能进入的文件夹。
pub fn create(dir: &Path) -> io::Result<()> {
    if dir.is_dir() { return Ok(()); }
    if let Some(p) = dir.parent() { fs::create_dir_all(p)?; }
    let b = &mut fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(b, 0o700);
    b.create(dir)
}

/// 记住用户的选择。
pub fn save(dir: &Path) -> io::Result<()> {
    if forced().is_some() { return Ok(()); }
    save_in(&default_dir().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "找不到用户文件夹"))?, dir)
}
fn save_in(home: &Path, dir: &Path) -> io::Result<()> {
    let file = home.join(POINTER);
    if dir == home {
        return match fs::remove_file(file) { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e), _ => Ok(()) };
    }
    let text = dir.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "文件夹名称含有无法识别的字符"))?;
    write_pointer(home, &file, text)
}
fn write_pointer(home: &Path, file: &Path, text: &str) -> io::Result<()> {
    create(home)?;
    use std::io::Write;
    let mut tmp = tempfile::NamedTempFile::new_in(home)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(file).map_err(|e| e.error)?;
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(home) { let _ = dir.sync_all(); }
    Ok(())
}

/// 清除资料后，连同位置记录一起删掉。
pub fn forget() { if forced().is_none() { if let Some(h) = default_dir() { forget_in(&h); } } }
fn forget_in(home: &Path) {
    // 恢复后可能还保留着原来的默认库。不能因清除新库就自动登录旧库。
    if home.join(DB).try_exists().unwrap_or(true) {
        let _ = write_pointer(home, &home.join(POINTER), "-");
        return;
    }
    let _ = fs::remove_file(home.join(POINTER));
    // 只删空文件夹，里面有别的东西就保留。
    let _ = fs::remove_dir(home);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_the_choice_and_leaves_nothing_behind() {
        let root = std::env::temp_dir().join(format!("fin-place-{}", std::process::id()));
        let (home, other) = (root.join("home").join(NAME), inside(&root.join("disk")));
        assert_eq!((find_in(&home), root.exists()), (Place::Unset, false), "只是查看，不能建立任何文件");

        create(&other).unwrap();
        fs::write(other.join(DB), "x").unwrap();
        save_in(&home, &other).unwrap();
        assert_eq!(find_in(&home), Place::Ready(other.clone()));
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1, "默认位置只留位置记录");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&other).unwrap().permissions()) & 0o777, 0o700);

        fs::rename(&other, root.join("拔掉")).unwrap();
        assert_eq!(find_in(&home), Place::Missing(other), "不能当成全新安装");

        fs::write(home.join(DB), "x").unwrap();
        save_in(&home, &home).unwrap();
        assert_eq!(find_in(&home), Place::Ready(home.clone()));
        fs::remove_file(home.join(DB)).unwrap();
        forget_in(&home);
        assert!(!home.exists());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn clearing_restored_copy_does_not_reactivate_old_login() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let other = root.path().join("restored");
        save_in(&home, &other).unwrap();
        fs::write(home.join(DB), "old").unwrap();
        forget_in(&home);
        assert_eq!(find_in(&home), Place::Unset);
        assert_eq!(fs::read(home.join(DB)).unwrap(), b"old");
    }

    #[test]
    fn picks_our_own_folder() {
        assert_eq!(inside(Path::new("/d")), Path::new("/d").join(NAME));
        assert_eq!(inside(&Path::new("/d").join(NAME)), Path::new("/d").join(NAME));
        assert!(looks_synced(Path::new("/Users/a/Library/CloudStorage/x")) && !looks_synced(Path::new("/Users/a/Documents")));
    }
}
