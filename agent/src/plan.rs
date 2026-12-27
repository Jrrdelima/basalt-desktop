//! What the model is told about the chat's mode, and when a reply is a plan.
//!
//! The system prompt and the tools are the same in every mode, so switching never changes the start of what the engine
//! has read. The mode goes with the question instead, and only when it is another than the question before had.
use serde_json::Value;

use crate::runloop::Mode;

const PLAN: &str = "Plan mode: change nothing yet. write and edit are refused, and every command asks the user first, \
so use run only to look. Read and search until you know what to do, and ask when a choice is the user's. Then reply with \
the plan: the heading \"## Plan\", the goal in one line, numbered steps that name the files and what changes in them, and \
how to check the result. The user approves it in the app, so do not ask whether to go ahead. If the message only asks \
something, just answer it.";
const OVER: &str = "Plan mode is over: write and edit work again. ";
const ASK: &str = "Edits and commands wait for the user's approval.";
const AUTO: &str =
    "Auto mode: edits and commands run as you make them, and git keeps every change for the user to review.";

/// What a question says about its mode after one in mode `before`; nothing when that is the same.
pub fn note(before: Mode, now: Mode) -> Option<String> {
    let text = match now {
        _ if before == now => return None,
        Mode::Plan => PLAN,
        Mode::Auto => AUTO,
        Mode::Ask => ASK,
    };
    let over = if before == Mode::Plan { OVER } else { "" };
    Some(format!("({over}{text})"))
}

/// Whether a reply holds a plan: a heading, or a bold line, that begins or ends with the word "plan", and text below it.
/// An answer to a question in plan mode has none.
fn is_plan(reply: &str) -> bool {
    let reply = crate::title::without_think(reply);
    let mut code = false;
    let mut headed = false;
    for line in reply.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            code = !code;
        }
        if headed && !line.is_empty() {
            return true;
        }
        let bold = line.starts_with("**") && line.trim_end_matches(':').ends_with("**");
        if !code && (line.starts_with('#') || bold) {
            let words: Vec<String> =
                line.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
            headed = [words.first(), words.last()].into_iter().flatten().any(|w| w.ends_with("plan"));
        }
    }
    false
}

/// Whether the reply that ended at turn `m` is a plan the user decides on: its question was asked in plan mode, or the
/// chat went there since.
pub fn made(turns: &[Value], m: usize, now: Mode) -> bool {
    let asked = turns[..m].iter().rfind(|t| t["role"] == "user").and_then(|t| Mode::of(&t["mode"]));
    (now == Mode::Plan || asked == Some(Mode::Plan)) && is_plan(turns[m]["content"].as_str().unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_is_told_once_and_leaving_plan_says_so() {
        for m in [Mode::Ask, Mode::Auto, Mode::Plan] {
            assert_eq!(note(m, m), None);
        }
        assert!(note(Mode::Ask, Mode::Plan).unwrap().starts_with("(Plan mode"));
        assert!(note(Mode::Ask, Mode::Auto).unwrap().starts_with("(Auto mode"));
        let go = note(Mode::Plan, Mode::Ask).unwrap();
        assert!(go.contains("Plan mode is over") && go.contains("wait for the user's approval"), "{go}");
        assert!(note(Mode::Plan, Mode::Auto).unwrap().contains("Plan mode is over"));
    }

    #[test]
    fn a_plan_is_known_by_its_heading() {
        for yes in [
            "## Plan\n1. Read",
            "Here it is.\n\n# Plan: a dark theme\n\nGoal: dark\n1. a.css",
            "**Plan**\n\n1. one",
            "**Implementation plan:**\n- one",
            "### Umsetzungsplan\n1. eins",
            "<think>## Plan\nno</think>## The plan\n1. one",
        ] {
            assert!(is_plan(yes), "{yes}");
        }
        for no in [
            "The function reads the file.",
            "## Explanation\nIt plans the route.",
            "I plan to read it.",
            "```md\n# Plan\n1. x\n```",
            "## Plan",
            "Which **plan** do you mean?\nA or B",
            "",
        ] {
            assert!(!is_plan(no), "{no}");
        }
    }
}
