//! A file on the screen while the model writes it.
use super::{Desktop, Page, V, frames, json, window_tests::window};
use gpui::{Entity, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size};
use std::time::Duration;

const PELICAN: &str = include_str!("../../../tools/fake-engine/src/pelican.svg");

struct Chat<'a> {
    view: Entity<Desktop>,
    win: &'a mut VisualTestContext,
    seq: u64,
}
impl<'a> Chat<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let (view, win) = window(cx, Page::Chat);
        win.simulate_resize(size(px(1280.), px(800.)));
        win.update(|w, app| {
            view.update(app, |ui, cx| {
                ui.s.chat.folder = json!({"id":"f","name":"work"});
                ui.s.chat.id = "abc".into();
                ui.s.chat.streaming = true;
                ui.s.chat.turns = vec![json!({"role":"user","content":"Write it."})];
                ui.sync(w, cx);
            })
        });
        let mut chat = Self { view, win, seq: 0 };
        chat.turns(1, vec![json!({"role":"assistant","content":""})]);
        chat
    }
    fn event(&mut self, mut data: V) {
        self.seq += 1;
        data["chat"] = json!("abc");
        data["seq"] = json!(self.seq);
        data["streaming"] = json!(true);
        self.win.update(|w, app| {
            self.view.update(app, |ui, cx| {
                ui.receive_packet(json!({"event":"agent:event","data":data}), w, cx);
                assert!(ui.frame_pending, "drawn with the next frame, not at once");
                // The GPUI test window has no display link.
                ui.present_stream(w, cx);
            })
        });
        self.win.run_until_parked();
    }
    fn turns(&mut self, from: usize, turns: Vec<V>) {
        self.event(json!({"type":"turns","from":from,"len":from + turns.len(),"turns":turns}));
    }
    fn write(&mut self, piece: V) {
        self.event(json!({"type":"writing","turn":1,"writing":[1],"calls":[piece]}));
    }
    fn advance(&mut self, ms: u64) {
        self.win.background_executor.advance_clock(Duration::from_millis(ms));
        self.win.run_until_parked();
    }
    fn read<T>(&mut self, f: impl FnOnce(&Desktop) -> T) -> T {
        self.win.update(|_, app| f(self.view.read(app)))
    }
    fn height(&mut self) -> f32 {
        self.win.debug_bounds("writing-text").map_or(0., |b| f32::from(b.size.height))
    }
}

#[gpui::test]
fn a_file_shows_after_a_moment_grows_to_its_limit_and_gives_way_to_its_call(cx: &mut TestAppContext) {
    let mut chat = Chat::new(cx);
    chat.write(json!({"i":0,"tool":"write","path":"src/a.rs","text":"fn main() {\n"}));
    chat.advance(200);
    assert!(!chat.read(|ui| ui.writes(false)), "a call that is over at once shows no file");
    chat.advance(100);
    assert!(chat.read(|ui| ui.writes(false)));
    assert!(chat.win.debug_bounds("writing").is_some());
    let one = chat.height();
    chat.write(json!({"i":0,"text":"    let x = 1;\n    let y = 2;\n"}));
    let three = chat.height();
    assert_eq!(three - one, 2. * 19.5);
    chat.write(json!({"i":0,"text":"    call();\n".repeat(400)}));
    let most = chat.height();
    assert_eq!(most, 12. * 19.5);
    // the end stays in sight, until the reader scrolls up
    let end = |chat: &mut Chat| {
        chat.read(|ui| f32::from(ui.writing.scroll().max_offset().y + ui.writing.scroll().offset().y))
    };
    chat.write(json!({"i":0,"text":"}\n"}));
    assert_eq!((chat.height(), end(&mut chat)), (most, 0.));
    let at = chat.win.debug_bounds("writing-text").unwrap().center();
    chat.win.simulate_mouse_move(at, None, Default::default());
    let delta = ScrollDelta::Pixels(point(px(0.), px(190.)));
    chat.win.simulate_event(ScrollEvent { position: at, delta, ..Default::default() });
    chat.win.run_until_parked();
    let up = chat.read(|ui| ui.writing.scroll().offset());
    chat.write(json!({"i":0,"text":"// more\n// and more\n"}));
    assert_eq!(chat.read(|ui| ui.writing.scroll().offset()), up);
    assert!(end(&mut chat) > 190.);
    // the next file of the round follows at once, the first keeps its name and length
    chat.write(json!({"i":1,"tool":"edit","path":"src/b.rs","old":"one\ntwo\n","text":"1"}));
    assert!(chat.read(|ui| ui.writes(false)));
    assert_eq!(chat.height(), 3. * 19.5 + 20.);
    chat.turns(1, vec![json!({"role":"assistant","content":"","tool_calls":[{"id":"w","function":{"name":"write"}}]})]);
    assert!(!chat.read(|ui| ui.writes(false)));
}

/// A frame costs the same for a file of ten lines and of fifty thousand, and for one that is a single line.
#[gpui::test]
fn a_long_file_costs_no_more_to_draw_than_a_short_one(cx: &mut TestAppContext) {
    let mut chat = Chat::new(cx);
    chat.write(json!({"i":0,"tool":"write","path":"big.csv","text":"1,2,3\n".repeat(20)}));
    chat.advance(300);
    let cost = |chat: &mut Chat, text: String| {
        chat.write(json!({"i":0,"text":text}));
        frames::take();
        for _ in 0..20 {
            chat.write(json!({"i":0,"text":"4,5,6\n"}));
        }
        let (sync, frame, counts) = frames::take();
        println!("sync {:?}, frame {frame:?}, {counts:?}", sync / 20);
        (counts["labels"], counts["rows"])
    };
    let short = cost(&mut chat, String::new());
    let long = cost(&mut chat, "7,8,9\n".repeat(50_000));
    assert!(long.0 <= short.0 + 80 && long.1 <= short.1 + 80, "{short:?} {long:?}");
    let line = cost(&mut chat, "0123456789".repeat(100_000));
    assert!(line.0 <= short.0 + 80 && line.1 <= short.1 + 80, "{short:?} {line:?}");
}

#[gpui::test]
fn a_drawing_draws_itself_and_hostile_ones_stay_text(cx: &mut TestAppContext) {
    let mut chat = Chat::new(cx);
    chat.write(json!({"i":0,"tool":"write","path":"pelican.svg"}));
    let ink = |chat: &mut Chat| {
        chat.read(|ui| {
            let image = ui.writing.image()?;
            Some(image.as_bytes(0)?.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count())
        })
    };
    let mut seen = vec![];
    let chars: Vec<char> = PELICAN.chars().collect();
    for piece in chars.chunks(60) {
        chat.write(json!({"i":0,"text":piece.iter().collect::<String>()}));
        chat.advance(100);
        seen.extend(ink(&mut chat));
    }
    chat.advance(2000);
    seen.extend(ink(&mut chat));
    assert!(seen.len() > 20, "drawn {} times", seen.len());
    // the first shape fills the page, so every later drawing holds as much
    assert!(seen.iter().all(|n| *n == seen[0]) && seen[0] > 100_000, "{seen:?}");
    assert!(chat.win.debug_bounds("writing-picture").is_some());
    let height = chat.height();
    assert_eq!(height, 4. * 19.5);

    // small, and stands for a hundred million shapes
    let mut bomb = String::from("<svg viewBox='0 0 9 9'><g id='l0'><rect width='1' height='1'/></g>\n");
    for i in 1..9 {
        bomb += &format!("<g id='l{i}'>{}</g>\n", format!("<use href='#l{}'/>", i - 1).repeat(10));
    }
    chat.write(json!({"i":1,"tool":"write","path":"bomb.svg","text":bomb}));
    for _ in 0..30 {
        chat.write(json!({"i":1,"text":"<rect width='2' height='2'/>\n"}));
        chat.advance(1500);
    }
    assert_eq!(ink(&mut chat), None);
    assert_eq!(chat.height(), 12. * 19.5);
}
