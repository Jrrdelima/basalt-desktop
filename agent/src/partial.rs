//! Reads the file out of a `write` or `edit` call while its arguments still arrive: the path once it is whole, and the
//! text as far as it got. Only for the screen: a call runs from its complete arguments and from nothing else.
use serde_json::{json, Value};

/// The arguments that are shown, and the name each has on the screen's side.
const SHOWN: [(&str, &str); 4] = [("path", "path"), ("content", "text"), ("old", "old"), ("new", "text")];
/// Longer than any name in `SHOWN`, a string can be none of them.
const NAME_MAX: usize = 16;

#[derive(Default, PartialEq)]
enum Escape {
    #[default]
    None,
    Started,
    /// The digits of `\u` read so far.
    Hex(String),
}

#[derive(Default)]
enum At {
    /// Between strings.
    #[default]
    Outside,
    /// A name, or a value that is not shown.
    Plain { text: String, escaped: bool },
    /// The value of `SHOWN[key]`.
    Shown { key: usize, escape: Escape },
}

/// The arguments of one call, read piece by piece. Each character is read once.
#[derive(Default)]
struct Draft {
    at: At,
    depth: usize,
    /// The last string that ended, while it can still turn out to be a name.
    last: Option<String>,
    /// The shown value that comes next.
    next: Option<usize>,
    read: [bool; SHOWN.len()],
    /// The first half of a surrogate pair, until the other half comes.
    high: Option<u16>,
    /// A path is shown only when it is whole.
    path: String,
    closed: bool,
    /// Text not handed out yet, by its place in `SHOWN`.
    held: [String; SHOWN.len()],
    /// Some of it was handed out before.
    begun: bool,
}

impl Draft {
    fn put(&mut self, key: usize, c: char) {
        if SHOWN[key].0 == "path" { &mut self.path } else { &mut self.held[key] }.push(c);
    }

    /// One UTF-16 unit of a `\u` escape.
    fn unit(&mut self, key: usize, unit: u16) {
        if let Some(high) = self.high.take() {
            if (0xdc00..0xe000).contains(&unit) {
                if let Some(Ok(c)) = char::decode_utf16([high, unit]).next() {
                    self.put(key, c);
                }
                return;
            }
            self.put(key, '\u{fffd}');
        }
        if (0xd800..0xdc00).contains(&unit) {
            self.high = Some(unit);
        } else {
            self.put(key, char::from_u32(unit.into()).unwrap_or('\u{fffd}'));
        }
    }

    /// A character of a value that is no part of a pair.
    fn char(&mut self, key: usize, c: char) {
        if self.high.take().is_some() {
            self.put(key, '\u{fffd}');
        }
        self.put(key, c);
    }

    fn read(&mut self, c: char) {
        match std::mem::take(&mut self.at) {
            At::Outside => match c {
                '"' => {
                    self.last = None;
                    self.at = match self.next.take() {
                        Some(key) => At::Shown { key, escape: Escape::None },
                        None => At::Plain { text: String::new(), escaped: false },
                    };
                }
                ':' => {
                    // the first value of a name counts, and only a name of the call itself
                    let name = self.last.take().filter(|_| self.depth == 1);
                    self.next = name.and_then(|n| SHOWN.iter().position(|(k, _)| *k == n)).filter(|k| !self.read[*k]);
                }
                c if c.is_whitespace() => {}
                _ => {
                    self.last = None;
                    self.next = None;
                    match c {
                        '{' | '[' => self.depth += 1,
                        '}' | ']' => {
                            self.depth = self.depth.saturating_sub(1);
                            self.closed |= self.depth == 0;
                        }
                        _ => {}
                    }
                }
            },
            At::Plain { text, escaped: false } if c == '"' => self.last = Some(text),
            At::Plain { mut text, escaped } => {
                if text.len() <= NAME_MAX {
                    text.push(c);
                }
                self.at = At::Plain { text, escaped: !escaped && c == '\\' };
            }
            At::Shown { key, escape } => {
                let mut then = Escape::None;
                match escape {
                    Escape::None if c == '"' => {
                        if self.high.take().is_some() {
                            self.put(key, '\u{fffd}');
                        }
                        self.read[key] = true;
                        if SHOWN[key].0 == "path" {
                            self.held[key] = std::mem::take(&mut self.path);
                        }
                        return;
                    }
                    Escape::None if c == '\\' => then = Escape::Started,
                    Escape::None => self.char(key, c),
                    Escape::Started => match c {
                        'u' => then = Escape::Hex(String::new()),
                        'n' => self.char(key, '\n'),
                        't' => self.char(key, '\t'),
                        'r' => self.char(key, '\r'),
                        'b' => self.char(key, '\u{8}'),
                        'f' => self.char(key, '\u{c}'),
                        c => self.char(key, c),
                    },
                    Escape::Hex(mut digits) => {
                        digits.push(c);
                        if digits.chars().count() == 4 {
                            self.unit(key, u16::from_str_radix(&digits, 16).unwrap_or(0xfffd));
                        } else {
                            then = Escape::Hex(digits);
                        }
                    }
                }
                self.at = At::Shown { key, escape: then };
            }
        }
    }

    /// Take the next piece of the arguments; answers what it adds to what is shown. A call that arrives whole adds
    /// nothing: it is there to run already.
    fn push(&mut self, piece: &str) -> Option<Value> {
        if self.closed {
            return None;
        }
        piece.chars().for_each(|c| self.read(c));
        if self.closed && !self.begun || self.held.iter().all(String::is_empty) {
            return None;
        }
        self.begun = true;
        let mut out = json!({});
        for ((_, name), held) in SHOWN.iter().zip(&mut self.held) {
            if !held.is_empty() {
                out[name] = json!(std::mem::take(held));
            }
        }
        Some(out)
    }
}

struct Call {
    index: u64,
    tool: &'static str,
    draft: Draft,
    /// Its place among the calls on the turn, once something of it is shown.
    shown: Option<usize>,
}

/// The files one round writes, read from the same pieces its calls are put together from.
#[derive(Default)]
pub struct Files {
    calls: Vec<Call>,
    shown: usize,
}

impl Files {
    /// Read the `tool_calls` of a streamed chunk; answers the pieces to show, as `Writing::grow` takes them.
    pub fn feed(&mut self, parts: &Value) -> Vec<Value> {
        let mut out = Vec::new();
        for p in parts.as_array().into_iter().flatten() {
            let index = p["index"].as_u64().unwrap_or(0);
            let f = &p["function"];
            let at = self.calls.iter().position(|c| c.index == index).or_else(|| {
                let tool = ["write", "edit"].into_iter().find(|t| f["name"] == *t)?;
                self.calls.push(Call { index, tool, draft: Draft::default(), shown: None });
                Some(self.calls.len() - 1)
            });
            let (Some(at), Some(args)) = (at, f["arguments"].as_str()) else { continue };
            let call = &mut self.calls[at];
            let Some(mut piece) = call.draft.push(args) else { continue };
            piece["i"] = json!(*call.shown.get_or_insert_with(|| {
                piece["tool"] = json!(call.tool);
                self.shown += 1;
                self.shown - 1
            }));
            out.push(piece);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use basalt_common::writing::Writing;

    fn chunk(index: u64, name: &str, args: &str) -> Value {
        json!([{"index": index, "function": {"name": name, "arguments": args}}])
    }

    /// What is on the turn after a call's arguments came in the pieces `cut` makes of them.
    fn shown(name: &str, pieces: &[&str]) -> Value {
        let (mut files, mut turn) = (Files::default(), Writing::default());
        assert!(files.feed(&chunk(0, name, "")).is_empty());
        for p in pieces {
            assert!(turn.grow(0, &files.feed(&chunk(0, "", p))));
        }
        turn.read()[0]["calls"].clone()
    }

    #[test]
    fn a_call_reads_the_same_in_any_pieces() {
        let cases = [
            (
                "write",
                r#"{"path": "a\"b.txt", "content": "x\né 😀 \\ {\"path\": \"no\"} é", "n": [1, {"path": "in"}]}"#,
                json!([{"tool": "write", "path": "a\"b.txt", "text": "x\né 😀 \\ {\"path\": \"no\"} é"}]),
            ),
            (
                "edit",
                r#"{ "old" : "a}\t" , "new":"b\ud83d!", "path":"src/x.rs"}"#,
                json!([{"tool": "edit", "path": "src/x.rs", "old": "a}\t", "text": "b\u{fffd}!"}]),
            ),
            ("write", r#"{"content":"","path":"empty"}"#, json!([{"tool": "write", "path": "empty"}])),
        ];
        for (name, raw, want) in cases {
            let chars: Vec<String> = raw.chars().map(String::from).collect();
            assert_eq!(shown(name, &chars.iter().map(String::as_str).collect::<Vec<_>>()), want);
            for (at, _) in raw.char_indices().skip(12).filter(|(at, _)| *at < raw.len() - 1) {
                let got = shown(name, &[&raw[..at], &raw[at..]]);
                assert!(got == want || got == json!([]), "{raw} at {at}: {got}");
            }
        }
    }

    #[test]
    fn a_cut_text_is_shown_as_far_as_it_got_and_a_path_only_whole() {
        assert_eq!(shown("write", &[r#"{"path":"src/ma"#]), json!([]));
        assert_eq!(
            shown("write", &[r#"{"path":"p","content":"a\ud83d"#]),
            json!([{"tool": "write", "path": "p", "text": "a"}])
        );
        assert_eq!(shown("write", &[r#"{"content":"a\u00"#]), json!([{"tool": "write", "text": "a"}]));
    }

    #[test]
    fn a_call_in_one_piece_and_a_call_that_writes_no_file_show_nothing() {
        assert_eq!(shown("write", &[r#"{"path":"p","content":"all of it"}"#]), json!([]));
        assert_eq!(shown("run", &[r#"{"command":"#, r#""ls"}"#]), json!([]));
        let mut files = Files::default();
        assert!(files.feed(&chunk(0, "write", r#"{"path":"p","content":"x"}"#)).is_empty());
        assert!(files.feed(&json!([{"index": 0}])).is_empty());
    }

    #[test]
    fn several_calls_of_a_round_keep_apart_and_are_numbered_as_they_show() {
        let (mut files, mut turn) = (Files::default(), Writing::default());
        let calls = [
            (0, "read", r#"{"path":"r"}"#),
            (1, "write", r#"{"path":"whole","content":"x"}"#),
            (2, "write", r#"{"path":"a","content":"1"#),
            (3, "edit", r#"{"path":"b","old":"2"#),
            (2, "", r#"1"}"#),
            (3, "", r#"2","new":"3"}"#),
        ];
        for (i, name, args) in calls {
            assert!(turn.grow(0, &files.feed(&chunk(i, name, args))));
        }
        assert_eq!(
            turn.read()[0]["calls"],
            json!([{"tool": "write", "path": "a", "text": "11"}, {"tool": "edit", "path": "b", "old": "22", "text": "3"}])
        );
    }
}
