//! A long chat against the fake engine: the agent summarizes the older turns when the context is nearly full, the
//! chat file keeps every message, and the next request is smaller.
mod support;

use std::time::Duration;

use serde_json::{json, Value};
use support::Rig;
use tokio::time::timeout;

const CONTEXT: u64 = 2000;

#[tokio::test]
async fn a_chat_that_fills_the_context_is_summarized_and_goes_on() {
    timeout(Duration::from_secs(90), long_chat()).await.unwrap();
}

#[tokio::test]
async fn one_question_with_many_tool_rounds_is_summarized_between_rounds_and_finishes() {
    timeout(Duration::from_secs(90), sweep_once()).await.unwrap();
}

async fn long_chat() {
    let r = Rig::start(&[]).await;
    let chat = r.chat(json!([])).await;
    let ask = async |n: usize| {
        let text = format!("Question {n}: {}", "lorem ipsum dolor sit amet ".repeat(55));
        r.send(&chat, "none", &text, CONTEXT).await;
        r.ended(&chat).await
    };
    let prompt = |turns: &[Value]| turns.last().unwrap()["usage"]["prompt"].as_u64().unwrap();
    let mut grew = vec![];
    let mut turns = vec![];
    for n in 1..=4 {
        turns = ask(n).await;
        assert!(turns.iter().all(|t| t["role"] != "summary"), "no summary at question {n}");
        grew.push(prompt(&turns));
    }
    assert!(grew.windows(2).all(|w| w[1] > w[0] + 300), "{grew:?}");
    // the fifth question finds the last round at over 85% with its own text on top: the older turns are summarized
    turns = ask(5).await;
    let marker = turns.iter().position(|t| t["role"] == "summary").expect("a summary");
    assert_eq!(turns[marker]["content"], "Goal: keep talking. The fake engine summarized the earlier turns.");
    let after = prompt(&turns);
    assert!(after * 2 < grew[3] + 400, "the request shrank from about {} to {after}", grew[3] + 400);
    assert_eq!(turns.iter().filter(|t| t["role"] == "user").count(), 5, "every question stays in the chat");
    assert!(turns[0]["content"].as_str().unwrap().starts_with("Question 1"));
    // it goes on, and the file on disk holds the same chat
    turns = ask(6).await;
    assert_eq!(turns.last().unwrap()["content"], "Hello from the fake engine.");
    assert_eq!(r.saved(&chat)["turns"], json!(turns));
    println!("prompt tokens: {grew:?} then {after} after the summary");
}

/// One question, eight rounds of reads: the context fills inside it, and the summary goes between two rounds.
async fn sweep_once() {
    let r = Rig::start(&[]).await;
    let line = format!("{}\n", "lorem ipsum dolor sit amet ".repeat(4));
    std::fs::write(r.folder.path().join("big.txt"), line.repeat(9)).unwrap();
    let chat = r.chat(json!([])).await;
    r.send(&chat, "work", "Read big.txt over and over [sweep]", CONTEXT).await;
    let turns = r.ended(&chat).await;
    let roles: Vec<&str> = turns.iter().map(|t| t["role"].as_str().unwrap()).collect();
    let prompts0: Vec<u64> = turns.iter().filter_map(|t| t["usage"]["prompt"].as_u64()).collect();
    let marker = roles
        .iter()
        .position(|r| *r == "summary")
        .unwrap_or_else(|| panic!("a summary: {roles:?} {prompts0:?} {}", turns[3]["content"]));
    assert_eq!(turns[marker]["mid"], true);
    assert_eq!(roles[marker - 1], "tool", "between rounds, never between a call and its result: {roles:?}");
    assert_eq!(roles[marker + 1], "assistant");
    assert!(marker > 3 && roles.iter().filter(|r| **r == "user").count() == 1, "{roles:?}");
    // the question and every round are still in the chat, and the question ends with a plain answer
    assert!(turns[0]["content"].as_str().unwrap().contains("[sweep]"));
    let last = turns.last().unwrap();
    assert_eq!(last["content"], "Swept big.txt, and the summary kept me from reading it again.");
    let prompts: Vec<u64> = turns.iter().filter_map(|t| t["usage"]["prompt"].as_u64()).collect();
    let peak = *prompts.iter().max().unwrap();
    assert!(*prompts.last().unwrap() * 10 < peak * 6, "{prompts:?}");
    assert_eq!(r.saved(&chat)["turns"], json!(turns));
    println!("prompt tokens per round: {prompts:?}");
}
