//! Questions the model puts to the user, with answers to pick.
//!
//! The `ask` tool writes the question on its tool turn and the run ends there: nothing waits in memory, so a question
//! is as good after a restart as before. The pick fills in the tool's result, and a new run goes on from it. A message
//! the user writes instead closes the question and follows it as the answer.
use serde_json::{json, Value};

pub const TOOL: &str = "ask";
const OPTIONS_MAX: usize = 4;

/// The question of an `ask` call as its turn holds it, or what is wrong with the call.
pub fn question(args: &Value) -> Result<Value, String> {
    let text = args["question"].as_str().unwrap_or("").trim();
    if text.is_empty() {
        return Err("ask needs \"question\"".into());
    }
    let mut options: Vec<&str> = Vec::new();
    for o in args["options"].as_array().into_iter().flatten() {
        match o.as_str().map(str::trim) {
            Some(o) if !o.is_empty() && !options.contains(&o) => options.push(o),
            _ => {}
        }
    }
    if options.is_empty() || options.len() > OPTIONS_MAX {
        return Err(format!("ask needs one to {OPTIONS_MAX} options, each a short answer as text"));
    }
    Ok(json!({"question": text, "options": options, "multiple": args["multiple"] == true}))
}

fn is_open(t: &Value) -> bool {
    t["ask"].is_object() && t["ask"]["answer"].is_null()
}

/// The questions of the last round that have no answer yet, by their turns. No run starts while there is one.
pub fn open(turns: &[Value]) -> Vec<usize> {
    let round = turns.iter().rposition(|t| t["role"] != "tool").map_or(0, |i| i + 1);
    (round..turns.len()).filter(|i| is_open(&turns[*i])).collect()
}

/// Fill in what the user picked, by place among the options.
pub fn answer(t: &mut Value, picked: &[usize]) -> Result<(), String> {
    if !is_open(t) {
        return Err("This question is already answered.".into());
    }
    let ask = &t["ask"];
    let labels: Vec<&str> = picked.iter().filter_map(|i| ask["options"][*i].as_str()).collect();
    if labels.is_empty() || labels.len() != picked.len() || labels.len() > 1 && ask["multiple"] != true {
        return Err("That is not one of the answers.".into());
    }
    let said = labels.join("; ");
    let labels = json!(labels);
    t["content"] = json!(format!("The user chose: {said}"));
    t["note"] = json!(said);
    t["ask"]["answer"] = labels;
    Ok(())
}

/// The user writes instead of picking: the message that follows is the answer.
pub fn answer_in_words(t: &mut Value) {
    t["content"] = json!("The user answers in their own words in the next message.");
    t["note"] = json!("in your own words");
    t["ask"]["answer"] = json!([]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(multiple: bool) -> Value {
        let args = json!({"question": " Which one? ", "options": ["A", " B ", "", "A", 7], "multiple": multiple});
        json!({"role": "tool", "tool_call_id": "c1", "content": "", "ask": question(&args).unwrap()})
    }

    #[test]
    fn a_question_has_text_and_one_to_four_answers() {
        assert_eq!(asked(false)["ask"], json!({"question": "Which one?", "options": ["A", "B"], "multiple": false}));
        for bad in [
            json!({}),
            json!({"question": "x"}),
            json!({"question": "x", "options": []}),
            json!({"question": "x", "options": "A"}),
            json!({"question": " ", "options": ["A"]}),
            json!({"question": "x", "options": ["1", "2", "3", "4", "5"]}),
        ] {
            assert!(question(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_pick_is_the_result_and_counts_once() {
        let mut t = asked(false);
        assert!(answer(&mut t, &[]).is_err());
        assert!(answer(&mut t, &[2]).is_err());
        assert!(answer(&mut t, &[0, 1]).is_err(), "only one may be picked");
        answer(&mut t, &[1]).unwrap();
        assert_eq!((t["content"].as_str(), &t["ask"]["answer"]), (Some("The user chose: B"), &json!(["B"])));
        assert!(answer(&mut t, &[0]).is_err());
        let mut t = asked(true);
        answer(&mut t, &[0, 1]).unwrap();
        assert_eq!(t["note"], "A; B");
    }

    #[test]
    fn only_the_last_round_has_open_questions() {
        let mut turns = vec![
            json!({"role": "user", "content": "go"}),
            json!({"role": "assistant", "content": "", "tool_calls": []}),
            asked(false),
            json!({"role": "tool", "tool_call_id": "c2", "content": "read"}),
            asked(false),
        ];
        assert_eq!(open(&turns), [2, 4]);
        answer(&mut turns[2], &[0]).unwrap();
        assert_eq!(open(&turns), [4]);
        answer_in_words(&mut turns[4]);
        assert!(open(&turns).is_empty());
        // a chat an older version went on with: what came after answered it
        let past = [asked(false), json!({"role": "user", "content": "B"})];
        assert!(open(&past).is_empty() && open(&[]).is_empty());
    }
}
