//! Text files attached to a question. One that is too long for the context goes to the model as its start and a name it
//! reads the rest by (`output:file-3`). The turn keeps the whole text, for the window and for a model that cannot read.
//! Cut once, before the question is first sent: what the model got for a turn stays the same in every later request.
use std::sync::Arc;

use serde_json::{json, Value};

use crate::app::App;
use crate::size;
use crate::turns::Turns;

/// What a cut file has besides its text: its start, the line about the rest, and the name of the whole.
const CUT: [&str; 3] = ["start", "rest", "full"];

/// The file as the model gets it, `name` and all. `reads` when the model has the tool to get at the rest.
pub fn sent(f: &Value, reads: bool) -> String {
    let s = |k: &str| f[k].as_str().unwrap_or("");
    match f["start"].as_str().filter(|_| reads) {
        Some(start) => format!("{}:\n```\n{start}\n```\n{}", s("name"), s("rest")),
        None => format!("{}:\n```\n{}\n```", s("name"), s("text")),
    }
}

/// The bytes of its text that go to a model that reads.
pub fn len(f: &Value) -> usize {
    f["start"].as_str().or(f["text"].as_str()).map_or(0, str::len)
}

/// The name the whole text of `f` is read by; it is kept now if it was not before. None when that fails.
fn keep(app: &App, chat: &str, f: &mut Value) -> Option<String> {
    if f["full"].is_null() {
        match app.outputs.save(chat, "file", f["text"].as_str()?) {
            Ok(name) => f["full"] = json!(name),
            Err(e) => eprintln!("basalt-agent: an attached file is not kept: {e}"),
        }
    }
    f["full"].as_str().map(String::from)
}

/// What a summary of the turns up to `end` says about the files attached to them: it stands in their place, and the
/// model may need them again. Empty without any.
pub fn named(app: &App, turns: &Arc<Turns>, end: usize) -> String {
    let chat = turns.chat();
    let mut names = Vec::new();
    turns.each(|i, t| {
        let mut new = false;
        for f in t.get_mut("files").and_then(Value::as_array_mut).into_iter().flatten() {
            if i < end && f["text"].is_string() {
                new |= f["full"].is_null();
                let name = keep(app, &chat, f);
                names.extend(name.map(|n| format!("{} is {n}", f["name"].as_str().unwrap_or("a file"))));
            }
        }
        new
    });
    if names.is_empty() {
        return String::new();
    }
    format!("\n\nFiles the user attached, to read again when needed: {}.", names.join(", "))
}

/// Cut file `f` to at most `max` bytes, whole lines when it has any that short. False when it is short enough, or its
/// text cannot be kept: then it stays whole.
pub fn cut(app: &App, chat: &str, f: &mut Value, max: usize) -> bool {
    if !f["text"].is_string() || len(f) <= max {
        return false;
    }
    let Some(name) = keep(app, chat, f) else { return false };
    let text = f["text"].as_str().unwrap_or("");
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let lines = text[..end].rfind('\n');
    let start = &text[..lines.unwrap_or(end)];
    let rest = match lines {
        Some(_) => {
            let (n, all) = (start.lines().count(), text.lines().count());
            format!("[only the first {n} of {all} lines: go on with read, path {name}, from {}]", n + 1)
        }
        None => format!("[only the first {end} of {} bytes: all of it is in {name}]", text.len()),
    };
    let start = start.to_string();
    (f["start"], f["rest"]) = (json!(start), json!(rest));
    true
}

/// Before a round: cut the files of the questions that were not sent yet to what a context of `context` tokens has room
/// for, the long ones first.
pub fn fit_new(app: &App, turns: &Arc<Turns>, context: u64) {
    let from = turns.read(|t| t.iter().rposition(|t| t["role"] == "assistant").map_or(0, |i| i + 1));
    let files = |t: &Value| t["files"].as_array().into_iter().flatten().map(len).collect::<Vec<_>>();
    let sizes: Vec<usize> = turns.read(|t| t[from..].iter().flat_map(files).collect());
    let max = size::level(&sizes, size::round(context));
    if sizes.iter().all(|s| *s <= max) {
        return;
    }
    let chat = turns.chat();
    turns.each(|i, t| i >= from && cut_all(app, &chat, t, max));
}

/// `cut` for every file of a turn.
pub fn cut_all(app: &App, chat: &str, t: &mut Value, max: usize) -> bool {
    let mut any = false;
    for f in t.get_mut("files").and_then(Value::as_array_mut).into_iter().flatten() {
        any |= cut(app, chat, f, max);
    }
    any
}

/// Files as they come with a question, or with the turns of a copied chat: whole. The names of another chat, or of a
/// question that was edited, lead nowhere.
pub fn whole(files: &mut Value) {
    for f in files.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        CUT.iter().for_each(|k| {
            f.remove(*k);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_file_is_cut_at_a_line_and_names_the_next_one() {
        let app = crate::loop_tests::rig(vec![]).await.app;
        let text: String = (1..=1000).map(|i| format!("entry {i} caf\u{e9}\n")).collect();
        let mut f = json!({"name": "app.log", "size": text.len(), "text": text});
        let before = f.clone();
        assert!(!cut(&app, "c_1", &mut f, text.len()) && f == before, "it fits");
        assert!(cut(&app, "c_1", &mut f, 1000));
        let (start, rest) = (f["start"].as_str().unwrap(), f["rest"].as_str().unwrap());
        let n = start.lines().count();
        assert!(start.len() <= 1000 && start.ends_with(&format!("entry {n} caf\u{e9}")), "{start}");
        assert_eq!(
            rest,
            format!("[only the first {n} of 1000 lines: go on with read, path output:file-1, from {}]", n + 1)
        );
        assert_eq!(f["text"], before["text"], "the turn keeps the whole");
        assert_eq!(sent(&f, true), format!("app.log:\n```\n{start}\n```\n{rest}"));
        assert_eq!(sent(&f, false), sent(&before, true), "a model that cannot read gets it whole");
        // cut again after a refusal: the same name
        assert!(cut(&app, "c_1", &mut f, 300) && len(&f) <= 300);
        assert_eq!(f["full"], "output:file-1");
        let mut files = json!([f]);
        whole(&mut files);
        assert_eq!(files[0], before);
        // one line without an end
        let mut f = json!({"name": "min.js", "text": "\u{e9}".repeat(5000)});
        assert!(cut(&app, "c_1", &mut f, 1001));
        assert_eq!(f["rest"], "[only the first 1000 of 10000 bytes: all of it is in output:file-2]");
        // both long files of a question are cut
        let mut t = json!({"role": "user", "content": "q", "files": [before, before]});
        assert!(cut_all(&app, "c_1", &mut t, 1000) && t["files"].as_array().unwrap().iter().all(|f| len(f) <= 1000));
        // a chat that keeps nothing sends it whole
        let mut f = before.clone();
        assert!(!cut(&app, "", &mut f, 1000) && f == before);
    }
}
