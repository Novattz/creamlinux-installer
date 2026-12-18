use gpui::{ClickEvent, Context, IntoElement, div, prelude::*, px};
use piece_native::{ActiveTheme, Button, ControlSize, IconName, h_flex, v_flex};

use super::{Shell, cover_art};

const COVER_WIDTH: f32 = 76.;

/// The game page's left column: every game in library order, so switching never needs the library.
pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let theme = cx.theme();
    let (page_bg, line, primary, warning) = (
        theme.colors.content1,
        theme.colors.border,
        theme.colors.primary,
        theme.colors.warning,
    );

    let tools = h_flex()
        .w(px(COVER_WIDTH))
        .flex_none()
        .justify_between()
        .child(
            Button::icon("rail-library", IconName::Grid, "Library (Esc)")
                .size(ControlSize::Sm)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_back(cx))),
        )
        .child(
            Button::icon("rail-hide", IconName::ChevronLeft, "Hide covers (Ctrl B)")
                .size(ControlSize::Sm)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.rail_open = false;
                    cx.notify();
                })),
        );

    let covers: Vec<_> = shell
        .ordered_games()
        .into_iter()
        .map(|game| {
            let selected = shell.selected.as_ref() == Some(&game.store);
            let store = game.store.clone();
            let pip = if game.conflict().is_some() {
                Some(warning)
            } else if game.is_unlocked() {
                Some(primary)
            } else {
                None
            };
            div()
                .id(gpui::SharedString::from(format!(
                    "rail-{}",
                    game.path.display()
                )))
                .relative()
                .flex_none()
                .w(px(COVER_WIDTH))
                .h(px(COVER_WIDTH * 1.5))
                .p(px(2.))
                .rounded(px(10.))
                .border_2()
                .border_color(if selected {
                    primary
                } else {
                    gpui::transparent_black()
                })
                .cursor_pointer()
                .opacity(if selected { 1. } else { 0.55 })
                .hover(|style| style.opacity(if selected { 1. } else { 0.9 }))
                .on_click(cx.listener(move |this, _, _, cx| this.open_game(store.clone(), cx)))
                .child(cover_art(game, px(7.), cx))
                .children(pip.map(|color| {
                    div()
                        .absolute()
                        .top(px(7.))
                        .right(px(7.))
                        .size(px(8.))
                        .rounded_full()
                        .bg(color)
                        .border_1()
                        .border_color(gpui::black().opacity(0.6))
                }))
        })
        .collect();

    v_flex()
        .id("rail")
        .flex_none()
        .w(px(COVER_WIDTH + 28.))
        .h_full()
        .px(px(14.))
        .pt(px(10.))
        .pb(px(20.))
        .gap(px(10.))
        .overflow_y_scroll()
        .track_scroll(&shell.rail_scroll)
        .bg(page_bg)
        .border_r_1()
        .border_color(line)
        .child(tools)
        .children(covers)
}
