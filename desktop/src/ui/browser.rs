//! The live page is local to the current run. The first click only takes control.
use super::{shell::*, *};
use std::cell::Cell;

fn position(size: (f32, f32), point: (f32, f32), frame: &V) -> Option<(f32, f32)> {
    let (width, height) = (frame["width"].as_f64()? as f32, frame["height"].as_f64()? as f32);
    let scale = (size.0 / width).min(size.1 / height);
    let x = (point.0 - size.0 / 2.) / (scale * width) + 0.5;
    let y = (point.1 - size.1 / 2.) / (scale * height) + 0.5;
    ((0.0..1.).contains(&x) && (0.0..1.).contains(&y)).then_some((x, y))
}

/// Draw on top of the fitted page, without moving the computer's pointer.
fn pointer(bounds: Bounds<Pixels>, frame: &V, cursor: &V, w: &mut Window) {
    let (Some(x), Some(y), Some(width), Some(height)) =
        (cursor["x"].as_f64(), cursor["y"].as_f64(), frame["width"].as_f64(), frame["height"].as_f64())
    else {
        return;
    };
    if width <= 0. || height <= 0. {
        return;
    }
    let scale = (length(bounds.size.width) / width as f32).min(length(bounds.size.height) / height as f32);
    let tip = bounds.center() + point(px((x - width / 2.) as f32 * scale), px((y - height / 2.) as f32 * scale));
    w.paint_quad(
        fill(Bounds::new(tip - point(px(12.), px(12.)), size(px(24.), px(24.))), rgba(0x359dff66))
            .corner_radii(px(12.)),
    );
    for (k, color) in [(1.2, 0x102235), (1., 0x68caff)] {
        let mut path = PathBuilder::fill();
        path.move_to(tip);
        for (dx, dy) in [(4., 19.), (8., 13.), (13., 21.), (17., 19.), (12., 11.), (20., 10.)] {
            path.line_to(tip + point(px(dx * k), px(dy * k)));
        }
        path.close();
        if let Ok(path) = path.build() {
            w.paint_path(path, rgb(color));
        }
    }
}

impl Desktop {
    pub(super) fn sync_browser(&mut self, w: &mut Window, cx: &mut Cx) {
        let b = &self.s.chat.browser;
        let key = (self.s.chat.id.clone(), b.id.clone(), b.expanded);
        if self.s.panel != Panel::Browser || self.s.page != Page::Chat || !self.s.chat.streaming || b.id.is_empty() {
            self.browser_clock = None;
            self.browser_source = None;
            self.browser_image = None;
        } else if self.browser_source.as_ref() != Some(&key)
            && let Some(host) = &self.host
        {
            let rx = host.browser_frames(&key.0, &key.1, key.2);
            self.browser_source = Some(key.clone());
            self.browser_image = None;
            self.browser_clock = Some(cx.spawn_in(w, async move |this, cx| {
                while let Ok(result) = rx.recv().await {
                    if this
                        .update_in(cx, |ui, _, cx| {
                            if ui.browser_source.as_ref() != Some(&key) {
                                return;
                            }
                            let b = &mut ui.s.chat.browser;
                            match result {
                                Ok(f) => {
                                    if b.page == f.metadata && f.pixels.is_none() && b.frame_error.is_empty() {
                                        return;
                                    }
                                    b.frame_error.clear();
                                    b.page = f.metadata;
                                    if let Some(pixels) = f.pixels {
                                        ui.browser_image =
                                            Some(Arc::new(RenderImage::new([::image::Frame::new(pixels)])));
                                    }
                                }
                                Err(e) => {
                                    b.frame_error = e.to_string();
                                    ui.browser_image = None;
                                }
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
    }

    pub(super) fn browser_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Cx) -> bool {
        if !self.browser_focus.is_focused(w)
            || self.s.panel != Panel::Browser
            || !self.s.chat.browser.manual
            || self.s.modal.is_some()
        {
            return false;
        }
        let k = &e.keystroke;
        if k.modifiers.control || k.modifiers.platform || k.modifiers.alt {
            return false;
        }
        cx.stop_propagation();
        let key = match k.key.as_str() {
            "enter" => "Enter",
            "backspace" => "Backspace",
            "left" => "ArrowLeft",
            "right" => "ArrowRight",
            "tab" => "Tab",
            "escape" => "Escape",
            _ => {
                if let Some(t) = &k.key_char {
                    self.s.browser_input(json!({"action":"text","text":t}));
                    self.sync(w, cx);
                }
                return true;
            }
        };
        self.s.browser_input(json!({"action":"key","key":key}));
        self.sync(w, cx);
        true
    }

    pub(super) fn browser_panel(&self, header: Div, cx: &Cx) -> (Div, Div) {
        let b = &self.s.chat.browser;
        let header = header
            .child(label("Browser", 14., FG))
            .child(div().flex_1())
            .when(!b.id.is_empty(), |d| {
                d.child(
                    button(cx, if b.expanded { "Restore" } else { "Expand" }, |s| {
                        s.chat.browser.expanded = !s.chat.browser.expanded
                    })
                    .debug_selector(|| "browser-size".into()),
                )
            })
            .child(button(cx, "Hide", |s| s.show_panel(Panel::Browser)));
        if b.id.is_empty() {
            let body = col()
                .p(px(18.))
                .gap(px(12.))
                .child(icon("browser").size(px(30.)).text_color(rgb(ACCENT)))
                .child(label("Browse with the model", 16., FG))
                .child(label(
                    if self.s.chat.approval.id.is_empty() {
                        "Keep this panel open when you send your request."
                    } else {
                        "Waiting for approval to open the page."
                    },
                    14.,
                    SOFT,
                ))
                .child(label("Review each step, or click the page to take control.", 14., SOFT))
                .child(label("Chrome, Chromium or Edge opens a temporary profile.", 13., SOFT));
            return (header, body);
        }
        let frame = b.page["frame"].clone();
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let measured = bounds.clone();
        let viewport = frame.clone();
        let cursor = if b.manual { V::Null } else { b.page["pointer"].clone() };
        let current = &self.browser_image;
        let view = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(rgb(0x101113))
            .debug_selector(|| "browser-viewport".into())
            .track_focus(&self.browser_focus)
            .when_some((*current).clone(), |d, image| {
                d.child(img(image).absolute().inset_0().size_full().object_fit(ObjectFit::Contain))
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        measured.set(bounds);
                        pointer(bounds, &viewport, &cursor, w);
                    },
                )
                .absolute()
                .inset_0(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    ui.browser_focus.focus(w, cx);
                    if !ui.s.chat.browser.manual {
                        ui.s.browser_input(json!({"action":"take"}));
                    } else {
                        let r = bounds.get();
                        let p = e.position - r.origin;
                        if let Some((x, y)) =
                            position((length(r.size.width), length(r.size.height)), (length(p.x), length(p.y)), &frame)
                        {
                            ui.s.browser_input(json!({"action":"click","frame":frame,"x":x,"y":y}));
                        }
                    }
                    ui.sync(w, cx)
                }),
            )
            .on_scroll(cx.listener(|ui, e: &ScrollEvent, w, cx| {
                if ui.s.chat.browser.manual {
                    cx.stop_propagation();
                    let delta = -length(e.delta.pixel_delta(px(40.)).y) as i32;
                    ui.s.browser_input(json!({"action":"scroll","delta":delta}));
                    ui.sync(w, cx)
                }
            }));
        let pending = basalt_desktop::chat::held(&self.s.chat.turns);
        let browser_pending = pending.first().is_some_and(|p| p["kind"] == "browser");
        let mut bar = row().gap(px(4.)).flex_wrap();
        if b.manual {
            for (name, kind) in [
                ("Back", "back"),
                ("Forward", "forward"),
                ("Reload", "reload"),
                ("Duplicate tab", "new"),
                ("Close tab", "remove"),
                ("Toggle bookmark", "bookmark"),
            ] {
                bar = bar.child(button(cx, name, move |s| s.browser_input(json!({"action":kind}))));
            }
            for (i, t) in list(&b.page["tabs"]).iter().enumerate() {
                let id = text(&t["id"]).to_owned();
                let name = format!("{} {}", if t["id"] == b.page["active"] { "●" } else { "○" }, text(&t["title"]));
                bar = bar.child(action(cx, ("tab", i), control("", name), move |s| {
                    s.browser_input(json!({"action":"switch","id":id}))
                }));
            }
            for (i, url) in list(&b.page["bookmarks"]).iter().enumerate() {
                let name = text(url).split(['?', '#']).next().unwrap_or_default().chars().take(32).collect::<String>();
                bar = bar.child(action(cx, ("bookmark", i), control("", format!("★ {name}")), move |s| {
                    s.browser_input(json!({"action":"visit","index":i}))
                }));
            }
        }
        let keep = b.page["keep"] == true;
        let body = col()
            .flex_1()
            .min_h_0()
            .p(px(8.))
            .gap(px(8.))
            .child(label(text(&b.page["frame"]["url"]).to_owned(), 13., SOFT).truncate())
            .when(b.manual, |d| d.child(div().id("tab-bar").max_h(px(110.)).overflow_y_scroll().child(bar)))
            .child(view)
            .when(!b.frame_error.is_empty(), |d| d.child(label(b.frame_error.clone(), 13., SOFT)))
            .when(!b.status.is_empty(), |d| d.child(label(b.status.clone(), 13., SOFT)))
            .child(
                row()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(label(if b.manual { "You have control" } else { "Click the page to take control" }, 13., FG))
                    .child(button(cx, if keep { "Forget after reply" } else { "Keep for 5 min" }, move |s| {
                        s.browser_input(json!({"action":"keep","enabled":!keep}))
                    }))
                    .when(b.manual, |d| {
                        d.child(
                            button(cx, "Return control to model", |s| s.browser_input(json!({"action":"resume"})))
                                .debug_selector(|| "browser-resume".into()),
                        )
                    })
                    .when(!b.manual && b.expanded && !browser_pending && !self.s.chat.approval.id.is_empty(), |d| {
                        d.child(button(cx, "Review action", |s| s.chat.browser.expanded = false))
                    }),
            )
            .when(b.expanded && !b.manual && browser_pending, |d| d.child(self.approval(&pending, false, cx)));
        (header, body)
    }
}

#[cfg(test)]
#[core::prelude::v1::test]
fn browser_clicks_skip_letterboxing() {
    let frame = json!({"width":1000,"height":500});
    assert_eq!(position((400., 400.), (200., 200.), &frame), Some((0.5, 0.5)));
    assert_eq!(position((400., 400.), (200., 50.), &frame), None);
    assert_eq!(position((1200., 400.), (100., 200.), &frame), None);
}
