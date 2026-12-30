use super::*;

#[test]
fn browser_actions_are_bounded() {
    for url in
        ["file:///etc/hosts", "about:blank", "chrome://settings", "javascript:alert(1)", "https://user:pwd@example.org"]
    {
        assert!(Action::parse(&json!({"action":"open","url":url})).is_err());
    }
    for args in [
        json!({"action":"click","target":-1}),
        json!({"action":"fill","target":1,"text":"a".repeat(1025)}),
        json!({"action":"open","url":"https://example.org","script":"unsafe"}),
        json!({"action":"eval"}),
    ] {
        assert!(Action::parse(&args).is_err());
    }
    let open = Action::parse(&json!({"action":"open","url":"https://example.org"})).unwrap();
    assert_eq!(open.describe(None).unwrap(), "Open and read https://example.org/");
    assert!(Action::Read.describe(None).is_err());
}

#[tokio::test]
#[ignore = "requires installed Chromium, Chrome or Edge on this machine"]
async fn panel_browser_on_loopback() {
    tokio::time::timeout(Duration::from_secs(30), fixture()).await.unwrap();
}

async fn fixture() {
    use axum::{response::Html, routing::get, Router};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let app=Router::new().route("/",get(||async{Html(r#"<!doctype html><title>Fixture</title>
        <input type=search placeholder=Query><button onclick="document.querySelector('p').innerText=document.querySelector('input').value">Show</button>
        <input type=password value=private><p>Ready</p><a href="/next">Next</a>
        <div style="height:110vh"></div><div>Bottom</div>"#)}))
        .route("/next",get(||async{Html("<p>Second page</p>")}));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut s = Session::default();
    let now = std::time::Instant::now();
    let first = s.run(&Action::Open { url }, 8000).await.unwrap();
    eprintln!("Open including startup {:?}", now.elapsed());
    assert!(first.contains("Ready") && first.contains("Show") && !first.contains("private"), "{first}");
    let tab = s.tab.as_mut().unwrap();
    assert!(tab.preview().await.unwrap()["image"].as_str().unwrap().starts_with("data:image/jpeg;base64,/9j"));
    assert_eq!(tab.page["controls"].as_array().unwrap().len(), 3);
    s.target = Some(1);
    let preview = s.control(Input::Frame).await.unwrap();
    assert!(preview["pointer"]["x"].as_f64().unwrap() > 0.);
    let frame = preview["frame"].clone();
    let x = 20. / frame["width"].as_f64().unwrap();
    let y = 15. / frame["height"].as_f64().unwrap();
    assert!(s.control(Input::Click { x, y, frame: frame.clone() }).await.is_err());
    assert_eq!(s.control(Input::Take).await.unwrap()["manual"], true);
    assert!(s.control(Input::Frame).await.unwrap()["pointer"].is_null());
    assert!(s.run(&Action::Click { target: 1 }, 8000).await.is_err());
    assert!(s.control(Input::Click { x, y, frame: Value::Null }).await.is_err());
    s.control(Input::Click { x, y, frame }).await.unwrap();
    s.control(Input::Text { text: "manual".into() }).await.unwrap();
    s.control(Input::Key { key: "Backspace".into() }).await.unwrap();
    assert_eq!(s.control(Input::Resume).await.unwrap()["manual"], false);
    assert!(s.run(&Action::Click { target: 1 }, 8000).await.is_err());
    let now = std::time::Instant::now();
    s.run(&Action::Read, 8000).await.unwrap();
    eprintln!("Warm read {:?}", now.elapsed());
    assert!(s.run(&Action::Click { target: 1 }, 8000).await.unwrap().contains("manua"));
    let input = "Basalt 'test' \"example\"";
    s.run(&Action::Fill { target: 0, text: input.into() }, 8000).await.unwrap();
    assert!(s.run(&Action::Click { target: 1 }, 8000).await.unwrap().contains(input));
    let tab = s.tab.as_mut().unwrap();
    tab.eval(tab.world.unwrap(), "document.querySelector('button').textContent='Changed'".into()).await.unwrap();
    assert!(s.run(&Action::Click { target: 1 }, 8000).await.is_err());
    assert!(s.run(&Action::Scroll { direction: Direction::Down }, 8000).await.unwrap().contains("Bottom"));
    s.run(&Action::Scroll { direction: Direction::Up }, 8000).await.unwrap();
    assert!(s.run(&Action::Click { target: 2 }, 8000).await.unwrap().contains("Second page"));
    // A pending model action must be discarded even if the user returns to the same page.
    use crate::{
        api::browser_control,
        loop_tests::{call_reply, rig, text_reply, work_agent},
        runloop::run,
    };
    let call = call_reply(&[("b", "browser", r#"{"action":"close"}"#)]);
    let rig = rig(vec![&call, &text_reply("done")]).await;
    let agent = crate::agents::with_browser(work_agent(&rig));
    s.interrupted = false;
    s.id = "fixture".into();
    *rig.ctx.browser.lock().await = s;
    let (ctx, turns) = (rig.ctx.clone(), rig.turns.clone());
    let task = tokio::spawn(async move { run(&ctx, &turns, Some(&agent), true).await });
    while rig.ctx.waiting.lock().unwrap().is_empty() {
        assert!(!task.is_finished());
        sleep(Duration::from_millis(10)).await;
    }
    assert!(browser_control(&rig.ctx, "stale", Input::Take).await.is_err());
    browser_control(&rig.ctx, "fixture", Input::Take).await.unwrap();
    assert!(!task.is_finished());
    browser_control(&rig.ctx, "fixture", Input::Resume).await.unwrap();
    task.await.unwrap();
    assert!(rig.turns.snapshot()[2]["content"].as_str().unwrap().contains("discarded"));
    assert_eq!(rig.turns.snapshot()[2]["decided"], "taken_over");
    let mut s = rig.ctx.browser.lock().await;
    assert!(s.tab.is_some());
    let profile = s.tab.as_ref().unwrap().profile.path().to_owned();
    s.run(&Action::Close, 8000).await.unwrap();
    assert!(s.tab.is_none());
    sleep(Duration::from_millis(400)).await;
    assert!(!profile.exists(), "browser recreated the temporary profile");
    server.abort();
}
