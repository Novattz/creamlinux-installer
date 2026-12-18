use gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, IntoElement, SharedString, Window, div,
    prelude::*, px,
};
use piece_native::{
    ActiveTheme, Button, Color, ControlSize, Icon, IconName, SegmentItem, SegmentedControl, Slider,
    Spinner, ToggleGroup, ToggleItem, h_flex, theme, v_flex,
};

use creamlinux_core::{Game, Runtime, Store};

use super::{Shell, cover_art, runtime_icon};

pub const DEFAULT_COVER_WIDTH: f32 = 168.;
const COVER_WIDTH_RANGE: (f32, f32) = (130., 240.);
const PAGE_PADDING: f32 = 32.;
const GAP_X: f32 = 20.;
const GAP_Y: f32 = 26.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StoreFilter {
    All,
    Steam,
    Epic,
}

impl StoreFilter {
    fn value(self) -> &'static str {
        match self {
            StoreFilter::All => "all",
            StoreFilter::Steam => "steam",
            StoreFilter::Epic => "epic",
        }
    }

    pub fn matches(self, game: &Game) -> bool {
        matches!(
            (self, &game.store),
            (StoreFilter::All, _)
                | (StoreFilter::Steam, Store::Steam { .. })
                | (StoreFilter::Epic, Store::Epic { .. })
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StatusFilter {
    Everything,
    Unlocked,
    Updates,
    Problems,
}

impl StatusFilter {
    fn value(self) -> &'static str {
        match self {
            StatusFilter::Everything => "everything",
            StatusFilter::Unlocked => "unlocked",
            StatusFilter::Updates => "updates",
            StatusFilter::Problems => "problems",
        }
    }

    pub fn matches(self, game: &Game, has_update: bool) -> bool {
        match self {
            StatusFilter::Everything => true,
            StatusFilter::Unlocked => game.is_unlocked(),
            StatusFilter::Updates => has_update,
            StatusFilter::Problems => game.conflict().is_some(),
        }
    }
}

pub fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let Some(scan) = &shell.scan else {
        return h_flex()
            .flex_1()
            .justify_center()
            .gap(px(10.))
            .text_color(cx.theme().muted())
            .child(Spinner::new())
            .child("Looking for games")
            .into_any_element();
    };

    let query = shell.query(cx);
    let (unlocked, rest): (Vec<&Game>, Vec<&Game>) = shell
        .ordered_games()
        .into_iter()
        .filter(|game| query.is_empty() || game.title.to_lowercase().contains(&query))
        .partition(|game| game.is_unlocked());
    let nothing = unlocked.is_empty() && rest.is_empty();

    // gpui's grid has no auto-fill, so the column count comes from the window width.
    let available = f32::from(window.viewport_size().width) - PAGE_PADDING * 2.;
    let columns = ((available + GAP_X) / (shell.cover_width + GAP_X))
        .floor()
        .max(1.);
    let cover_width = ((available - GAP_X * (columns - 1.)) / columns).floor();

    let mut body = v_flex()
        .id("library-scroll")
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .pb(px(22.));
    if nothing {
        body = body.child(
            div()
                .py(px(60.))
                .text_center()
                .text_color(cx.theme().muted())
                .child("Nothing matches."),
        );
    }
    let rest_title = if unlocked.is_empty() {
        "Games"
    } else {
        "Not unlocked yet"
    };
    for (title, games) in [("Unlocked", unlocked), (rest_title, rest)] {
        if games.is_empty() {
            continue;
        }
        body = body.child(section_title(title, games.len(), cx)).child(
            h_flex()
                .flex_wrap()
                .items_start()
                .gap_x(px(GAP_X))
                .gap_y(px(GAP_Y))
                .px(px(PAGE_PADDING))
                .pt(px(6.))
                .pb(px(22.))
                .children(
                    games
                        .into_iter()
                        .map(|game| cover(shell, game, cover_width, cx))
                        .collect::<Vec<_>>(),
                ),
        );
    }

    v_flex()
        .flex_1()
        .min_h(px(0.))
        .child(head(shell, scan, cx))
        .child(body)
        .into_any_element()
}

fn head(shell: &Shell, scan: &crate::library::Scan, cx: &mut Context<Shell>) -> impl IntoElement {
    let theme = cx.theme();
    let games = &scan.games;
    let count = |filter: StoreFilter| games.iter().filter(|g| filter.matches(g)).count();
    let unlocked = games.iter().filter(|g| g.is_unlocked()).count();
    let problems = games.iter().filter(|g| g.conflict().is_some()).count();
    let updates = games
        .iter()
        .filter(|g| shell.update_for(g).is_some())
        .count();
    let has_epic = count(StoreFilter::Epic) > 0;
    let entity = cx.entity().downgrade();

    let store = has_epic.then(|| {
        let entity = entity.clone();
        SegmentedControl::new("store")
            .size(ControlSize::Sm)
            .items([
                SegmentItem::new("all", format!("All {}", games.len())),
                SegmentItem::new("steam", format!("Steam {}", count(StoreFilter::Steam))),
                SegmentItem::new("epic", format!("Epic {}", count(StoreFilter::Epic))),
            ])
            .selected(shell.store.value())
            .on_change(move |value, _, cx| {
                let store = match value.as_ref() {
                    "steam" => StoreFilter::Steam,
                    "epic" => StoreFilter::Epic,
                    _ => StoreFilter::All,
                };
                let _ = entity.update(cx, |this, cx| {
                    this.store = store;
                    cx.notify();
                });
            })
    });

    let mut statuses = vec![
        ToggleItem::new("everything", "Everything"),
        ToggleItem::new("unlocked", format!("Unlocked {unlocked}")),
    ];
    if updates > 0 || shell.status == StatusFilter::Updates {
        statuses.push(ToggleItem::new("updates", format!("Updates {updates}")));
    }
    if problems > 0 || shell.status == StatusFilter::Problems {
        statuses.push(ToggleItem::new("problems", format!("Problems {problems}")));
    }
    let status_entity = entity.clone();
    let status = ToggleGroup::new("status")
        .size(ControlSize::Sm)
        .exclusive(true)
        .items(statuses)
        .pressed([shell.status.value()])
        .on_change(move |pressed, _, cx| {
            let status = match pressed.first().map(SharedString::as_ref) {
                Some("unlocked") => StatusFilter::Unlocked,
                Some("updates") => StatusFilter::Updates,
                Some("problems") => StatusFilter::Problems,
                _ => StatusFilter::Everything,
            };
            let _ = status_entity.update(cx, |this, cx| {
                this.status = status;
                cx.notify();
            });
        });

    let update_all = (shell.status == StatusFilter::Updates && updates > 0).then(|| {
        let queued = shell.update_queue.len();
        let label = if queued > 0 {
            format!("Updating, {queued} waiting")
        } else {
            format!("Update all ({updates})")
        };
        Button::new("update-all", label)
            .size(ControlSize::Sm)
            .color(Color::Primary)
            .start_icon(IconName::ArrowUp)
            .disabled(queued > 0)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.update_all(cx)))
    });

    let size = Slider::new("cover-size")
        .size(ControlSize::Sm)
        .range(COVER_WIDTH_RANGE.0, COVER_WIDTH_RANGE.1)
        .value(shell.cover_width)
        .on_change(move |value, _, cx| {
            let _ = entity.update(cx, |this, cx| {
                this.cover_width = *value;
                cx.notify();
            });
        });

    let folders = match scan.folders.len() {
        1 => "1 folder".to_string(),
        n => format!("{n} folders"),
    };
    v_flex()
        .flex_none()
        .px(px(PAGE_PADDING))
        .pt(px(22.))
        .pb(px(14.))
        .gap(px(14.))
        .child(
            h_flex()
                .items_baseline()
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Library"),
                )
                .child(
                    div()
                        .text_color(theme.muted())
                        .child(format!("{} games in {folders}", games.len())),
                ),
        )
        .child(
            h_flex()
                .gap(px(14.))
                .children(store)
                .child(status)
                .children(update_all)
                .child(div().flex_1())
                .child(
                    Icon::new(IconName::Grid)
                        .size(px(14.))
                        .color(theme.subtle()),
                )
                .child(div().w(px(120.)).child(size)),
        )
}

fn section_title(title: &'static str, count: usize, cx: &Context<Shell>) -> impl IntoElement {
    h_flex()
        .items_baseline()
        .gap(px(10.))
        .px(px(PAGE_PADDING))
        .pt(px(10.))
        .pb(px(8.))
        .child(
            div()
                .text_size(theme::TEXT_LG)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            div()
                .text_color(cx.theme().muted())
                .child(count.to_string()),
        )
}

fn cover(
    shell: &Shell,
    game: &Game,
    width: f32,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let (status, status_color) = status_line(shell, game, cx);
    let art = cover_art(game, px(10.), cx);
    let store = game.store.clone();
    let theme = cx.theme();
    let group = SharedString::from(format!("cover-{}", game.path.display()));

    v_flex()
        .id(group.clone())
        .group(group.clone())
        .w(px(width))
        .gap(px(6.))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| this.open_game(store.clone(), cx)))
        .child(
            div()
                .p(px(3.))
                .rounded(px(13.))
                .border_2()
                .border_color(gpui::transparent_black())
                .group_hover(group, |style| style.border_color(theme.colors.default))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px((width - 10.) * 1.5))
                        .rounded(px(10.))
                        .bg(theme.colors.content2)
                        .child(art)
                        .child(
                            h_flex()
                                .absolute()
                                .top(px(8.))
                                .left(px(8.))
                                .h(px(22.))
                                .px(px(5.))
                                .rounded(px(6.))
                                .bg(gpui::black().opacity(0.7))
                                .child(runtime_icon(game).size(px(13.)).color(gpui::white())),
                        ),
                ),
        )
        .child(
            div()
                .px(px(5.))
                .font_weight(FontWeight::MEDIUM)
                .truncate()
                .child(game.title.clone()),
        )
        .child(
            div()
                .px(px(5.))
                .mt(px(-6.))
                .text_size(theme::TEXT_SM)
                .text_color(status_color)
                .truncate()
                .child(status),
        )
}

fn status_line(shell: &Shell, game: &Game, cx: &App) -> (String, gpui::Hsla) {
    let theme = cx.theme();
    if let Some(step) = shell.jobs.get(&game.store) {
        return (step.clone(), theme.colors.foreground);
    }
    if shell.errors.contains_key(&game.store) {
        return ("Didn't work, see the game page".into(), theme.colors.danger);
    }
    if let Some((unlocker, _)) = shell.update_for(game) {
        return (format!("{} update", unlocker.name()), theme.colors.warning);
    }
    if let Some(unlocker) = game.conflict() {
        return (
            format!("Leftover {} files", unlocker.name()),
            theme.colors.warning,
        );
    }
    if let Some(installed) = game.installed.first() {
        let text = match &installed.version {
            Some(version) => format!("{} {version}", installed.unlocker.name()),
            None => installed.unlocker.name().to_string(),
        };
        return (text, theme.colors.primary);
    }
    let text = match (&game.store, game.runtime) {
        (Store::Epic { .. }, _) => "Epic",
        (_, Runtime::Native) => "Native",
        (_, Runtime::Proton) => "Proton",
    };
    (text.to_string(), theme.muted())
}
