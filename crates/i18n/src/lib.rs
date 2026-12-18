//! 界面文字简体转繁体（香港用字）。只用于本项目自己写的文字，绝不用于用户填写的内容。
//!
//! 对照表 `s2hk.txt` 由 `tools/update-s2hk.py` 生成：先列词语，后列单字，一行一组。
use std::{collections::HashMap, sync::OnceLock};

struct Table { map: HashMap<&'static str, &'static str>, longest: usize }

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let map: HashMap<_, _> = include_str!("s2hk.txt").lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once(' ')).collect();
        let longest = map.keys().map(|k| k.chars().count()).max().unwrap_or(1);
        Table { map, longest }
    })
}

/// 最长匹配转换；表中没有的字原样保留。
pub fn to_hk(s: &str) -> String {
    let t = table();
    let at: Vec<usize> = s.char_indices().map(|x| x.0).chain([s.len()]).collect();
    let (mut out, mut i) = (String::with_capacity(s.len()), 0);
    while i + 1 < at.len() {
        let hit = (1..=t.longest.min(at.len() - 1 - i)).rev().find_map(|n| t.map.get(&s[at[i]..at[i + n]]).map(|v| (n, *v)));
        let (n, v) = hit.unwrap_or((1, &s[at[i]..at[i + 1]]));
        out.push_str(v);
        i += n;
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn phrases_win_over_single_characters() {
        assert_eq!(super::to_hk("服务器：汇丰汇率 1.13，只有 3 笔"), "伺服器：滙豐匯率 1.13，只有 3 筆");
    }

    /// 新增文字后忘了更新对照表时，在这里提醒，而不是在界面上漏出简体字。
    #[test]
    fn every_character_in_the_source_is_listed() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut missing = std::collections::BTreeSet::new();
        let mut dirs = ["core", "server", "client"].map(|d| crates.join(d).join("src")).to_vec();
        while let Some(dir) = dirs.pop() {
            for f in std::fs::read_dir(dir).unwrap() {
                let path = f.unwrap().path();
                if path.is_dir() { dirs.push(path); continue; }
                if !path.extension().is_some_and(|ext| ext == "rs") { continue; }
                let text = std::fs::read_to_string(path).unwrap();
                missing.extend(text.chars().filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c) && !super::table().map.contains_key(c.to_string().as_str())));
            }
        }
        assert!(missing.is_empty(), "请运行 tools/update-s2hk.py，对照表缺少：{missing:?}");
    }
}
