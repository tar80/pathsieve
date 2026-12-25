//! ScanRule.ini の解析

use crate::text;
use std::collections::HashMap;

#[derive(Debug, Default, Clone)]
pub struct Filters {
    pub folders: bool,
    pub files: Vec<Vec<char>>,
}

#[derive(Debug, Clone)]
pub enum Item {
    /// root は末尾に `\` が付く
    Scan { root: String, recursive: bool, filters: Filters },
    Add { path: String },
}

#[derive(Debug, Default)]
pub struct Rules {
    /// ルールの記述順
    pub items: Vec<Item>,
    /// `-` で除外するパスのキー
    pub excluded: Vec<String>,
    /// `!` のパターン
    pub removes: Vec<Vec<char>>,
    pub warnings: Vec<String>,
}

/// 区切り文字で分割する。`"..."` 内は分割せず、空白 + `;` 以降はコメント。
fn split_fields(line: &str, delimiter: &str) -> Result<Vec<String>, &'static str> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut prev_space = false;
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        if !quoted && prev_space && c == ';' {
            break;
        }
        if !quoted && rest.starts_with(delimiter) {
            fields.push(String::new());
            rest = &rest[delimiter.len()..];
            prev_space = false;
            continue;
        }
        if c == '"' {
            quoted = !quoted;
        } else {
            fields.last_mut().unwrap().push(c);
        }
        prev_space = c.is_whitespace();
        rest = &rest[c.len_utf8()..];
    }
    if quoted {
        return Err("\" が閉じていません");
    }
    Ok(fields.into_iter().map(|f| f.trim().to_string()).collect())
}

fn check_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() {
        Err("パスがありません")
    } else if path.contains(['*', '?']) {
        Err("パスにワイルドカードは使えません")
    } else if !text::is_absolute(path) {
        Err("絶対パスで指定してください(未定義の環境変数がないかも確認してください)")
    } else if path.split('\\').any(|c| c == "." || c == "..") {
        Err("パスに . や .. は使えません")
    } else {
        Ok(())
    }
}

#[derive(Default)]
struct Folder {
    normal: Option<(usize, String, Filters)>,
    shallow: Option<(usize, String, Filters)>,
    excluded: bool,
}

fn merge(slot: &mut Option<(usize, String, Filters)>, line: usize, root: String, f: Filters) {
    match slot {
        Some((_, _, cur)) => {
            cur.folders |= f.folders;
            cur.files.extend(f.files);
        }
        None => *slot = Some((line, root, f)),
    }
}

pub fn parse(source: &str, delimiter: &str) -> Result<Rules, Vec<String>> {
    let mut rules = Rules::default();
    let mut errors = Vec::new();
    let mut folders: HashMap<String, Folder> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut adds: Vec<(usize, String)> = Vec::new();

    for (index, raw) in source.lines().enumerate() {
        let number = index + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        let mut fail = |msg: &str| errors.push(format!("ルール {number} 行目: {msg}: {line}"));
        let (prefix, body) = match line.chars().next() {
            Some(c @ ('*' | '-' | '+' | '!')) => (Some(c), &line[1..]),
            _ => (None, line),
        };
        let fields = match split_fields(body, delimiter) {
            Ok(f) => f,
            Err(e) => {
                fail(e);
                continue;
            }
        };

        if prefix == Some('!') {
            if fields.len() != 1 || fields[0].is_empty() {
                fail("! には 1 つのパターンを指定してください");
            } else {
                let p = text::unify_separators(&text::expand_env(&fields[0]));
                rules.removes.push(text::lower_chars(&p));
            }
            continue;
        }

        let written = text::unify_separators(&fields[0]);
        let path = text::unify_separators(&text::expand_env(&fields[0]));
        if let Err(e) = check_path(&path) {
            fail(e);
            continue;
        }
        let key = text::key(&path);

        match prefix {
            Some('+') | Some('-') if fields.len() != 1 => fail("+ と - にはパスだけを指定してください"),
            Some('+') => adds.push((number, written)),
            Some('-') => folders.entry(key).or_default().excluded = true,
            _ => {
                let mut filters = Filters::default();
                for f in fields.iter().skip(1).filter(|f| !f.is_empty()) {
                    if f == "\\" {
                        filters.folders = true;
                    } else if f == "*.*" {
                        filters.files.push(vec!['*']);
                    } else {
                        filters.files.push(text::lower_chars(f));
                    }
                }
                if !filters.folders && filters.files.is_empty() {
                    fail("登録する種類(\\ や *.exe など)がありません");
                    continue;
                }
                if !order.contains(&key) {
                    order.push(key.clone());
                }
                let folder = folders.entry(key).or_default();
                let root = format!("{}\\", path.trim_end_matches('\\'));
                let slot = if prefix.is_some() { &mut folder.shallow } else { &mut folder.normal };
                merge(slot, number, root, filters);
            }
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }

    // 同じフォルダへの指定は * > - > 通常 の順で 1 つにする
    let mut items: Vec<(usize, Item)> = Vec::new();
    for key in &order {
        let f = &folders[key];
        let (chosen, recursive) = match (&f.shallow, f.excluded, &f.normal) {
            (Some(s), excluded, normal) => {
                if excluded || normal.is_some() {
                    rules.warnings.push(format!("{} 行目: 指定が競合しています。* を優先します: {}", s.0, s.1));
                }
                (s, false)
            }
            (None, true, Some(n)) => {
                rules.warnings.push(format!("{} 行目: 指定が競合しています。- を優先します: {}", n.0, n.1));
                continue;
            }
            (None, false, Some(n)) => (n, true),
            _ => continue,
        };
        let (line, root, filters) = chosen.clone();
        items.push((line, Item::Scan { root, recursive, filters }));
    }
    items.extend(adds.into_iter().map(|(n, path)| (n, Item::Add { path })));
    items.sort_by_key(|(n, _)| *n);
    rules.items = items.into_iter().map(|(_, i)| i).collect();
    rules.excluded = folders
        .into_iter()
        .filter(|(_, f)| f.excluded && f.shallow.is_none())
        .map(|(k, _)| k)
        .collect();
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_rule_shape() {
        let r = parse("*D:\\Apps,\\\n-D:\\Apps\\\n+D:\\Scoop\n", ",").unwrap();
        assert_eq!(r.items.len(), 2);
        assert_eq!(r.warnings.len(), 1);
        assert!(r.excluded.is_empty());
    }

    #[test]
    fn exclude_beats_normal() {
        let r = parse("C:\\a,\\\n-c:\\A\\", ",").unwrap();
        assert!(r.items.is_empty());
        assert_eq!(r.excluded, vec!["c:\\a"]);
    }

    #[test]
    fn comments_and_quotes() {
        let r = parse("; c\n\"C:\\a,b\",*.txt   ; comment", ",").unwrap();
        match &r.items[0] {
            Item::Scan { root, filters, .. } => {
                assert_eq!(root, "C:\\a,b\\");
                assert_eq!(filters.files.len(), 1);
            }
            _ => panic!(),
        }
    }

    #[test]
    fn errors() {
        for bad in ["a\\b,*", "C:\\a", "C:\\*,\\", "-C:\\a,\\", "\"C:\\a,\\", "!"] {
            assert!(parse(bad, ",").is_err(), "{bad}");
        }
    }
}
