//! Files a model is still writing, as the Agent holds them and the app draws them: by the turn that writes, one object
//! `{tool, path?, old?, text?}` for each call. They are not part of the turns: no chat file, no request and no tool
//! ever sees them. An event carries only what came since the last one, and each event of the chat names the turns that
//! still write.
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Writing(BTreeMap<usize, Vec<Value>>);

impl Writing {
    /// Add the pieces of an event to the calls of `turn`: each names its call by `i`, and its strings go after those
    /// held. Answers whether they fit: a call that begins must be the next one.
    pub fn grow(&mut self, turn: usize, pieces: &[Value]) -> bool {
        let calls = self.0.entry(turn).or_default();
        for p in pieces {
            let (Some(i), Some(fields)) = (p["i"].as_u64(), p.as_object()) else { return false };
            let i = i as usize;
            if i > calls.len() {
                return false;
            }
            if i == calls.len() {
                calls.push(Value::Object(Map::new()));
            }
            append(&mut calls[i], fields);
        }
        true
    }

    /// Hold pieces for an event as they are: those of one call become one.
    pub fn join(&mut self, turn: usize, pieces: Vec<Value>) {
        let held = self.0.entry(turn).or_default();
        for p in pieces {
            match (held.iter_mut().find(|h| h["i"] == p["i"]), p.as_object()) {
                (Some(h), Some(fields)) => append(h, fields),
                _ => held.push(p),
            }
        }
    }

    /// The calls of `turn` came whole, or it ended without them. Answers whether it wrote.
    pub fn end(&mut self, turn: usize) -> bool {
        self.0.remove(&turn).is_some()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The turns that write, and their calls.
    pub fn turns(&self) -> impl DoubleEndedIterator<Item = (usize, &[Value])> {
        self.0.iter().map(|(turn, calls)| (*turn, &calls[..]))
    }

    /// What an event says of them: the turns that write.
    pub fn named(&self) -> Value {
        json!(self.0.keys().collect::<Vec<_>>())
    }

    /// Keep the files of the turns an event names; none when it names none.
    pub fn keep(&mut self, named: &Value) {
        if !self.0.is_empty() {
            let named = named.as_array().map_or(&[][..], |n| n);
            self.0.retain(|turn, _| named.iter().any(|n| n.as_u64() == Some(*turn as u64)));
        }
    }

    /// All of it, as a chat is read.
    pub fn read(&self) -> Value {
        json!(self.0.iter().map(|(turn, calls)| json!({"turn": turn, "calls": calls})).collect::<Vec<_>>())
    }

    /// The files of a chat that was read.
    pub fn from(read: &Value) -> Self {
        let turns = read.as_array().into_iter().flatten();
        Self(turns.filter_map(|t| Some((t["turn"].as_u64()? as usize, t["calls"].as_array()?.clone()))).collect())
    }
}

/// Put each string of a piece after the one the call holds.
fn append(call: &mut Value, piece: &Map<String, Value>) {
    for (key, piece) in piece {
        let Some(piece) = piece.as_str() else { continue };
        match &mut call[key] {
            Value::String(held) => held.push_str(piece),
            held => *held = json!(piece),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_go_after_what_is_held_and_a_gap_is_told() {
        let mut w = Writing::default();
        assert!(w.grow(3, &[json!({"i": 0, "tool": "write", "path": "a.txt", "text": "on"})]));
        assert!(w.grow(3, &[json!({"i": 0, "text": "e\n"}), json!({"i": 1, "tool": "edit"})]));
        assert!(w.grow(5, &[json!({"i": 0, "tool": "write"})]));
        assert!(w.grow(3, &[json!({"i": 1, "old": "b"})]));
        let first = json!([{"tool": "write", "path": "a.txt", "text": "one\n"}, {"tool": "edit", "old": "b"}]);
        assert_eq!(w.read(), json!([{"turn": 3, "calls": first}, {"turn": 5, "calls": [{"tool": "write"}]}]));
        assert_eq!(Writing::from(&w.read()), w);
        assert!(!w.grow(3, &[json!({"i": 3, "text": "?"})]));
        // pieces that wait for an event go out as one for each call, and mean the same
        let pieces = vec![
            json!({"i": 0, "tool": "write", "path": "a.txt"}),
            json!({"i": 0, "text": "on"}),
            json!({"i": 1, "tool": "edit", "old": "b"}),
            json!({"i": 0, "text": "e\n"}),
        ];
        let mut news = Writing::default();
        news.join(7, pieces);
        let (_, calls) = news.turns().next().unwrap();
        assert_eq!(calls.len(), 2);
        let mut again = Writing::default();
        assert!(again.grow(3, calls));
        assert_eq!(again.read()[0]["calls"], first);
        assert_eq!(w.named(), json!([3, 5]));
        assert!(!w.end(4));
        w.keep(&json!([5]));
        assert_eq!(w.named(), json!([5]));
        w.keep(&Value::Null);
        assert!(w.is_empty() && Writing::from(&Value::Null).is_empty());
    }
}
