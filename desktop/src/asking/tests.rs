use super::*;

fn ready() -> State {
    let mut s = State::default();
    s.server = json!({"state":"running"});
    s.frame = json!({"models":[{"id":"m","status":{"value":"loaded"}}]});
    s.page = Page::Chat;
    s.chat.id = "c".into();
    s.chat.folder = json!({"id":"f"});
    s
}
fn ask(id: &str, multiple: bool) -> V {
    json!({"role":"tool","tool_call_id":id,"content":"","ask":{"question":"Which?","options":["A","B","C"],"multiple":multiple}})
}
fn turns(s: &mut State, turns: V) {
    let len = list(&turns).len();
    s.agent_event(&json!({"type":"turns","chat":"c","from":0,"len":len,"turns":turns}));
}
fn settle(s: &mut State) {
    s.chat.asking.since = None;
}
fn sent(s: &mut State) -> Vec<V> {
    let all = std::mem::take(&mut s.outbox);
    all.into_iter().filter(|r| r["args"][0] != "GET").map(|r| r["args"].clone()).collect()
}

#[test]
fn a_question_is_answered_once_and_not_by_a_click_meant_for_the_card_before() {
    let mut s = ready();
    turns(&mut s, json!([{"role":"user"},{"role":"assistant"},ask("q1", false),ask("q2", false)]));
    assert_eq!(questions(&s.chat).len(), 2);
    s.pick_answer(1);
    assert!(sent(&mut s).is_empty(), "the card just came up");
    settle(&mut s);
    s.pick_answer(9);
    s.pick_answer(1);
    s.pick_answer(0);
    let out = sent(&mut s);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0][1], "/a/v1/chats/c/send");
    assert_eq!(out[0][2]["answer"], json!({"id":"q1","picked":[1]}));
    assert_eq!((&out[0][2]["mode"], &out[0][2]["model"]), (&json!("ask"), &json!("m")));
    assert!(s.chat.asking.sending());
    // the next one takes its place, and starts afresh
    let mut done = ask("q1", false);
    done["ask"]["answer"] = json!(["B"]);
    turns(&mut s, json!([{"role":"user"},{"role":"assistant"},done,ask("q2", false)]));
    assert!(!s.chat.asking.sending() && s.chat.asking.arrived);
    s.pick_answer(0);
    assert!(sent(&mut s).is_empty(), "a double click does not answer it");
}

#[test]
fn several_answers_are_ticked_and_sent_together() {
    let mut s = ready();
    turns(&mut s, json!([{"role":"user"},{"role":"assistant"},ask("q", true)]));
    settle(&mut s);
    for i in [2, 0, 1, 1] {
        s.pick_answer(i);
    }
    assert_eq!(s.chat.asking.ticked, [0, 2]);
    s.send_answer();
    assert_eq!(sent(&mut s)[0][2]["answer"]["picked"], json!([0, 2]));
}

#[test]
fn the_keyboard_goes_round_the_answers() {
    let mut s = ready();
    turns(&mut s, json!([{"role":"user"},{"role":"assistant"},ask("q", false)]));
    settle(&mut s);
    s.step_answer(false);
    assert_eq!(s.chat.asking.at, 2);
    s.step_answer(true);
    s.step_answer(true);
    s.send_answer();
    assert_eq!(sent(&mut s)[0][2]["answer"]["picked"], json!([1]));
}

#[test]
fn an_answer_waits_for_the_model_and_a_refused_one_can_be_given_again() {
    let mut s = ready();
    turns(&mut s, json!([{"role":"user"},{"role":"assistant"},ask("q", false)]));
    settle(&mut s);
    // after a restart the engine is still loading
    s.server = json!({"state":"starting"});
    s.pick_answer(0);
    assert!(sent(&mut s).is_empty() && s.chat.asking.sending());
    s.server = json!({"state":"running"});
    s.send_queued();
    s.send_queued();
    assert_eq!(s.outbox.len(), 1);
    let id = s.outbox[0]["id"].clone();
    s.receive(json!({"id":id,"reply":{"ok":false,"error":"no folder"}}));
    assert_eq!(s.error, "no folder");
    assert!(!s.chat.asking.sending());
    s.outbox.clear();
    s.server = json!({"state":"stopped"});
    s.pick_answer(0);
    assert!(s.outbox.is_empty() && !s.chat.asking.sending() && s.error.contains("Choose a model"));
}

#[test]
fn a_question_shows_when_its_reply_has_ended_and_waits_behind_none() {
    let mut s = ready();
    s.chat.streaming = true;
    turns(&mut s, json!([{"role":"user"},{"role":"assistant"},ask("q", false)]));
    assert!(questions(&s.chat).is_empty());
    s.agent_event(&json!({"type":"status","chat":"c","streaming":false,"waiting":true}));
    assert_eq!(questions(&s.chat).len(), 1);
    // a chat that an older version went on with
    turns(&mut s, json!([{"role":"user"},{"role":"assistant"},ask("q", false),{"role":"user"}]));
    assert!(questions(&s.chat).is_empty());
}

#[test]
fn a_plan_goes_ahead_in_the_mode_before_it() {
    let mut s = ready();
    let plan = json!([{"role":"user"},{"role":"assistant","content":"## Plan","plan":true}]);
    s.next_mode();
    assert_eq!(s.chat.mode, Mode::Plan);
    assert_eq!(sent(&mut s)[0], json!(["PATCH","/a/v1/chats/c",{"mode":"plan"}]));
    turns(&mut s, plan.clone());
    assert!(s.plan_ready());
    assert_eq!(s.mode_after_plan(), Mode::Ask);
    // Keep planning puts the card away and leaves the mode
    s.keep_planning();
    assert!(!s.plan_ready() && s.chat.mode == Mode::Plan && s.focus == Some("message"));
    turns(
        &mut s,
        json!([{"role":"user"},{"role":"assistant","plan":true},{"role":"user"},{"role":"assistant","plan":true}]),
    );
    assert!(s.plan_ready(), "a new plan has a card of its own");
    sent(&mut s);
    s.fields.insert("message", "and test it".into());
    s.go_ahead();
    let out = sent(&mut s);
    assert_eq!(out[0], json!(["PATCH","/a/v1/chats/c",{"mode":"ask"}]));
    assert_eq!(
        (&out[1][2]["mode"], &out[1][2]["text"]),
        (&json!("ask"), &json!("Go ahead with the plan.\n\nand test it"))
    );
    assert!(s.field("message").is_empty() && !s.plan_ready());
}

#[test]
fn a_plan_made_from_auto_goes_ahead_in_auto_and_one_reached_past_auto_does_not() {
    let mut s = ready();
    s.set_mode(Mode::Auto);
    s.set_mode(Mode::Plan);
    assert_eq!(s.mode_after_plan(), Mode::Auto);
    // round the keys: Auto, Ask, Plan
    s.next_mode();
    s.next_mode();
    s.next_mode();
    assert_eq!((s.chat.mode, s.mode_after_plan()), (Mode::Plan, Mode::Ask));
    // the user may choose while the card is there
    s.next_mode();
    assert_eq!(s.mode_after_plan(), Mode::Auto);
}

#[test]
fn the_mode_belongs_to_the_chat() {
    let mut s = ready();
    s.set_mode(Mode::Auto);
    s.open_chat("d".into());
    let id = s.outbox.last().unwrap()["id"].clone();
    s.receive(json!({"id":id,"reply":{"ok":true,"value":{"id":"d","turns":[],"folder":{"id":"f"},"mode":"plan"}}}));
    assert_eq!(s.chat.mode, Mode::Plan);
    // a new chat starts in the last of Ask and Auto that was picked
    s.open_chat(String::new());
    assert_eq!(s.chat.mode, Mode::Auto);
}
