use super::{Desktop, Page, json, window_tests::window};
use basalt_desktop::asking::Mode;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use serde_json::Value as V;

fn chat(cx: &mut TestAppContext, turns: V) -> (Entity<Desktop>, &mut VisualTestContext) {
    let (view, win) = window(cx, Page::Chat);
    win.simulate_resize(size(px(1000.), px(700.)));
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.server = json!({"state":"running"});
            ui.s.frame = json!({"models":[{"id":"m","status":{"value":"loaded"}}]});
            ui.s.chat.id = "c".into();
            ui.s.chat.folder = json!({"id":"f","name":"demo","path":"/work/demo"});
            ui.s.focus = Some("message");
            ui.sync(w, cx);
            let len = turns.as_array().unwrap().len();
            ui.s.agent_event(&json!({"type":"turns","chat":"c","from":0,"len":len,"turns":turns}));
            ui.s.outbox.clear();
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    (view, win)
}
fn question(multiple: bool) -> V {
    json!([{"role":"user","content":"go"},{"role":"assistant","content":"","tool_calls":[{"id":"q","function":{"name":"ask","arguments":"{}"}}]},
        {"role":"tool","tool_call_id":"q","content":"","ask":{"question":"Which database?","options":["Postgres","SQLite"],"multiple":multiple}}])
}
fn plan() -> V {
    json!([{"role":"user","content":"go"},{"role":"assistant","content":"## Plan\n1. one","plan":true}])
}
fn click(win: &mut VisualTestContext, what: &'static str) {
    let at = win.debug_bounds(what).unwrap().center();
    win.simulate_click(at, Modifiers::default());
}
/// A card takes no answer in its first moment.
fn settle() {
    std::thread::sleep(std::time::Duration::from_millis(400));
}
fn bodies(view: &Entity<Desktop>, win: &mut VisualTestContext) -> Vec<V> {
    win.update(|_, app| {
        view.update(app, |ui, _| {
            let sends = ui.s.outbox.iter().filter(|r| r["args"][1] == "/a/v1/chats/c/send");
            sends.map(|r| r["args"][2].clone()).collect()
        })
    })
}

#[gpui::test]
fn an_answer_is_picked_with_the_mouse(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, question(false));
    let (card, composer) = (win.debug_bounds("asking-card").unwrap(), win.debug_bounds("chat-composer").unwrap());
    assert!(card.bottom() < composer.top() && card.size.width <= composer.size.width);
    settle();
    click(win, "answer-1");
    assert_eq!(bodies(&view, win)[0]["answer"], json!({"id":"q","picked":[1]}));
}

#[gpui::test]
fn an_answer_is_picked_with_the_keyboard_and_words_go_to_the_message_box(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, question(false));
    settle();
    win.simulate_keystrokes("down enter");
    assert_eq!(bodies(&view, win)[0]["answer"]["picked"], json!([1]));

    let (view, win) = chat(cx, question(false));
    settle();
    win.simulate_keystrokes("1");
    assert_eq!(bodies(&view, win)[0]["answer"]["picked"], json!([0]));

    let (view, win) = chat(cx, question(false));
    settle();
    win.simulate_keystrokes("n o n e enter");
    let sent = bodies(&view, win);
    assert_eq!((&sent[0]["text"], &sent[0]["answer"]), (&json!("none"), &V::Null));
}

#[gpui::test]
fn several_answers_are_ticked_with_space_and_sent_with_enter(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, question(true));
    settle();
    win.simulate_keystrokes("space down space enter");
    assert_eq!(bodies(&view, win)[0]["answer"]["picked"], json!([0, 1]));
}

#[gpui::test]
fn a_question_leaves_a_half_written_message_alone(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, json!([{"role":"user","content":"go"}]));
    win.simulate_keystrokes("a b");
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.agent_event(&json!({"type":"turns","chat":"c","from":0,"len":3,"turns":question(false)}));
            ui.sync(w, cx);
        })
    });
    settle();
    win.simulate_keystrokes("1");
    win.update(|_, app| assert_eq!(view.read(app).s.field("message"), "ab1"));
    assert!(bodies(&view, win).is_empty());
    // Tab goes to the card
    win.simulate_keystrokes("tab enter");
    assert_eq!(bodies(&view, win)[0]["answer"]["picked"], json!([0]));
}

#[gpui::test]
fn what_waits_behind_a_question_can_be_changed_but_not_sent_before_it(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, question(false));
    win.simulate_resize(size(px(960.), px(640.)));
    let row = |i| json!({"id":format!("w{i}"),"text":"later","files":[],"model":"m","held":false});
    let waiting: Vec<V> = (0..8).map(row).collect();
    win.update(|w, app| {
        view.update(app, |ui, cx| {
            ui.s.agent_event(&json!({"type":"queue","chat":"c","queue":waiting,"paused":false,"due":null}));
            ui.sync(w, cx);
        })
    });
    win.run_until_parked();
    let at = |win: &mut VisualTestContext, what| win.debug_bounds(what).unwrap();
    let (card, queue, composer) = (at(win, "asking-card"), at(win, "queue"), at(win, "chat-composer"));
    assert!(card.top() > px(0.) && card.bottom() <= queue.top() && queue.bottom() <= composer.top());
    assert_eq!(composer.bottom(), px(618.));
    assert!(win.debug_bounds("queued-now-0").is_none() && win.debug_bounds("queued-edit-0").is_some());
    settle();
    click(win, "answer-1");
    assert_eq!(bodies(&view, win)[0]["answer"]["picked"], json!([1]));
}

#[gpui::test]
fn shift_tab_goes_through_the_modes(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, json!([]));
    for mode in [Mode::Plan, Mode::Auto, Mode::Ask] {
        win.simulate_keystrokes("shift-tab");
        win.update(|_, app| assert_eq!(view.read(app).s.chat.mode, mode));
    }
}

#[gpui::test]
fn a_plan_is_approved_or_kept_in_work(cx: &mut TestAppContext) {
    let (view, win) = chat(cx, plan());
    click(win, "Go ahead");
    assert_eq!(bodies(&view, win)[0]["text"], "Go ahead with the plan.");

    let (view, win) = chat(cx, plan());
    win.simulate_keystrokes("tab right enter");
    win.run_until_parked();
    assert!(win.debug_bounds("asking-card").is_none() && bodies(&view, win).is_empty());
    win.simulate_keystrokes("m o r e enter");
    let sent = bodies(&view, win);
    assert_eq!((&sent[0]["text"], &sent[0]["mode"]), (&json!("more"), &json!("plan")));
}
