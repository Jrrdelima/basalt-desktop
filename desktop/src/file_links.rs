//! Files that replies write down, like `src/main.rs:42`, and which of them the project has.
use crate::state::*;
use serde_json::{Value as V, json};
use std::{collections::HashMap, ops::Range, sync::LazyLock};

/// A path as a reply writes it, and the line it points to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRef {
    pub path: String,
    pub line: Option<usize>,
}

/// Names without an ending that are files.
const BARE: &[&str] = &["Makefile", "Dockerfile", "LICENSE", "README", "Gemfile", "Rakefile", "Procfile", "Justfile"];

/// The file that all of `text` names, like the inside of inline code or the address of a link.
pub fn file(text: &str) -> Option<FileRef> {
    static LINE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^(.+?)(?::(\d{1,7})(?::\d+|-\d+)?|#L(\d{1,7})(?:-L?\d+)?)?$").expect("valid")
    });
    if text.len() > 300 || text.contains("://") || text.starts_with(['-', '~']) || text.contains(char::is_whitespace) {
        return None;
    }
    let parts = LINE.captures(text)?;
    let path = parts.get(1)?.as_str();
    let line = parts.get(2).or(parts.get(3)).and_then(|n| n.as_str().parse().ok());
    let name = path.rsplit(['/', '\\']).next()?;
    let ending = name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map_or("", |(_, ending)| ending);
    // `1.5` and `e.g` are no files, `a.7z` is
    let known = (1..=12).contains(&ending.len())
        && ending.chars().all(|c| c.is_ascii_alphanumeric())
        && ending.contains(|c: char| c.is_ascii_alphabetic());
    (known || BARE.contains(&name) || name.starts_with('.') && name.len() > 2 && path != name)
        .then(|| FileRef { path: path.to_owned(), line })
}

/// The files written out in a text: a name with a folder or a line, so that `e.g.` and `node.js` stay words.
pub fn files(text: &str) -> Vec<(Range<usize>, FileRef)> {
    static PATH: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?:[A-Za-z]:[\\/])?[\w.@+\-/\\]*\w(?:(?::\d{1,7}(?:[:\-]\d+)?)|#L\d{1,7})?").expect("valid")
    });
    PATH.find_iter(text)
        .filter(|m| {
            // no part of an address or of a longer word
            let before = text[..m.start()].chars().next_back();
            !before.is_some_and(|c| c.is_alphanumeric() || ":/~$%{<=".contains(c))
        })
        .filter_map(|m| {
            let found = file(m.as_str())?;
            (found.line.is_some() || found.path.contains(['/', '\\'])).then(|| (m.range(), found))
        })
        .collect()
}

/// What the project answered about the paths in replies.
#[derive(Default)]
pub struct Named {
    /// The path in the project, or none for a path that leads to no file.
    known: HashMap<String, Option<String>>,
    wanted: Vec<String>,
}

impl Named {
    /// The file a path leads to. One that was not asked about yet is asked for next.
    pub fn find(&mut self, path: &str) -> Option<String> {
        if let Some(found) = self.known.get(path) {
            return found.clone();
        }
        if !self.wanted.iter().any(|w| w == path) {
            self.wanted.push(path.to_owned());
        }
        None
    }
    pub fn wants(&self) -> bool {
        !self.wanted.is_empty()
    }
    /// A reply may have written files: those that were missing are asked for again.
    pub fn look_again(&mut self) {
        self.known.retain(|_, found| found.is_some());
    }
}

impl State {
    /// Asks the project about the paths that were drawn and are not known.
    pub fn ask_named(&mut self) {
        let named = &mut self.project.named;
        let paths = std::mem::take(&mut named.borrow_mut().wanted);
        // answered or not, a path is asked for once
        named.borrow_mut().known.extend(paths.iter().map(|path| (path.clone(), None)));
        if paths.is_empty() || self.chat.folder["id"].is_null() {
            return;
        }
        let named = named.clone();
        let id = text(&self.chat.folder["id"]).to_owned();
        let route = format!("/a/v1/folders/{}/named", encode(&id));
        self.request("agent:request", json!(["POST", route, {"paths": paths}]), move |s, r| {
            let Ok(answer) = r else { return };
            if s.chat.folder["id"] == id.as_str() {
                let files = answer["files"].as_object().into_iter().flatten();
                let found = files.map(|(path, file): (&String, &V)| (path.clone(), file.as_str().map(str::to_owned)));
                named.borrow_mut().known.extend(found);
            }
        });
    }
    /// Shows a file of the project at a line.
    pub fn open_file_at(&mut self, path: String, line: Option<usize>) {
        if self.panel != Panel::Files {
            self.show_panel(Panel::Files);
        }
        self.open_file(path);
        if let Some(line) = line {
            // the line of a page or a drawing is in its source
            self.cache.insert("view-source".into(), json!(true));
            self.project.line = Some(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_told_from_other_words() {
        let at = |text: &str| file(text).map(|f| (f.path, f.line));
        for (text, path, line) in [
            ("src/main.rs", "src/main.rs", None),
            ("src/main.rs:42", "src/main.rs", Some(42)),
            ("src/main.rs:42:7", "src/main.rs", Some(42)),
            ("a/b.rs:10-20", "a/b.rs", Some(10)),
            ("a/b.rs#L7", "a/b.rs", Some(7)),
            (r"C:\work\a.cs:3", r"C:\work\a.cs", Some(3)),
            ("Makefile", "Makefile", None),
            (".github/workflows/ci.yml", ".github/workflows/ci.yml", None),
            ("web/.env", "web/.env", None),
        ] {
            assert_eq!(at(text), Some((path.to_owned(), line)), "{text}");
        }
        for text in
            ["", "1.5", "a b.rs", "https://a.b/c.rs", "~/a.rs", "--flag", "word", "src/", "x".repeat(400).as_str()]
        {
            assert_eq!(at(text), None, "{text}");
        }
    }

    #[test]
    fn paths_in_a_sentence_are_found_without_what_is_around_them() {
        let text =
            "See src/a.rs:4, (lib/b.py) and web\\c.ts. Not node.js, e.g. this, 1/2 or https://x.y/z.html; main.rs:9!";
        let found = files(text).into_iter().map(|(range, f)| (&text[range], f.line)).collect::<Vec<_>>();
        assert_eq!(found, [("src/a.rs:4", Some(4)), ("lib/b.py", None), ("web\\c.ts", None), ("main.rs:9", Some(9))]);
    }

    #[test]
    fn a_path_is_asked_for_once_and_again_after_a_reply() {
        let mut s = State::default();
        s.chat.folder = json!({"id":"p"});
        let find = |s: &State, path: &str| s.project.named.borrow_mut().find(path);
        assert_eq!(find(&s, "a.rs"), None);
        find(&s, "b.rs");
        s.outbox.clear();
        s.ask_named();
        assert_eq!(s.outbox[0]["args"][1], "/a/v1/folders/p/named");
        assert_eq!(s.outbox[0]["args"][2]["paths"], json!(["a.rs", "b.rs"]));
        let id = s.outbox[0]["id"].clone();
        s.receive(json!({"id":id,"reply":{"ok":true,"value":{"files":{"a.rs":"src/a.rs"}}}}));
        assert_eq!(find(&s, "a.rs").as_deref(), Some("src/a.rs"));
        assert_eq!(find(&s, "b.rs"), None);
        assert!(!s.project.named.borrow().wants());
        s.project.named.borrow_mut().look_again();
        find(&s, "b.rs");
        assert!(s.project.named.borrow().wants());
    }
}
