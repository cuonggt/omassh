use super::{Action, Page, Shell};
use crate::{Cmd, Overlay, theme::*};
use gpui::{prelude::*, *};

fn label(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(color))
        .min_w_0()
        .truncate()
        .child(text.into())
}
fn section(name: &'static str, c: Colors) -> Div {
    label(name, c.muted)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(11.))
        .pl_2()
        .h(px(22.))
        .flex_none()
}

impl Shell {
    fn look_panel(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let highlight = self.theme_index();
        let mut themes = col()
            .id("theme-list")
            .flex_1()
            .min_h_0()
            .gap(px(2.))
            .overflow_y_scroll()
            .track_scroll(&self.picker);
        for (i, (id, p)) in self.preferences.themes.iter().enumerate() {
            let selected = highlight == i;
            let active = self.prefs.theme_name() == id;
            let name = match id.as_str() {
                "graphite" => "Graphite",
                "ink" => "Ink",
                "moss" => "Moss",
                "paper" => "Paper",
                "omarchy" => "Omarchy",
                _ => id,
            };
            let mut sample = row()
                .h(px(24.))
                .w(px(64.))
                .flex_none()
                .justify_center()
                .rounded(px(5.))
                .gap(px(3.))
                .bg(rgb(p.background))
                .border_1()
                .border_color(rgb(c.line));
            for color in [p.ansi[1], p.ansi[3], p.ansi[2], p.ui.blue, p.ansi[5]] {
                sample = sample.child(div().rounded(px(2.)).w(px(7.)).h(px(12.)).bg(rgb(color)));
            }
            themes = themes.child(
                self.button(
                    ("prefs-theme", i),
                    format!("Apply theme {id}"),
                    Cmd::Pref(Action::Apply(i)),
                    cx,
                )
                .h(px(35.))
                .px_2()
                .gap_2()
                .flex_none()
                .when(selected, |v| v.bg(rgb(c.selected)))
                .child(sample)
                .child(div().truncate().min_w_0().child(name.to_string()))
                .when(id == "omarchy", |d| {
                    d.child(label("Live", c.green).flex_none())
                })
                .child(spacer())
                .when(active, |d| {
                    d.child(icon(Icon::Check).text_color(rgb(c.blue)))
                }),
            );
        }
        let left = col()
            .h_full()
            .w(px(276.))
            .p_3()
            .border_r_1()
            .border_color(rgb(c.line))
            .child(section("THEMES", c))
            .child(themes)
            .child(
                self.button(
                    "copy-theme",
                    "Duplicate theme",
                    Cmd::Pref(Action::Duplicate),
                    cx,
                )
                .h(px(32.))
                .flex_none()
                .gap_2()
                .px_2()
                .text_color(rgb(c.blue))
                .child(icon(Icon::Plus))
                .child("Duplicate theme"),
            );
        let mut right = col()
            .h_full()
            .flex_1()
            .p_3()
            .gap_1()
            .bg(rgb(c.base))
            .child(section("WORKSPACE", c));
        for (name, on, cmd, symbol) in [
            (
                "Appearance",
                self.preferences.themes[self.theme_index()].1.light(),
                Cmd::Theme,
                Icon::Sun,
            ),
            ("Sidebar", self.prefs.sidebar, Cmd::Sidebar, Icon::Panel),
            (
                "Show addresses",
                self.prefs.show_addresses,
                Cmd::Addresses,
                Icon::Server,
            ),
        ] {
            let state = if cmd == Cmd::Theme {
                label(if on { "Light" } else { "Dark" }, c.blue)
            } else {
                row()
                    .w(px(29.))
                    .h(px(16.))
                    .rounded_full()
                    .px(px(2.))
                    .bg(rgb(if on { c.blue } else { c.line }))
                    .when(on, |v| v.justify_end())
                    .child(div().rounded_full().size(px(12.)).bg(rgb(if on {
                        c.base
                    } else {
                        c.muted
                    })))
            };
            right = right.child(
                self.button(name, name, cmd, cx)
                    .h(px(32.))
                    .gap_2()
                    .px_2()
                    .child(icon(symbol).text_color(rgb(c.muted)))
                    .child(name)
                    .child(spacer())
                    .child(state),
            );
        }
        right = right
            .child(
                row()
                    .h(px(32.))
                    .gap_2()
                    .px_2()
                    .child(icon(Icon::Term).text_color(rgb(c.muted)))
                    .child("Terminal font size")
                    .child(spacer())
                    .child(self.tool("smaller", "Smaller", Icon::Minus, Cmd::Size(-1), cx))
                    .child(format!("{} px", self.prefs.font))
                    .child(self.tool("larger", "Larger", Icon::Plus, Cmd::Size(1), cx)),
            )
            .child(div().h(px(1.)).bg(rgb(c.line)).my_1());
        for (name, icon_id, cmd) in [
            (
                "OpenSSH diagnostics",
                Icon::Term,
                Cmd::Show(Overlay::Diagnostics),
            ),
            (
                "Import Omassh database",
                Icon::Layers,
                Cmd::Show(Overlay::Import),
            ),
        ] {
            if cmd == Cmd::Show(Overlay::Import) && self.demo() {
                continue;
            }
            right = right.child(
                self.button(name, name, cmd, cx)
                    .h(px(33.))
                    .gap_2()
                    .px_2()
                    .child(icon(icon_id).text_color(rgb(c.muted)))
                    .child(name)
                    .child(spacer())
                    .when(cmd == Cmd::Show(Overlay::Diagnostics), |v| {
                        v.child(label(self.client_label(), c.muted))
                    })
                    .child(icon(Icon::Right).size(px(13.)).text_color(rgb(c.dim))),
            );
        }
        row().flex_1().min_h_0().child(left).child(right)
    }

    fn shortcuts_panel(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let prefs = &self.preferences;
        let recording = prefs.recording;
        let search = row()
            .px_3()
            .gap_2()
            .h(px(46.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(c.line))
            .child(
                icon(if recording.is_some() {
                    Icon::Palette
                } else {
                    Icon::Search
                })
                .text_color(rgb(c.blue)),
            );
        let search = if let Some(a) = recording {
            search
                .child(format!("Press a shortcut for {}", a.label()))
                .child(spacer())
                .child(
                    self.button(
                        "cancel-binding",
                        "Cancel recording",
                        Cmd::Pref(Action::Cancel),
                        cx,
                    )
                    .px_2()
                    .py_1()
                    .gap_2()
                    .child("Cancel")
                    .child(key("Esc", c)),
                )
        } else {
            search.child(self.query_field("Find a command or shortcut…", cx))
        };
        let mut list = col()
            .id("prefs-shortcuts")
            .track_scroll(&self.picker)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .gap(px(2.))
            .bg(rgb(c.base));
        let rows = self.shortcut_rows();
        if rows.is_empty() {
            list = list
                .items_center()
                .justify_center()
                .child(label("No matching commands", c.muted));
        }
        for (i, a) in rows.into_iter().enumerate() {
            let selected = recording.map_or(self.choice == i, |r| r == a);
            let hint = prefs.keys.hint(a);
            let button = self
                .button(
                    ("bind", a as usize),
                    format!("Change {}", a.label()),
                    Cmd::Pref(Action::Record(a)),
                    cx,
                )
                .h_full()
                .flex_1()
                .min_w_0()
                .px_2()
                .gap_3()
                .child(div().w(px(190.)).truncate().child(a.label()))
                .child(label(a.id(), c.dim))
                .child(spacer())
                .when(prefs.keys.terminal(a), |d| {
                    d.child(label("Terminal", c.muted))
                })
                .when(recording == Some(a), |d| {
                    d.child(label("Listening…", c.blue))
                })
                .when(recording != Some(a) && hint.is_empty(), |d| {
                    d.child(label("Assign", c.blue))
                })
                .when(recording != Some(a) && !hint.is_empty(), |d| {
                    d.child(key(hint.to_owned(), c))
                });
            list = list.child(
                row()
                    .h(px(34.))
                    .pr_1()
                    .rounded(px(5.))
                    .flex_none()
                    .when(selected, |d| d.bg(rgb(c.selected)))
                    .child(button)
                    .child(div().w(px(26.)).when(prefs.keys.custom(a), |d| {
                        d.child(self.tool(
                            ("reset-key", a as usize),
                            "Restore shortcut",
                            Icon::Refresh,
                            Cmd::Pref(Action::Restore(a)),
                            cx,
                        ))
                    })),
            );
        }
        col().flex_1().min_h_0().child(search).child(list)
    }

    pub fn settings(&self, cx: &mut Context<Self>) -> Div {
        let c = self.prefs.colors();
        let p = &self.preferences;
        let look = p.page == Page::Look;
        let mut header = row()
            .px_3()
            .h(px(50.))
            .flex_none()
            .gap_2()
            .border_b_1()
            .border_color(rgb(c.line))
            .child(icon(Icon::Settings).text_color(rgb(c.blue)))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .mr_4()
                    .child("Settings"),
            );
        for (page, title, ic) in [
            (Page::Look, "Look", Icon::Sun),
            (Page::Keys, "Shortcuts", Icon::Palette),
        ] {
            header = header.child(
                self.button(title, title, Cmd::Pref(Action::Page(page)), cx)
                    .gap_2()
                    .px_3()
                    .h(px(29.))
                    .text_color(rgb(c.muted))
                    .when(p.page == page, |d| {
                        d.bg(rgb(c.selected)).text_color(rgb(c.blue))
                    })
                    .child(icon(ic).size(px(14.)))
                    .child(title),
            );
        }
        header = header.child(spacer()).child(self.tool(
            "dismiss",
            "Close settings",
            Icon::Close,
            Cmd::Dismiss,
            cx,
        ));
        let file = if look {
            "Themes folder"
        } else {
            "Show keys.json"
        };
        let footer = row()
            .h(px(48.))
            .px_3()
            .gap_2()
            .flex_none()
            .border_t_1()
            .border_color(rgb(c.line))
            .child(
                self.button("reveal-pref", file, Cmd::Pref(Action::Reveal), cx)
                    .px_2()
                    .h(px(29.))
                    .gap_2()
                    .text_color(rgb(c.blue))
                    .child(icon(Icon::Folder))
                    .child(file),
            )
            .child(spacer())
            .when(look, |v| {
                v.child(label("↑ ↓  Preview", c.dim)).child(
                    self.button("reset", "Restore defaults", Cmd::Reset, cx)
                        .px_2()
                        .h(px(29.))
                        .child("Restore defaults"),
                )
            })
            .when(!look, |v| {
                v.child(label("↑ ↓  Select    ↵  Record    Esc  Cancel", c.dim))
            })
            .child(
                self.button("done", "Done", Cmd::Pref(Action::Done), cx)
                    .px_3()
                    .h(px(29.))
                    .bg(rgb(c.selected))
                    .text_color(rgb(c.blue))
                    .child(if p.preview.is_some() { "Apply" } else { "Done" }),
            );
        let warning = p
            .error
            .as_deref()
            .or(p.warning())
            .or(self.warning.as_deref());
        col()
            .w(px(666.))
            .h(px(if warning.is_some() { 438. } else { 410. }))
            .text_size(px(13.))
            .child(header)
            .child(if look {
                self.look_panel(cx)
            } else {
                self.shortcuts_panel(cx)
            })
            .when_some(warning, |d, msg| {
                d.child(
                    row()
                        .h(px(28.))
                        .flex_none()
                        .px_3()
                        .child(label(msg.to_owned(), c.amber)),
                )
            })
            .child(footer)
    }
}
