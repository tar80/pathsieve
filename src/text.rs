//! 文字コード、パスの正規化、ワイルドカード

use encoding_rs::{Encoding, SHIFT_JIS};
use std::path::Path;

/// BOM があればそれに従う。なければ UTF-8、読めなければ Shift_JIS。
pub fn decode(bytes: &[u8]) -> String {
    if let Some((enc, len)) = Encoding::for_bom(bytes) {
        return enc.decode_without_bom_handling(&bytes[len..]).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => SHIFT_JIS.decode_without_bom_handling(bytes).0.into_owned(),
    }
}

pub fn read_text(path: &Path) -> std::io::Result<String> {
    std::fs::read(path).map(|b| decode(&b))
}

/// `%NAME%` を展開する。未定義のものはそのまま残す。
pub fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        match std::env::var(&after[..end]) {
            Ok(v) if end > 0 => {
                out.push_str(&v);
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// `/` を `\` に統一し、重複した `\` をまとめる(UNC の先頭は残す)。
pub fn unify_separators(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let c = if c == '/' { '\\' } else { c };
        if c == '\\' && out.len() > 1 && out.ends_with('\\') {
            continue;
        }
        out.push(c);
    }
    out
}

/// 同じパスかどうかを比べるためのキー
pub fn key(path: &str) -> String {
    unify_separators(&expand_env(path))
        .trim_end_matches('\\')
        .to_lowercase()
}

pub fn is_absolute(path: &str) -> bool {
    let b = path.as_bytes();
    path.starts_with(r"\\")
        || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\'))
}

/// `C:` や `C:\` のような、ドライブだけのパスか
pub fn is_drive_only(path: &str) -> bool {
    let b = expand_env(path);
    let b = b.trim_end_matches(['\\', '/']).as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// 出力用の形にする。フォルダは末尾が `\` の状態で渡すこと。
pub fn format_output(path: &str, trailing: bool, slash: bool) -> String {
    let path = if trailing { path } else { path.trim_end_matches('\\') };
    if slash {
        path.replace('\\', "/")
    } else {
        path.to_string()
    }
}

/// `*` と `?` のワイルドカード一致。両辺は小文字化して渡すこと。
pub fn wildcard(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

pub fn lower_chars(s: &str) -> Vec<char> {
    s.to_lowercase().chars().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(p: &str, t: &str) -> bool {
        wildcard(&lower_chars(p), &lower_chars(t))
    }

    #[test]
    fn wildcard_match() {
        assert!(m("*.EXE", "a.exe"));
        assert!(!m("*.exe", "a.exe.bak"));
        assert!(m("c:\\a\\*", "C:\\a\\b\\c"));
        assert!(m("a?c", "abc"));
        assert!(m("*", ""));
    }

    #[test]
    fn decode_encodings() {
        assert_eq!(decode(b"\xef\xbb\xbfabc"), "abc");
        assert_eq!(decode("表ソ".as_bytes()), "表ソ");
        assert_eq!(decode(&SHIFT_JIS.encode("表ソ\\予定").0), "表ソ\\予定");
    }

    #[test]
    fn output_format() {
        assert_eq!(format_output("C:\\a\\", false, false), "C:\\a");
        assert_eq!(format_output("C:\\a\\", true, true), "C:/a/");
        assert_eq!(format_output(r"\\sv\share\", false, true), "//sv/share");
        assert!(is_drive_only("d:") && is_drive_only("D:\\"));
        assert!(!is_drive_only("D:\\a") && !is_drive_only(r"\\sv\share"));
    }

    #[test]
    fn path_key() {
        assert_eq!(key(r"D:/Apps\\"), key(r"d:\apps"));
        assert_eq!(unify_separators(r"\\server\\share"), r"\\server\share");
    }
}
