//! What goes wrong on the way of a reply, through the real Agent and the fake engine: an engine that dies, an Agent that
//! dies, a file larger than the context.
mod support;

use std::time::Duration;

use serde_json::{json, Value};
use support::Rig;
use tokio::time::{sleep, timeout};

/// Long for these replies, for a computer that is busy with other things.
const WAIT: Duration = Duration::from_secs(180);

#[tokio::test]
async fn a_reply_is_written_again_after_the_engine_died_under_it() {
    let r = Rig::start(&[]).await;
    let chat = r.chat(json!([])).await;
    r.send(&chat, "none", "[die]", 8192).await;
    // while it waits, the half reply is there and says so
    let waiting = timeout(WAIT, async {
        loop {
            let (turns, _) = r.read(&chat).await;
            if let Some(t) = turns.get(1).filter(|t| t["retry"]["waiting"] == true) {
                return t.clone();
            }
            sleep(Duration::from_millis(20)).await;
        }
    });
    let t = waiting.await.unwrap();
    assert_eq!(t["content"], "The first half of a reply that ");
    assert_eq!((t["retry"]["why"].as_str(), t["error"].as_str()), (Some("The engine stopped. Trying again."), None));
    let turns = timeout(WAIT, r.ended(&chat)).await.unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["content"], "The whole reply, from an engine that runs again.");
    assert_eq!(turns[1]["retry"]["why"], "The engine stopped during this reply, so it was written again.");
    assert_eq!((turns[1]["retry"]["waiting"].as_bool(), turns[1]["error"].as_str()), (Some(false), None));
    assert_eq!(r.saved(&chat)["turns"], json!(turns));
}

#[tokio::test]
async fn an_engine_that_dies_every_time_ends_the_reply_with_what_it_wrote() {
    let r = Rig::start(&[]).await;
    let chat = r.chat(json!([])).await;
    r.send(&chat, "none", "[die always]", 8192).await;
    let turns = timeout(WAIT, r.ended(&chat)).await.unwrap();
    assert_eq!(turns[1]["content"], "The first half of a reply that ");
    let error = turns[1]["error"].as_str().unwrap();
    assert!(error.contains("the engine stopped (exit code -9)") && error.ends_with("Tried 3 times."), "{error}");
    assert!(turns[1]["retry"].is_null());
}

#[tokio::test]
async fn a_reply_survives_the_death_of_the_agent() {
    let mut r = Rig::start(&[]).await;
    let chat = r.chat(json!([])).await;
    r.send(&chat, "none", "[steady]", 8192).await;
    sleep(Duration::from_secs(4)).await;
    let (before, streaming) = r.read(&chat).await;
    assert!(streaming);
    r.crash().await;
    let (after, streaming) = r.read(&chat).await;
    assert!(!streaming);
    let text = |t: &[Value]| t[1]["content"].as_str().unwrap().to_string();
    let (had, kept) = (text(&before), text(&after));
    assert!(kept.len() * 2 > had.len() && kept.starts_with("w0 w1 "), "{} of {} characters", kept.len(), had.len());
    assert!(after[1]["error"].as_str().unwrap().starts_with("The reply was interrupted"), "{}", after[1]["error"]);
    // it goes on, and nothing of the crash is left beside the chat
    r.send(&chat, "none", "go on", 8192).await;
    let turns = timeout(WAIT, r.ended(&chat)).await.unwrap();
    assert_eq!((turns.len(), turns[3]["content"].as_str()), (4, Some("Hello from the fake engine.")));
    let beside: Vec<_> = std::fs::read_dir(r.data.path().join("agent/chats")).unwrap().flatten().collect();
    assert_eq!(beside.len(), 1, "{beside:?}");
}

#[tokio::test]
async fn a_file_larger_than_the_context_is_read_to_its_end() {
    let r = Rig::start(&[("BASALT_FAKE_CONTEXT", "8192")]).await;
    let line = |i: usize| format!("entry {i} of a file that takes three times the context\n");
    std::fs::write(r.folder.path().join("big.txt"), (1..=1200).map(line).collect::<String>()).unwrap();
    let chat = r.chat(json!([])).await;
    r.send(&chat, "work", "[pages]", 8192).await;
    let turns = timeout(WAIT, r.ended(&chat)).await.unwrap();
    let last = turns.last().unwrap();
    assert_eq!((last["content"].as_str(), last["error"].as_str()), (Some("Read big.txt to its end."), None));
    // every line went by once, and older pages gave way to summaries
    let pages: Vec<&str> =
        turns.iter().filter(|t| t["role"] == "tool").map(|t| t["content"].as_str().unwrap()).collect();
    let mut next = 1;
    for p in &pages {
        assert!(p.len() < 7000, "{}", p.len());
        for l in p.lines().filter_map(|l| l.split_once('\t')) {
            assert_eq!(l.0.parse(), Ok(next));
            next += 1;
        }
    }
    assert_eq!(next, 1201, "in {} pages", pages.len());
    assert!(turns.iter().any(|t| t["role"] == "summary"));
}

#[tokio::test]
async fn a_chat_that_an_earlier_version_filled_up_goes_on() {
    let r = Rig::start(&[("BASALT_FAKE_CONTEXT", "8192")]).await;
    let call =
        json!([{"id": "a", "type": "function", "function": {"name": "read", "arguments": "{\"path\":\"big.py\"}"}}]);
    let chat = r
        .chat(json!([
            {"role": "user", "content": "read big.py"},
            {"role": "assistant", "content": "", "tool_calls": call},
            {"role": "tool", "tool_call_id": "a", "content": "value = compute()\n".repeat(7000)},
            {"role": "assistant", "content": "", "error": "The model's context (8,192 tokens) is too small for this chat."},
        ]))
        .await;
    r.send(&chat, "work", "and now?", 8192).await;
    let turns = timeout(WAIT, r.ended(&chat)).await.unwrap();
    let last = turns.last().unwrap();
    assert_eq!((last["content"].as_str(), last["error"].as_str()), (Some("Hello from the fake engine."), None));
}
