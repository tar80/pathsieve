//! ファイルの列挙

use crate::rules::{Filters, Item, Rules};
use crate::text;
use std::collections::HashSet;
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;
const DIRECTORY: u32 = 0x10;

struct Context<'a> {
    hidden: bool,
    excluded: HashSet<&'a str>,
    roots: HashSet<String>,
    found: AtomicUsize,
}

pub enum Entry {
    /// フォルダは末尾に `\` が付く
    Path(String),
    Warning(String),
}

struct Child {
    name: String,
    dir: bool,
    descend: bool,
}

fn list(dir: &str, hidden: bool) -> std::io::Result<Vec<Child>> {
    let mut children = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        // Windows では列挙結果に属性が含まれるため、追加のアクセスは起きない
        let (Ok(meta), Ok(kind)) = (entry.metadata(), entry.file_type()) else { continue };
        let attr = meta.file_attributes();
        if !hidden && attr & (HIDDEN | SYSTEM) != 0 {
            continue;
        }
        let dir = attr & DIRECTORY != 0;
        children.push(Child {
            name: entry.file_name().to_string_lossy().into_owned(),
            dir,
            // ジャンクションとシンボリックリンクは辿らない
            descend: dir && !kind.is_symlink(),
        });
    }
    // 取り出し順(後ろから)が名前順になるように逆順にする
    children.sort_by_cached_key(|c| std::cmp::Reverse(c.name.to_lowercase()));
    Ok(children)
}

fn scan(ctx: &Context, root: &str, recursive: bool, filters: &Filters) -> (Vec<String>, Vec<String>) {
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    let mut stack: Vec<(String, Child)> = Vec::new();
    let mut open = |dir: &str, stack: &mut Vec<(String, Child)>| match list(dir, ctx.hidden) {
        Ok(children) => stack.extend(children.into_iter().map(|c| (dir.to_string(), c))),
        Err(e) => warnings.push(format!("読み取れません: {dir} ({e})")),
    };
    open(root, &mut stack);
    while let Some((parent, child)) = stack.pop() {
        let mut path = format!("{parent}{}", child.name);
        let key = path.to_lowercase();
        if ctx.excluded.contains(key.as_str()) {
            continue;
        }
        if child.dir {
            path.push('\\');
            // 別のルールの起点は、そのルールに任せる
            if ctx.roots.contains(&key) {
                continue;
            }
            if filters.folders {
                out.push(path.clone());
                ctx.found.fetch_add(1, Ordering::Relaxed);
            }
            if recursive && child.descend {
                open(&path, &mut stack);
            }
        } else {
            let name = text::lower_chars(&child.name);
            if filters.files.iter().any(|p| text::wildcard(p, &name)) {
                out.push(path);
                ctx.found.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    (out, warnings)
}

pub struct Progress<'a> {
    pub done: usize,
    pub total: usize,
    pub current: &'a str,
    pub found: usize,
}

/// ルール単位で並列に走査し、結果をルールの記述順で返す。
pub fn run(rules: &Rules, hidden: bool, interval: Duration, mut progress: impl FnMut(Progress)) -> Vec<Entry> {
    let ctx = Context {
        hidden,
        excluded: rules.excluded.iter().map(String::as_str).collect(),
        roots: rules
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Scan { root, .. } => Some(text::key(root)),
                Item::Add { .. } => None,
            })
            .collect(),
        found: AtomicUsize::new(0),
    };
    let jobs: Vec<(usize, &str, bool, &Filters)> = rules
        .items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| match item {
            Item::Scan { root, recursive, filters } => Some((i, root.as_str(), *recursive, filters)),
            Item::Add { .. } => None,
        })
        .collect();

    let mut results: Vec<(Vec<String>, Vec<String>)> = rules.items.iter().map(|_| Default::default()).collect();
    let next = AtomicUsize::new(0);
    let current = Mutex::new("");
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|s| {
        for _ in 0..jobs.len().min(8) {
            let tx = tx.clone();
            let (ctx, jobs, next, current) = (&ctx, &jobs, &next, &current);
            s.spawn(move || {
                while let Some(&(i, root, recursive, filters)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    *current.lock().unwrap() = root;
                    if tx.send((i, scan(ctx, root, recursive, filters))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut done = 0;
        let mut last = Instant::now();
        loop {
            match rx.recv_timeout(interval.saturating_sub(last.elapsed())) {
                Ok((i, result)) => {
                    results[i] = result;
                    done += 1;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if last.elapsed() >= interval {
                last = Instant::now();
                let current = *current.lock().unwrap();
                progress(Progress { done, total: jobs.len(), current, found: ctx.found.load(Ordering::Relaxed) });
            }
        }
    });

    let mut entries = Vec::new();
    for (item, (paths, warnings)) in rules.items.iter().zip(results) {
        if let Item::Add { path } = item {
            let real = text::expand_env(path);
            let mut path = path.clone();
            if !path.ends_with('\\') && std::path::Path::new(&real).is_dir() {
                path.push('\\');
            }
            entries.push(Entry::Path(path));
        }
        entries.extend(paths.into_iter().map(Entry::Path));
        entries.extend(warnings.into_iter().map(Entry::Warning));
    }
    entries
}
