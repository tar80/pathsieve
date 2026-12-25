//! コマンドラインと設定ファイル

use crate::text;
use std::path::{Path, PathBuf};

pub const HELP: &str = "pathsieve - ルールに従ってパスの一覧を作成します

使い方: pathsieve [オプション]

  -c, --config <ファイル>   設定ファイル
  -r, --rule <ファイル>     ルールファイル
  -o, --output <ファイル>   出力先
      --prepend <ファイル>  先頭に追加するファイル(複数指定可)
      --append <ファイル>   末尾に追加するファイル(複数指定可)
      --trailing          フォルダの末尾に区切りを付ける
      --no-trailing       フォルダの末尾に区切りを付けない
      --slash             区切りを / で出力する
      --backslash         区切りを \\ で出力する
      --newline <crlf|lf>   出力の改行コード
      --hidden            隠し、システム属性を含める
      --no-hidden         隠し、システム属性を含めない
      --progress          進捗とメッセージを表示する
      --quiet             何も表示しない
      --interval <ミリ秒>   進捗の更新間隔
  -h, --help              このヘルプ
  -V, --version           バージョン

終了コード: 0=成功, 1=引数・設定・ルールの誤り, 2=読み書きの失敗
";

#[derive(Debug, Default)]
pub struct Args {
    pub config: Option<PathBuf>,
    pub rule: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub prepend: Vec<PathBuf>,
    pub append: Vec<PathBuf>,
    pub hidden: Option<bool>,
    pub trailing: Option<bool>,
    pub slash: Option<bool>,
    pub show: Option<bool>,
    pub interval: Option<String>,
    pub newline: Option<String>,
    pub help: bool,
    pub version: bool,
}

pub fn parse_args(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = args;
    while let Some(arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let takes_value = matches!(
            name.as_str(),
            "-c" | "--config" | "-r" | "--rule" | "-o" | "--output" | "--prepend" | "--append" | "--interval" | "--newline"
        );
        let value = if takes_value {
            inline.or_else(|| it.next()).ok_or(format!("{name} に値がありません"))?
        } else if inline.is_some() {
            return Err(format!("{name} には値を指定できません"));
        } else {
            String::new()
        };
        let path = || PathBuf::from(text::expand_env(&value));
        match name.as_str() {
            "-c" | "--config" => a.config = Some(path()),
            "-r" | "--rule" => a.rule = Some(path()),
            "-o" | "--output" => a.output = Some(path()),
            "--prepend" => a.prepend.push(path()),
            "--append" => a.append.push(path()),
            "--interval" => a.interval = Some(value.clone()),
            "--trailing" => a.trailing = Some(true),
            "--no-trailing" => a.trailing = Some(false),
            "--slash" => a.slash = Some(true),
            "--backslash" => a.slash = Some(false),
            "--newline" => a.newline = Some(value.clone()),
            "--hidden" => a.hidden = Some(true),
            "--no-hidden" => a.hidden = Some(false),
            "--quiet" => a.show = Some(false),
            "--progress" => a.show = Some(true),
            "-h" | "--help" => a.help = true,
            "-V" | "--version" => a.version = true,
            _ => return Err(format!("不明なオプションです: {name}")),
        }
    }
    Ok(a)
}

#[derive(Debug)]
pub struct Config {
    pub rule: PathBuf,
    pub output: PathBuf,
    pub prepend: Vec<PathBuf>,
    pub append: Vec<PathBuf>,
    pub hidden: bool,
    pub trailing: bool,
    pub slash: bool,
    pub newline: &'static str,
    pub show: bool,
    pub interval_ms: u64,
    pub delimiter: String,
    pub warnings: Vec<String>,
}

const DEFAULT_INTERVAL: u64 = 100;

impl Config {
    fn defaults(exe_dir: &Path) -> Self {
        Config {
            rule: exe_dir.join("ScanRule.ini"),
            output: exe_dir.join("PPXUPATH.TXT"),
            prepend: Vec::new(),
            append: Vec::new(),
            hidden: false,
            trailing: false,
            slash: false,
            newline: "\r\n",
            show: true,
            interval_ms: DEFAULT_INTERVAL,
            delimiter: ",".to_string(),
            warnings: Vec::new(),
        }
    }

    fn set_interval(&mut self, value: &str) {
        match value.parse() {
            Ok(n) if n > 0 => self.interval_ms = n,
            _ => {
                self.interval_ms = DEFAULT_INTERVAL;
                self.warnings.push(format!("更新間隔が不正なため {DEFAULT_INTERVAL} を使います: {value}"));
            }
        }
    }

    fn set_newline(&mut self, value: &str) {
        self.newline = match value.to_ascii_lowercase().as_str() {
            "crlf" => "\r\n",
            "lf" => "\n",
            _ => {
                self.warnings.push(format!("改行コードは crlf か lf を指定してください。crlf を使います: {value}"));
                "\r\n"
            }
        };
    }

    fn flag(&mut self, key: &str, value: &str, current: bool) -> bool {
        match value {
            "0" => false,
            "1" => true,
            _ => {
                self.warnings.push(format!("{key} は 0 か 1 を指定してください: {value}"));
                current
            }
        }
    }

    fn apply_ini(&mut self, source: &str, base: &Path, fenrir: bool) {
        for line in source.lines() {
            let line = line.trim();
            if line.starts_with([';', '#', '[']) {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim().trim_matches('"');
            if value.is_empty() || (fenrir && !matches!(key.as_str(), "pathfilepath" | "delimiterstring")) {
                continue;
            }
            let path = || {
                let p = text::expand_env(value);
                let p = p.strip_prefix(".\\").unwrap_or(&p);
                base.join(p)
            };
            match key.as_str() {
                "rulefilepath" => self.rule = path(),
                "pathfilepath" => self.output = path(),
                "prependfile" => self.prepend.push(path()),
                "appendfile" => self.append.push(path()),
                "scanhidden" => self.hidden = self.flag("ScanHidden", value, self.hidden),
                "trailingseparator" => self.trailing = self.flag("TrailingSeparator", value, self.trailing),
                "useslash" => self.slash = self.flag("UseSlash", value, self.slash),
                "lineending" => self.set_newline(value),
                "progressshow" => self.show = self.flag("ProgressShow", value, self.show),
                "progressintervalms" => self.set_interval(value),
                "delimiterstring" => self.delimiter = value.to_string(),
                _ => {}
            }
        }
    }

    /// 優先順位: コマンドライン > 設定ファイル > 初期値
    pub fn load(args: &Args, exe_dir: &Path) -> Result<Config, (u8, String)> {
        let mut c = Config::defaults(exe_dir);
        let file = args.config.clone().or_else(|| {
            ["pathsieve.ini", "fenrirScan.ini"].iter().map(|n| exe_dir.join(n)).find(|p| p.is_file())
        });
        if let Some(file) = file {
            let source = text::read_text(&file)
                .map_err(|e| (2, format!("設定ファイルを読めません: {} ({e})", file.display())))?;
            let fenrir = file.file_name().is_some_and(|n| n.eq_ignore_ascii_case("fenrirScan.ini"));
            let base = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            c.apply_ini(&source, base, fenrir);
        }
        if let Some(v) = &args.rule {
            c.rule = v.clone();
        }
        if let Some(v) = &args.output {
            c.output = v.clone();
        }
        if !args.prepend.is_empty() {
            c.prepend = args.prepend.clone();
        }
        if !args.append.is_empty() {
            c.append = args.append.clone();
        }
        c.hidden = args.hidden.unwrap_or(c.hidden);
        c.show = args.show.unwrap_or(c.show);
        c.trailing = args.trailing.unwrap_or(c.trailing);
        c.slash = args.slash.unwrap_or(c.slash);
        if let Some(v) = &args.newline {
            c.set_newline(v);
        }
        if let Some(v) = &args.interval {
            c.set_interval(v);
        }
        Ok(c)
    }
}
