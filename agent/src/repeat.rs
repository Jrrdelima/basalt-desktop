//! Notices a model that goes round in circles: the same call with the same result, again and again within one question.
//! Its result then carries a note saying so.
use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::Value;

/// How often each call gave each result.
#[derive(Default)]
pub struct Repeats(HashMap<u64, usize>);

impl Repeats {
    /// Count one finished call; the note its result carries, when the same call has said the same often enough.
    /// A command run again after a change says something else, so it is not counted with the runs before it.
    pub fn see(&mut self, call: &Value, result: &str) -> Option<String> {
        let f = &call["function"];
        let (name, args) = (f["name"].as_str().unwrap_or(""), f["arguments"].as_str().unwrap_or(""));
        let mut h = DefaultHasher::new();
        // parsed, so the order of the keys and the spaces between them do not matter
        match serde_json::from_str::<Value>(args) {
            Ok(v) => sorted(&v).hash(&mut h),
            Err(_) => args.hash(&mut h),
        }
        (name, untimed(name, result)).hash(&mut h);
        let n = self.0.entry(h.finish()).or_default();
        *n += 1;
        match *n {
            3 => Some("[The same call has given this same result 3 times. Work with what it says, or try another way.]".into()),
            n if n == 5 || n >= 8 => Some(format!(
                "[The same call, the same result, {n} times now. Do not make it again: take another way, or tell the user what is missing.]"
            )),
            _ => None,
        }
    }

    /// Start again: a new message, or a summary in place of the results, is reason enough to look once more.
    pub fn reset(&mut self) {
        self.0.clear();
    }
}

fn sorted(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<_> = m.iter().map(|(k, v)| format!("{k:?}:{}", sorted(v))).collect();
            keys.sort();
            keys.join(",")
        }
        v => v.to_string(),
    }
}

/// What a command said without the times in it ("exit 0 after 3.1 s", "running after 75 s"), which differ each time.
fn untimed<'a>(name: &str, result: &'a str) -> Cow<'a, str> {
    if !matches!(name, "run" | "jobs") {
        return result.into();
    }
    let mut parts = result.split(" after ");
    let mut out = parts.next().unwrap_or("").to_string();
    for p in parts {
        let rest = p.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        match rest.strip_prefix(" s").filter(|_| rest.len() < p.len()) {
            Some(rest) => out.push_str(rest),
            None => {
                out.push_str(" after ");
                out.push_str(p);
            }
        }
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(name: &str, args: &str) -> Value {
        json!({"id": "c", "function": {"name": name, "arguments": args}})
    }

    #[test]
    fn the_third_fifth_and_every_call_from_the_eighth_on_say_so() {
        let mut r = Repeats::default();
        let c = call("read", r#"{"path": "a.rs", "from": 1}"#);
        let same = call("read", r#"{"from":1,"path":"a.rs"}"#);
        let said: Vec<bool> =
            (0..9).map(|i| r.see(if i % 2 == 0 { &c } else { &same }, "1\tfn main() {}").is_some()).collect();
        assert_eq!(said, [false, false, true, false, true, false, false, true, true]);
        r.reset();
        assert!(r.see(&c, "1\tfn main() {}").is_none());
    }

    #[test]
    fn taking_turns_between_two_calls_counts_and_another_result_does_not() {
        let mut r = Repeats::default();
        let (a, b) = (call("list", "{}"), call("search", r#"{"query":"x"}"#));
        for _ in 0..2 {
            assert!(r.see(&a, "a.rs").is_none() && r.see(&b, "No matches.").is_none());
        }
        assert!(r.see(&a, "a.rs").is_some(), "calls in between do not hide it");
        assert!(r.see(&b, "a.rs:1: x").is_none(), "it found something this time");
    }

    #[test]
    fn a_command_counts_by_its_output_not_its_time() {
        let mut r = Repeats::default();
        let c = call("run", r#"{"command":"cargo test"}"#);
        assert!(r.see(&c, "exit 1 after 3.1 s\n2 failed").is_none());
        assert!(r.see(&c, "exit 1 after 2.9 s\n1 failed").is_none(), "an edit changed the outcome");
        assert!(r.see(&c, "exit 1 after 3.0 s\n1 failed").is_none());
        assert!(r.see(&c, "exit 1 after 3.3 s\n1 failed").is_some());
        assert!(r.see(&call("run", "not json"), "exit 0 after 1.0 s").is_none());
        // looking at commands in the background that print nothing new
        let look = call("jobs", "{}");
        for (n, said) in [(5, false), (40, false), (75, true)] {
            let text = format!("run-1 running after {n} s: npm run dev\nready\nrun-2 running after {n} s: make");
            assert_eq!(r.see(&look, &text).is_some(), said);
        }
        assert_eq!(
            untimed("run", "exit 0 after 3 s\nlooks good after all, after 3 tries"),
            "exit 0\nlooks good after all, after 3 tries"
        );
        assert_eq!(untimed("read", "x after 3 s"), "x after 3 s");
    }
}
