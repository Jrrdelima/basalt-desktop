//! The message box: its field, its controls and menus, and what is docked above it.
use super::{shell::*, *};
use basalt_desktop::{asking::Mode, context_usage::Usage};

/// Send, or Stop while a reply runs; with something to send during a reply, Stop stands before Send.
fn composer_submit(cx: &Cx, salty: bool, ready: bool, streaming: bool) -> AnyElement {
    let id = if salty { "salty-submit" } else { "send" };
    if ready && streaming {
        let stop = submit_button(cx, if salty { "salty-stop" } else { "stop" }, salty, false, true);
        return row().flex_none().child(stop).child(submit_button(cx, id, salty, true, false)).into_any_element();
    }
    submit_button(cx, id, salty, ready, streaming)
}
fn submit_button(cx: &Cx, id: &'static str, salty: bool, ready: bool, streaming: bool) -> AnyElement {
    let (symbol, ink, fill) = if streaming {
        ("stop", 0xe9eaec, 0x1e1f23)
    } else if ready {
        ("up", 0x111111, ACCENT)
    } else {
        ("up", 0x84878e, 0x1e1f23)
    };
    let face = row()
        .size(px(32.))
        // Keep each composer’s original input bounds and button center.
        .m(px(if salty { -2. } else { 2. }))
        .flex_none()
        .justify_center()
        .rounded_full()
        .bg(rgb(fill))
        .child(icon(symbol).size(px(16.)).text_color(rgb(ink)))
        .measure(id, cx);
    if ready || streaming {
        action(cx, id, face, move |s| if streaming { s.stop(salty) } else { s.send(salty) }).into_any_element()
    } else {
        face.into_any_element()
    }
}

// Only the display text lives here. The engine's identifiers pass through unchanged.
fn effort_copy(id: &str) -> (String, &'static str) {
    let (name, description) = match id {
        "max" => ("Maximum", "Thinks as deeply as possible"),
        "xhigh" => ("Extra high", "Explores complex problems in depth"),
        "high" => ("High", "Takes time for harder questions"),
        "medium" => ("Medium", "Balances speed and depth"),
        "low" => ("Low", "Keeps reasoning brief"),
        "minimal" => ("Minimal", "Does a quick check"),
        "none" => ("Off", "Answers without a thinking step"),
        _ => {
            let words = id.replace(['_', '-'], " ");
            let mut chars = words.chars();
            let name = match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => "Custom".to_owned(),
            };
            return (name, "Uses the model’s own thinking level");
        }
    };
    (name.to_owned(), description)
}

/// A mode's icon, its name and what it means.
fn mode_copy(mode: Mode) -> (&'static str, &'static str, &'static str) {
    match mode {
        Mode::Ask => ("hand", "Ask for edits", "Edits and commands wait for your OK"),
        Mode::Plan => ("plan", "Plan", "Plans first, changes no files"),
        Mode::Auto => ("bolt", "Auto", "Edits and commands run, and git keeps every change"),
    }
}

fn composer_trigger(symbol: &'static str, title: &str) -> Div {
    composer_button(symbol, title, if title.is_empty() { 0x6c6f76 } else { SOFT })
}
fn composer_button(symbol: &'static str, title: &str, ink: u32) -> Div {
    let add = title.is_empty();
    row()
        .group("compose-trigger")
        .h(px(32.))
        .min_w(px(32.))
        .justify_center()
        .flex_none()
        .gap(px(6.))
        .px(px(if add { 8. } else { 10. }))
        .rounded(px(8.))
        .hover(|d| d.bg(rgb(0x1e1f23)))
        .child(
            icon(symbol)
                .size(px(16.))
                .text_color(rgb(ink))
                .group_hover("compose-trigger", |d| d.text_color(rgb(0xe9eaec))),
        )
        .when(!add, |d| {
            d.child(
                label(title.to_owned(), 13., ink)
                    .line_height(px(20.15))
                    .max_w(px(140.))
                    .truncate()
                    .group_hover("compose-trigger", |d| d.text_color(rgb(0xe9eaec))),
            )
        })
}
impl Desktop {
    /// The message box with what is docked above it: requests that wait for an answer, then the message that waits.
    pub(super) fn composer(&self, salty: bool, usage: Option<Usage>, pending: &[&V], cx: &Cx) -> Div {
        let s = &self.s;
        let c = s.conv(salty);
        let key = "message";
        let empty = c.turns.is_empty();
        let ready = (!s.field("salty").trim().is_empty() || !c.files.is_empty()) && pending.is_empty();
        col()
            .flex_none()
            .w_full()
            .max_w(px(760.))
            .px(px(if salty { 12. } else { 28. }))
            .pb(px(if salty { 12. } else { 22. }))
            .gap(px(8.))
            .children(if salty { None } else { self.jobs_strip(cx) })
            .when(!pending.is_empty(), |d| d.child(self.approval(pending, salty, cx)))
            .when(!salty, |d| d.children(self.asking_card(cx)))
            .children(self.queue_card(salty, !pending.is_empty(), cx))
            .when(salty, |d| {
                d.child(
                    col()
                        .bg(rgb(CARD))
                        .rounded(px(12.))
                        .px(px(8.))
                        .pl(px(14.))
                        .py(px(8.))
                        .measure("salty-composer", cx)
                        .when(!c.files.is_empty(), |d| d.child(attachments::draft(&c.files, true, cx)))
                        .child(
                            row()
                                .gap(px(8.))
                                .items_end()
                                .child(
                                    div()
                                        .measure("salty-input", cx)
                                        .min_w_0()
                                        .flex_1()
                                        .py(px(4.))
                                        .child(self.inputs["salty"].clone()),
                                )
                                .child(composer_submit(cx, true, ready, c.streaming)),
                        ),
                )
            })
            .when(!salty, |d| {
                let blocked = c.folder.is_null() || !pending.is_empty();
                let ready = !blocked
                    && c.reading_files == 0
                    && (!s.chat_model().is_empty() || s.model_coming())
                    && (!s.field(key).trim().is_empty() || !c.files.is_empty());
                let (mode, title, _) = mode_copy(c.mode);
                // beside a panel in a small window the controls take a second line
                let controls = row()
                    .gap(px(2.))
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .child(self.composer_menu("plus", composer_trigger("plus", ""), cx))
                    .when(empty && !c.streaming && !c.folder.is_null(), |d| {
                        d.child(self.composer_menu(
                            "project-menu",
                            composer_trigger("folder", text(&c.folder["name"])),
                            cx,
                        ))
                    })
                    .child(self.composer_menu("mode", composer_trigger(mode, title), cx))
                    .map(|d| {
                        use basalt_desktop::composer::Thinking;
                        match s.thinking() {
                            Thinking::Hidden => d,
                            Thinking::Switch { on } => d.child(self.thinking_toggle(on, cx)),
                            Thinking::Efforts { selected, .. } => {
                                let (name, _) = effort_copy(selected);
                                d.child(self.composer_menu("think", composer_trigger("bulb", &name), cx))
                            }
                        }
                    });
                d.when(c.folder.is_null() && !empty, |d| d.child(self.recent_folders(cx))).child(
                    col()
                        .relative()
                        .rounded(px(14.))
                        .bg(rgb(CARD))
                        .pt(px(12.))
                        .pl(px(16.))
                        .pr(px(10.))
                        .pb(px(8.))
                        .measure("chat-composer", cx)
                        .children(self.mention_list(cx))
                        .when(!c.streaming && usage.is_some_and(|u| u.nearly_full()), |d| {
                            d.child(label(
                                "Little room left for a reply. Start a new chat or raise the model’s context.",
                                13.,
                                0xd9a35a,
                            ))
                        })
                        .when(c.reading_files > 0, |d| {
                            d.child(label(format!("Reading {} remaining…", c.reading_files), 13., SOFT))
                        })
                        .when(!c.files.is_empty(), |d| d.child(attachments::draft(&c.files, false, cx)))
                        .child(
                            col()
                                .px(px(2.))
                                .py(px(2.))
                                .min_h(px(46.))
                                .max_h(px(206.5))
                                .measure("chat-input", cx)
                                .when(blocked, |d| {
                                    d.child(label(
                                        if s.field(key).is_empty() { s.message_hint() } else { s.field(key).into() },
                                        15.,
                                        0x84878e,
                                    ))
                                })
                                .when(!blocked, |d| d.child(self.inputs[key].clone())),
                        )
                        .child(
                            row()
                                .mt(px(4.))
                                .gap(px(8.))
                                .child(controls)
                                .when_some(usage, |d, usage| d.child(context_ring(usage, false)))
                                .child(composer_submit(cx, false, ready, c.streaming)),
                        ),
                )
            })
    }
    /// Thinking on or off, for a model without levels. Both faces are as wide, so nothing beside it moves.
    fn thinking_toggle(&self, on: bool, cx: &Cx) -> Stateful<Div> {
        let (symbol, ink, next, tip) = if on {
            ("bulb", SOFT, "off", "Turn thinking off")
        } else {
            ("bulb-off", 0x84878e, "on", "Turn thinking on")
        };
        let keyboard = self.sidebar_keys.keyboard;
        let button = action(cx, "think", composer_button(symbol, "Thinking", ink), move |s| {
            s.choose_composer("think", next);
            if keyboard {
                // the button keeps the focus, to be pressed again
                s.focus = None;
            }
        });
        sidebar::tab_stop(button, keyboard)
            .role(accesskit::Role::Button)
            .aria_label("Thinking")
            .aria_toggled(on.into())
            .debug_selector(|| "thinking-toggle".into())
            .tooltip(move |_, cx| cx.new(|_| Tip(tip.into())).into())
    }
    fn composer_menu(&self, mode: &'static str, trigger: Div, cx: &Cx) -> Div {
        let open = self.s.modal.as_deref() == Some(mode);
        div()
            .relative()
            .child(
                overlays::menu_trigger(
                    cx,
                    mode,
                    trigger.debug_selector(move || format!("menu-{mode}")),
                    open,
                    move |s| s.modal = Some(mode.to_owned()),
                )
                .when(mode == "mode" && !open, |d| {
                    d.tooltip(|_, cx| cx.new(|_| Tip("Shift+Tab switches the mode".into())).into())
                }),
            )
            .when(open, |d| {
                let content = self.composer_options(mode, cx);
                d.child(deferred(
                    div()
                        .absolute()
                        .bottom(px(40.))
                        .left_0()
                        .w(px(if mode == "plus" { self.plus_menu_width(cx) } else { 300. }))
                        .child(overlays::popover(content, cx).w_full().measure("composer-menu", cx)),
                ))
            })
    }
    fn composer_options(&self, mode: &str, cx: &Cx) -> Div {
        let s = &self.s;
        if mode == "plus" {
            let models = self.menu_models();
            let mut d = col().gap(px(2.));
            if models.len() > 1 {
                let room = self.plus_menu_width(cx) - PLUS_ROW_CHROME;
                let names = models.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
                d = d.child(scroll("chat-models").flex_initial().max_h(px(270.)).gap(px(2.)).children(
                    models.into_iter().enumerate().map(|(i, m)| {
                        let key = format!("pick-model-{i}");
                        let mark =
                            if s.chat_model() == m.id { icon("check").text_color(rgb(ACCENT)) } else { icon("cube") };
                        let cut = text_width(cx, &m.name, 14.) > room;
                        let full = SharedString::from(m.name.clone());
                        let name = div()
                            .id(SharedString::from(format!("{key}-name")))
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .child(ellipsized_apart(m.name, names.clone(), "Geist", 14., FG))
                            .when(cut, |d| d.tooltip(move |_, cx| cx.new(|_| Tip(full.clone())).into()))
                            .measure(format!("{key}-name"), cx);
                        let color = engine_view::status_color(m.status);
                        let hex = div()
                            .id(SharedString::from(format!("{key}-state")))
                            .flex()
                            .flex_none()
                            .size(px(17.))
                            .items_center()
                            .justify_center()
                            .child(if m.status == "Loading" {
                                steps::pulsing_hexagon(color, 10., 11.)
                            } else {
                                steps::status_hexagon(color).into_any_element()
                            })
                            .tooltip(move |_, cx| cx.new(|_| Tip(m.status.into())).into())
                            .measure(format!("{key}-state"), cx);
                        let id = m.id;
                        let face = plus_row(cx, &key, mark, name).child(hex);
                        action(cx, ("pick-model", i), face, move |s| s.pick_model(&id))
                    }),
                ));
                // the same rule as the sidebar menu's, between the models and the actions
                d = d.child(div().h(px(1.)).my(px(4.)).mx(px(2.)).bg(rgb(HOVER)).flex_none());
            }
            let text =
                |key: &str, title: &'static str| label(title, 14., FG).truncate().measure(format!("{key}-name"), cx);
            return d
                .child(action(
                    cx,
                    "attach",
                    plus_row(cx, "attach", icon("clip"), text("attach", "Attach files")),
                    |s| s.picker("attach"),
                ))
                .child(action(
                    cx,
                    "agent-settings",
                    plus_row(cx, "agent-settings", icon("sliders"), text("agent-settings", "Agent settings")),
                    State::agent_settings,
                ));
        }
        if mode == "project-menu" {
            return self.projects_menu(cx);
        }
        if mode == "think" {
            let basalt_desktop::composer::Thinking::Efforts { efforts, selected, default } = s.thinking() else {
                return col();
            };
            return col().gap(px(2.)).children(efforts.into_iter().enumerate().map(|(i, id)| {
                let choice = id.to_owned();
                let (mut name, description) = effort_copy(id);
                if id == default {
                    name.push_str(" (default)");
                }
                let face = overlays::menu_option("bulb", name, description, id == selected);
                action(cx, ("think-choice", i), face, move |s| s.choose_composer("think", &choice))
                    .debug_selector(move || format!("think-choice-{i}"))
            }));
        }
        let current = s.chat.mode;
        col().gap(px(2.)).children(Mode::ALL.into_iter().map(|mode| {
            let (symbol, title, hint) = mode_copy(mode);
            action(cx, mode.id(), overlays::menu_option(symbol, title, hint, mode == current), move |s| {
                s.choose_composer("mode", mode.id())
            })
        }))
    }
}
/// The "+" menu's row: one 17px icon column, the name, then whatever ends the row.
fn plus_row(cx: &Cx, key: &str, mark: Svg, name: impl IntoElement) -> Div {
    let mark = div().flex().flex_none().size(px(17.)).items_center().justify_center().child(mark);
    row()
        .gap(px(9.))
        .px(px(9.))
        .h(px(32.))
        .rounded(px(7.))
        .hover(|d| d.bg(rgb(HOVER)))
        .child(mark.measure(format!("{key}-icon"), cx))
        .child(name)
}
/// The "+" menu's narrowest width, and the widest it grows to for long model names.
const PLUS_MENU: (f32, f32) = (270., 340.);
/// Everything in the "+" menu's width but a model's name: popover and row insets, icon, gaps, the state's column.
const PLUS_ROW_CHROME: f32 = 6. * 2. + 9. * 2. + 17. + 9. + 9. + 17.;
fn text_width(cx: &Cx, value: &str, size: f32) -> f32 {
    let system = cx.text_system();
    let id = system.resolve_font(&font("Geist"));
    value.chars().filter_map(|c| system.advance(id, px(size), c).ok()).map(|a| f32::from(a.width)).sum()
}
pub(super) struct MenuModel {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) status: &'static str,
}
impl Desktop {
    /// The models the "+" menu offers, by display name; a name two models share shows their ids instead.
    pub(super) fn menu_models(&self) -> Vec<MenuModel> {
        let s = &self.s;
        let models = list(&s.frame["models"]).iter().filter(|m| !text(&m["id"]).is_empty()).collect::<Vec<_>>();
        let names = models.iter().map(|m| engine_view::display_name(s, text(&m["id"]), "")).collect::<Vec<_>>();
        models
            .iter()
            .zip(&names)
            .map(|(m, name)| {
                let id = text(&m["id"]).to_owned();
                let shared = names.iter().filter(|n| *n == name).count() > 1;
                MenuModel {
                    name: if shared { id.clone() } else { name.clone() },
                    id,
                    status: engine_view::model_status(m),
                }
            })
            .collect()
    }
    fn plus_menu_width(&self, cx: &Cx) -> f32 {
        let models = self.menu_models();
        if models.len() < 2 {
            return PLUS_MENU.0;
        }
        let widest = models.iter().map(|m| text_width(cx, &m.name, 14.)).fold(0., f32::max);
        (widest.ceil() + 1. + PLUS_ROW_CHROME).clamp(PLUS_MENU.0, PLUS_MENU.1)
    }
}

struct ContextTip(Usage);
impl Render for ContextTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        col()
            .w(px(285.))
            .gap(px(5.))
            .rounded_md()
            .p(px(12.))
            .bg(rgb(CARD))
            .border_1()
            .border_color(rgb(LINE))
            .child(label(self.0.description(), 14., FG))
            .child(label(self.0.detail(), 13., SOFT))
    }
}
fn context_ring(usage: Usage, salty: bool) -> impl IntoElement {
    let fraction = usage.fraction();
    let color = if fraction > 0.8 { 0xd9a35a } else { SOFT };
    let ring = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let arc = |portion: f64| {
                (0..=48)
                    .map(|i| {
                        let angle = std::f64::consts::TAU * portion * i as f64 / 48.;
                        bounds.center() + point(px(6. * angle.sin() as f32), px(-6. * angle.cos() as f32))
                    })
                    .collect::<Vec<_>>()
            };
            steps::stroke(window, &arc(1.), 1.6, rgb(0x3a3d42), true);
            if fraction > 0. {
                steps::stroke(window, &arc(fraction), 1.6, rgb(color), false)
            }
        },
    )
    .size(px(16.))
    .flex_none();
    row()
        .id(if salty { "salty-context" } else { "chat-context" })
        .gap(px(4.))
        .mr(px(8.))
        .child(ring)
        .child(label(format!("{:.0}%", (fraction * 100.).round()), 12., color))
        .tooltip(move |_, cx| cx.new(|_| ContextTip(usage)).into())
}

#[cfg(test)]
mod effort_tests {
    use super::effort_copy;

    #[test]
    fn thinking_levels_have_distinct_display_copy() {
        let mut descriptions = std::collections::HashSet::new();
        for (id, name) in [
            ("max", "Maximum"),
            ("xhigh", "Extra high"),
            ("high", "High"),
            ("medium", "Medium"),
            ("low", "Low"),
            ("minimal", "Minimal"),
            ("none", "Off"),
            ("deep_search", "Deep search"),
        ] {
            let (title, hint) = effort_copy(id);
            assert_eq!(title, name);
            assert!(!hint.is_empty() && descriptions.insert(hint));
        }
    }
}
