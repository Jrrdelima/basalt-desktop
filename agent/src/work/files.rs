//! The files of a project by name, for `@` in the message box: every file `.gitignore` lets through, found by a part
//! of its path. The list of the last project asked for is kept, so a key press searches memory and not the disk.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ignore::{WalkBuilder, WalkState};

/// More files than this are not kept: the rest is found by typing its path.
const FILES_MAX: usize = 300_000;
/// A list older than this is read again while it still answers.
const FRESH: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Kept {
    root: PathBuf,
    files: Arc<Vec<Box<str>>>,
    read: Option<Instant>,
    reading: bool,
}

/// The files of the project searched last.
#[derive(Default)]
pub struct Index {
    kept: Arc<Mutex<Kept>>,
    /// Held while a project is read for the first time: the next key press waits for that list.
    first: Mutex<()>,
}

impl Index {
    /// The files of `root` that match `query` best, at most `limit`. The first question about a project reads its
    /// folders; later ones answer from the list and have it read again behind them when it is old. Blocks.
    pub fn find(&self, root: &Path, query: &str, limit: usize) -> Vec<String> {
        let files = self.known(root).unwrap_or_else(|| {
            let _one = self.first.lock().unwrap();
            self.known(root).unwrap_or_else(|| {
                let files = Arc::new(walk(root));
                *self.kept.lock().unwrap() =
                    Kept { root: root.to_path_buf(), files: files.clone(), read: Some(Instant::now()), reading: false };
                files
            })
        });
        best(&files, query, limit)
    }

    fn known(&self, root: &Path) -> Option<Arc<Vec<Box<str>>>> {
        let mut kept = self.kept.lock().unwrap();
        let read = kept.read.filter(|_| kept.root == root)?;
        if read.elapsed() > FRESH && !std::mem::replace(&mut kept.reading, true) {
            let (kept, root) = (self.kept.clone(), root.to_path_buf());
            std::thread::spawn(move || {
                let files = walk(&root);
                let mut kept = kept.lock().unwrap();
                // another project may have been asked for meanwhile
                if kept.root == root {
                    *kept = Kept { root, files: Arc::new(files), read: Some(Instant::now()), reading: false };
                }
            });
        }
        Some(kept.files.clone())
    }
}

/// Every file under `root`, relative and with forward slashes, that is neither ignored by git nor in a folder the
/// Files panel skips. Links are not followed.
fn walk(root: &Path) -> Vec<Box<str>> {
    let found = Mutex::new(Vec::new());
    WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|e| {
            let dir = e.file_type().is_some_and(|t| t.is_dir());
            e.depth() == 0 || !(dir && super::fs::SKIP.contains(&&*e.file_name().to_string_lossy()))
        })
        .build_parallel()
        .run(|| {
            // each thread gathers its own and hands them over at the end
            let mut own = Gathered { files: Vec::new(), to: &found };
            Box::new(move |e| {
                let Ok(e) = e else { return WalkState::Continue };
                if e.file_type().is_some_and(|t| t.is_file()) {
                    if let Ok(rel) = e.path().strip_prefix(root) {
                        let rel = rel.to_string_lossy();
                        own.files.push(if cfg!(windows) { rel.replace('\\', "/").into() } else { rel.into() });
                    }
                }
                if own.files.len() >= FILES_MAX {
                    return WalkState::Quit;
                }
                WalkState::Continue
            })
        });
    let mut files = found.into_inner().unwrap();
    files.sort_unstable();
    files.truncate(FILES_MAX);
    files
}

struct Gathered<'a> {
    files: Vec<Box<str>>,
    to: &'a Mutex<Vec<Box<str>>>,
}
impl Drop for Gathered<'_> {
    fn drop(&mut self) {
        self.to.lock().unwrap().append(&mut self.files);
    }
}

/// How well `path` answers `query` (both in lower case), the best first: its name, the start of its name, a part of
/// its name, a part of its path, then the letters in order in the name or in the path.
fn rank(path: &str, query: &str) -> Option<u8> {
    let name = &path[path.rfind('/').map_or(0, |i| i + 1)..];
    let stem = name.split_once('.').map_or(name, |(s, _)| s);
    let in_order = |text: &str| {
        let mut left = text.chars();
        query.chars().all(|q| left.any(|c| c == q))
    };
    Some(if name == query || stem == query {
        0
    } else if name.starts_with(query) {
        1
    } else if name.contains(query) {
        2
    } else if path.contains(query) {
        3
    } else if in_order(name) {
        4
    } else if in_order(path) {
        5
    } else {
        return None;
    })
}

/// The `limit` best matches; between equals the one nearer to the top, then the shorter. No query lists the files
/// nearest to the top.
fn best(files: &[Box<str>], query: &str, limit: usize) -> Vec<String> {
    let query = query.replace('\\', "/").to_lowercase();
    let mut lower = String::new();
    let mut hits: Vec<(u8, usize, usize, &str)> = files
        .iter()
        .filter_map(|path| {
            lower.clear();
            if path.is_ascii() {
                lower.push_str(path);
                lower.make_ascii_lowercase();
            } else {
                lower.extend(path.chars().flat_map(char::to_lowercase));
            }
            let rank = rank(&lower, &query)?;
            Some((rank, path.matches('/').count(), path.len(), &**path))
        })
        .collect();
    if hits.len() > limit {
        hits.select_nth_unstable(limit);
        hits.truncate(limit);
    }
    hits.sort_unstable();
    hits.into_iter().map(|(.., path)| path.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for f in files {
            let path = dir.path().join(f);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        dir
    }

    #[test]
    fn a_name_comes_before_a_folder_and_the_letters_in_order_come_last() {
        let files: Vec<Box<str>> = [
            "docs/chat/index.md",
            "src/chat.rs",
            "src/ui/chat_view.rs",
            "src/old_chat.rs",
            "src/cache/hat.rs",
            "chat",
            "README.md",
        ]
        .map(Into::into)
        .into();
        assert_eq!(
            best(&files, "chat", 9),
            ["chat", "src/chat.rs", "src/ui/chat_view.rs", "src/old_chat.rs", "docs/chat/index.md", "src/cache/hat.rs"]
        );
        assert_eq!(best(&files, "UI\\Chat", 9), ["src/ui/chat_view.rs"], "case and Windows separators");
        assert_eq!(best(&files, "rdme", 9), ["README.md"]);
        assert_eq!(best(&files, "", 2), ["chat", "README.md"]);
        assert!(best(&files, "zebra", 9).is_empty());
    }

    #[test]
    fn ignored_files_and_dependencies_are_left_out_without_a_git_repository_too() {
        let dir = project(&[
            "a.rs",
            ".github/ci.yml",
            ".git/config",
            "node_modules/x/index.js",
            "out/big.bin",
            "sub/keep.log",
            "sub/drop.log",
            "ünï/Größe.txt",
        ]);
        std::fs::write(dir.path().join(".gitignore"), "/out\n*.log\n!keep.log\n").unwrap();
        let index = Index::default();
        let mut all = index.find(dir.path(), "", 99);
        all.sort();
        assert_eq!(all, [".github/ci.yml", ".gitignore", "a.rs", "sub/keep.log", "ünï/Größe.txt"]);
        assert_eq!(index.find(dir.path(), "größe", 9), ["ünï/Größe.txt"]);
    }

    #[test]
    fn a_new_file_is_found_once_the_list_was_read_again() {
        let dir = project(&["a.rs"]);
        let index = Index::default();
        assert_eq!(index.find(dir.path(), "", 9), ["a.rs"]);
        std::fs::write(dir.path().join("b.rs"), "x").unwrap();
        assert_eq!(index.find(dir.path(), "", 9), ["a.rs"], "answered from memory");
        index.kept.lock().unwrap().read = Some(Instant::now() - FRESH * 2);
        assert_eq!(index.find(dir.path(), "", 9), ["a.rs"], "the old list still answers");
        let until = Instant::now() + Duration::from_secs(10);
        while index.find(dir.path(), "", 9) != ["a.rs", "b.rs"] {
            assert!(Instant::now() < until, "the list was not read again");
            std::thread::sleep(Duration::from_millis(5));
        }
        // another project has its own files
        let other = project(&["c.rs"]);
        assert_eq!(index.find(other.path(), "", 9), ["c.rs"]);
    }

    #[test]
    fn the_best_of_a_hundred_thousand_files_is_found() {
        let files: Vec<Box<str>> =
            (0..100_000).map(|i| format!("packages/module_{}/src/deep/file_{i}.rs", i % 500).into()).collect();
        assert_eq!(best(&files, "file_99999", 20), ["packages/module_499/src/deep/file_99999.rs"]);
        assert_eq!(best(&files, "file_9", 20).len(), 20);
    }
}
