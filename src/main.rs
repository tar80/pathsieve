mod config;
mod rules;
mod scan;
mod text;

use config::Config;
use std::collections::HashSet;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const MAX_WARNINGS: usize = 20;

/// 失敗。(終了コード, メッセージ)
type Failure = (u8, String);

/// 出力先が閉じられていても異常終了しないように書き込む
fn say(message: &str) {
    let _ = writeln!(std::io::stderr(), "{message}");
}

/// 進捗の 1 行を書き換える。折り返さないように幅を制限する。
fn status(message: &str) {
    let mut width = 0;
    let line: String = message
        .chars()
        .take_while(|c| {
            width += if c.is_ascii() { 1 } else { 2 };
            width <= 78
        })
        .collect();
    let used: usize = line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
    let _ = write!(std::io::stderr(), "\r{line}{}\r", " ".repeat(78usize.saturating_sub(used)));
}

/// 追加ファイルの行を返す。パスのキーは seen に入れる。
fn read_extra(files: &[PathBuf], seen: &mut HashSet<String>) -> Result<Vec<String>, Failure> {
    let mut lines = Vec::new();
    for file in files {
        let source = text::read_text(file)
            .map_err(|e| (2, format!("追加ファイルを読めません: {} ({e})", file.display())))?;
        for line in source.lines() {
            let t = line.trim();
            if !t.is_empty() && !t.starts_with(';') {
                let path = t.split(" ;").next().unwrap_or(t).split("\t;").next().unwrap_or(t);
                seen.insert(text::key(path.trim()));
            }
            lines.push(line.to_string());
        }
    }
    Ok(lines)
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// 一時ファイルに書いてから置き換える。失敗しても前の一覧は残る。
fn write_list(output: &Path, lines: &[String], newline: &str) -> std::io::Result<()> {
    let mut body = String::from("\u{feff}");
    for line in lines {
        body.push_str(line);
        body.push_str(newline);
    }
    let mut temp = output.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", std::process::id()));
    let temp = PathBuf::from(temp);
    let result = std::fs::write(&temp, body).and_then(|()| std::fs::rename(&temp, output));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

fn run(config: &Config) -> Result<(), Failure> {
    let warn = |message: &str| {
        if config.show {
            say(&format!("警告: {message}"));
        }
    };
    config.warnings.iter().for_each(|w| warn(w));

    for extra in config.prepend.iter().chain(&config.append) {
        if same_file(extra, &config.output) {
            return Err((1, format!("出力先と追加ファイルが同じです: {}", extra.display())));
        }
    }
    let source = text::read_text(&config.rule)
        .map_err(|e| (2, format!("ルールファイルを読めません: {} ({e})", config.rule.display())))?;
    let rules = rules::parse(&source, &config.delimiter).map_err(|e| (1, e.join("\n")))?;
    rules.warnings.iter().for_each(|w| warn(w));

    let mut seen = HashSet::new();
    let mut lines = read_extra(&config.prepend, &mut seen)?;
    let appended = read_extra(&config.append, &mut seen)?;

    let live = config.show && std::io::stderr().is_terminal();
    let interval = Duration::from_millis(config.interval_ms);
    let entries = scan::run(&rules, config.hidden, interval, |p| {
        if live {
            status(&format!("[{}/{}] {}件 {}", p.done, p.total, p.found, p.current));
        }
    });
    if live {
        status("");
    }

    let mut warnings = 0;
    let mut count = 0;
    for entry in entries {
        let path = match entry {
            scan::Entry::Path(path) => path,
            scan::Entry::Warning(message) => {
                warnings += 1;
                if warnings <= MAX_WARNINGS {
                    warn(&message);
                }
                continue;
            }
        };
        let full = text::lower_chars(&text::expand_env(&path));
        let trimmed = full.strip_suffix(&['\\']).unwrap_or(&full);
        if rules.removes.iter().any(|p| text::wildcard(p, &full) || text::wildcard(p, trimmed)) {
            continue;
        }
        if text::is_drive_only(&path) {
            warn(&format!("ドライブだけのパスは出力しません: {path}"));
            continue;
        }
        if seen.insert(text::key(&path)) {
            lines.push(text::format_output(&path, config.trailing, config.slash));
            count += 1;
        }
    }
    if warnings > MAX_WARNINGS {
        warn(&format!("ほか {} 件の読み取りエラーがあります", warnings - MAX_WARNINGS));
    }
    lines.extend(appended);

    write_list(&config.output, &lines, config.newline)
        .map_err(|e| (2, format!("書き込めません: {} ({e})", config.output.display())))?;
    if config.show {
        say(&format!("完了: {count}件を出力しました: {}", config.output.display()));
    }
    Ok(())
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let quiet = raw.iter().any(|a| a == "--quiet");
    let fail = |(code, message): Failure, show: bool| {
        if show {
            say(&format!("エラー: {message}"));
        }
        ExitCode::from(code)
    };

    let args = match config::parse_args(raw.into_iter()) {
        Ok(a) => a,
        Err(e) => return fail((1, e), !quiet),
    };
    if args.help {
        let _ = write!(std::io::stdout(), "{}", config::HELP);
        return ExitCode::SUCCESS;
    }
    if args.version {
        let _ = writeln!(std::io::stdout(), "pathsieve {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let config = match Config::load(&args, &exe_dir) {
        Ok(c) => c,
        Err(f) => return fail(f, !quiet),
    };
    match run(&config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => fail(f, config.show),
    }
}
