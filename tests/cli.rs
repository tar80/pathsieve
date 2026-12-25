use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pathsieve-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("root")).unwrap();
        fs::copy(env!("CARGO_BIN_EXE_pathsieve"), dir.join("pathsieve.exe")).unwrap();
        Sandbox(dir)
    }
    fn root(&self) -> String {
        format!("{}\\root", self.0.display())
    }
    fn file(&self, path: &str, body: &[u8]) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    fn rules(&self, body: &str) {
        self.file("ScanRule.ini", body.replace("{R}", &self.root()).as_bytes());
    }
    fn run(&self, args: &[&str]) -> (i32, String) {
        let out = Command::new(self.0.join("pathsieve.exe")).args(args).current_dir(&self.0).output().unwrap();
        (out.status.code().unwrap(), String::from_utf8_lossy(&out.stderr).into_owned())
    }
    /// 出力を、root を {R} に置き換えた行の一覧にする
    fn list(&self) -> Vec<String> {
        let body = fs::read(self.0.join("PPXUPATH.TXT")).unwrap();
        assert!(body.starts_with(b"\xef\xbb\xbf"));
        let text = String::from_utf8(body[3..].to_vec()).unwrap();
        text.lines().map(|l| l.replace(&self.root(), "{R}")).collect()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn tree(s: &Sandbox) {
    for f in ["a.exe", "b.txt", "Apps/x/x.exe", "Apps/y/y.exe", "skip/s.exe", "日本語/表.exe"] {
        s.file(&format!("root/{f}"), b"");
    }
}

#[test]
fn recursive_exclude_and_shallow() {
    let s = Sandbox::new("basic");
    tree(&s);
    s.rules("{R},*.exe,\\\n-{R}\\skip\n*{R}\\Apps,\\\n+{R}\\Apps\n");
    assert_eq!(s.run(&["--trailing"]).0, 0);
    // Apps は別ルールの起点なので親からは出ず、+ で出る
    assert_eq!(
        s.list(),
        ["{R}\\a.exe", "{R}\\日本語\\", "{R}\\日本語\\表.exe", "{R}\\Apps\\x\\", "{R}\\Apps\\y\\", "{R}\\Apps\\"]
    );
}

#[test]
fn remove_beats_add() {
    let s = Sandbox::new("remove");
    tree(&s);
    s.rules("{R},*.*\n+{R}\\skip\n!*.txt\n!{R}\\skip\n!*\\Apps\\*\n!*\\日本語\\*\n!*\\skip\\*\n");
    assert_eq!(s.run(&[]).0, 0);
    assert_eq!(s.list(), ["{R}\\a.exe"]);
}

#[test]
fn prepend_append_and_shift_jis() {
    let s = Sandbox::new("extra");
    tree(&s);
    let rule = format!("*{},*.exe,*.txt\n+{}\\日本語\n", s.root(), s.root());
    s.file("ScanRule.ini", &encoding_rs::SHIFT_JIS.encode(&rule).0);
    let head = format!(";head\n{}\\A.EXE ;memo\n", s.root());
    s.file("head.txt", &encoding_rs::SHIFT_JIS.encode(&head).0);
    s.file("tail.txt", b"#10:\\ ;trash\n");
    assert_eq!(s.run(&["--prepend", "head.txt", "--append=tail.txt", "--trailing"]).0, 0);
    assert_eq!(s.list(), [";head", "{R}\\A.EXE ;memo", "{R}\\b.txt", "{R}\\日本語\\", "#10:\\ ;trash"]);
}

#[test]
fn config_files() {
    let s = Sandbox::new("config");
    tree(&s);
    s.rules("*{R},*.txt\n");
    // fenrirScan.ini は PathFilePath と DelimiterString だけを読む
    s.file("fenrirScan.ini", b"[GENERAL]\nPathFilePath=.\\old.txt\nProgressShow=0\n");
    let (code, err) = s.run(&[]);
    assert_eq!(code, 0);
    assert!(err.contains("1件"), "{err}");
    assert!(s.0.join("old.txt").is_file());
    // pathsieve.ini があれば、そちらだけを読む
    s.file("pathsieve.ini", b"ProgressShow=0\nProgressIntervalMs=x\nHashSize=1\n");
    assert_eq!(s.run(&[]), (0, String::new()));
    assert_eq!(s.list(), ["{R}\\b.txt"]);
}

#[test]
fn hidden_and_junction() {
    let s = Sandbox::new("hidden");
    tree(&s);
    s.rules("{R},*.exe,\\\n-{R}\\Apps\n-{R}\\日本語\n");
    let skip = format!("{}\\skip", s.root());
    let status = Command::new("cmd").args(["/C", "attrib", "+h", &skip]).status().unwrap();
    assert!(status.success());
    assert_eq!(s.run(&[]).0, 0);
    assert_eq!(s.list(), ["{R}\\a.exe"]);
    assert_eq!(s.run(&["--hidden", "--trailing"]).0, 0);
    assert_eq!(s.list(), ["{R}\\a.exe", "{R}\\skip\\", "{R}\\skip\\s.exe"]);
}

#[test]
fn failures_keep_old_list() {
    let s = Sandbox::new("fail");
    s.file("PPXUPATH.TXT", b"\xef\xbb\xbfold\r\n");
    assert_eq!(s.run(&[]).0, 2);
    s.rules("relative,*\n");
    assert_eq!(s.run(&[]).0, 1);
    assert_eq!(s.run(&["--quiet"]), (1, String::new()));
    assert_eq!(s.run(&["--nope"]).0, 1);
    s.rules("{R},*\n");
    assert_eq!(s.run(&["--prepend", "none.txt"]).0, 2);
    assert_eq!(s.run(&["--prepend", "PPXUPATH.TXT"]).0, 1);
    assert_eq!(s.list(), ["old"]);
    s.rules("{R}\\none,*\n");
    let (code, err) = s.run(&[]);
    assert_eq!(code, 0);
    assert!(err.contains("警告"), "{err}");
}

#[test]
fn junction_is_listed_but_not_followed() {
    let s = Sandbox::new("junction");
    s.file("target/in.exe", b"");
    let link = format!("{}\\link", s.root());
    let target = format!("{}\\target", s.0.display());
    let made = Command::new("cmd").args(["/C", "mklink", "/J", &link, &target]).output().unwrap();
    if !made.status.success() || !std::path::Path::new(&link).join("in.exe").is_file() {
        return; // ジャンクションを作れない環境では確認しない
    }
    s.rules("{R},*.exe,\\\n");
    assert_eq!(s.run(&[]).0, 0);
    assert_eq!(s.list(), ["{R}\\link"]);
}

#[test]
fn output_options_and_drive_only() {
    let s = Sandbox::new("format");
    tree(&s);
    s.file("head.txt", b"C:\\keep\\\n");
    s.rules("*{R}\\Apps,\\\n+{R}\\skip\n+{R}\\none\\\n+C:\\\n+D:\n");
    let (code, err) = s.run(&["--prepend", "head.txt"]);
    assert_eq!(code, 0);
    assert_eq!(err.matches("ドライブだけ").count(), 2, "{err}");
    assert_eq!(s.list(), ["C:\\keep\\", "{R}\\Apps\\x", "{R}\\Apps\\y", "{R}\\skip", "{R}\\none"]);
    // 設定ファイル。追加ファイルの中身は変換しない
    s.file("pathsieve.ini", b"UseSlash=1\nTrailingSeparator=1\nPrependFile=head.txt\n");
    assert_eq!(s.run(&[]).0, 0);
    let r = s.root().replace('\\', "/");
    assert_eq!(
        s.list(),
        ["C:\\keep\\".to_string(), format!("{r}/Apps/x/"), format!("{r}/Apps/y/"), format!("{r}/skip/"), format!("{r}/none/")]
    );
    // コマンドラインが設定ファイルより優先
    assert_eq!(s.run(&["--backslash", "--no-trailing"]).0, 0);
    assert_eq!(s.list()[1], "{R}\\Apps\\x");
}

#[test]
fn line_ending() {
    let s = Sandbox::new("newline");
    tree(&s);
    s.rules("*{R},*.txt\n");
    s.file("head.txt", b"a\r\nb\n");
    let body = || String::from_utf8(fs::read(s.0.join("PPXUPATH.TXT")).unwrap()).unwrap();
    let file = format!("{}\\b.txt", s.root());
    assert_eq!(s.run(&["--prepend", "head.txt"]).0, 0);
    assert_eq!(body(), format!("\u{feff}a\r\nb\r\n{file}\r\n"));
    s.file("pathsieve.ini", b"LineEnding=LF\nPrependFile=head.txt\n");
    assert_eq!(s.run(&[]).0, 0);
    assert_eq!(body(), format!("\u{feff}a\nb\n{file}\n"));
    let (code, err) = s.run(&["--newline", "cr"]);
    assert_eq!(code, 0);
    assert!(err.contains("改行コード"), "{err}");
    assert!(body().ends_with("\r\n"));
}
