use creamlinux_core::{Game, Runtime, Store, Unlocker};
use gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, FontWeight, IntoElement, ObjectFit,
    SharedString, Window, div, img, linear_color_stop, linear_gradient, prelude::*, px,
    uniform_list,
};
use piece_native::{
    ActiveTheme, Button, Checkbox, Chip, Color, ControlSize, Icon, IconName, Input, Placement,
    Popover, SegmentItem, SegmentedControl, Spinner, Switch, Variant, h_flex, tabular_figures,
    theme, v_flex,
};

use super::{DlcList, Shell, cover_art, hook::Picker, runtime_icon};
use crate::{dlcs::SmokeOptions, jobs::Action};

const PAD_X: f32 = 28.;
/// Below this the DLC list and the details don't fit side by side and become tabs.
const TWO_COLUMNS_FROM: f32 = 780.;
const RAIL_WIDTH: f32 = 104.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Dlcs,
    Details,
}

pub fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let Some(game) = shell.selected_game() else {
        return div().into_any_element();
    };
    let list = match game.store {
        Store::Steam { app_id } => shell.dlcs.get(&app_id),
        Store::Epic { .. } => None,
    };
    let rail = if shell.rail_open { RAIL_WIDTH } else { 0. };
    let narrow = f32::from(window.viewport_size().width) - rail < TWO_COLUMNS_FROM;
    let no_dlc = matches!(game.store, Store::Epic { .. })
        || list
            .is_some_and(|list| !list.loading && list.entries.is_empty() && list.error.is_none());

    let theme = cx.theme();
    let line = theme.colors.border;
    let side_bg = theme.colors.content2.opacity(0.4);

    let body = if narrow {
        let entity = cx.entity().downgrade();
        let tabs = SegmentedControl::new("game-tabs")
            .size(ControlSize::Sm)
            .items([
                SegmentItem::new("dlcs", dlc_tab_label(list)),
                SegmentItem::new("details", "Details"),
            ])
            .selected(match shell.narrow_tab {
                Tab::Dlcs => "dlcs",
                Tab::Details => "details",
            })
            .on_change(move |value, _, cx| {
                let tab = if value.as_ref() == "details" {
                    Tab::Details
                } else {
                    Tab::Dlcs
                };
                let _ = entity.update(cx, |this, cx| {
                    this.narrow_tab = tab;
                    cx.notify();
                });
            });
        let pane = match shell.narrow_tab {
            Tab::Dlcs => dlc_pane(shell, game, list, false, cx),
            Tab::Details => side_scroll(shell, game, list, cx).into_any_element(),
        };
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .child(h_flex().px(px(PAD_X)).pb(px(10.)).child(tabs))
            .child(pane)
            .into_any_element()
    } else if no_dlc {
        // Nothing for a list column to show, so the details take the width instead.
        side_scroll(shell, game, list, cx)
            .border_t_1()
            .border_color(line)
            .into_any_element()
    } else {
        h_flex()
            .flex_1()
            .min_h(px(0.))
            .items_start()
            .border_t_1()
            .border_color(line)
            .child(
                v_flex()
                    .h_full()
                    .min_w(px(0.))
                    .flex_basis(px(0.))
                    .flex_grow(1.15)
                    .child(dlc_pane(shell, game, list, true, cx)),
            )
            .child(
                v_flex()
                    .h_full()
                    .min_w(px(340.))
                    .flex_basis(px(0.))
                    .flex_grow(1.)
                    .border_l_1()
                    .border_color(line)
                    .bg(side_bg)
                    .child(side_scroll(shell, game, list, cx)),
            )
            .into_any_element()
    };

    v_flex()
        .flex_1()
        .min_w(px(0.))
        .h_full()
        .child(header(shell, game, list, narrow, cx))
        .children(notes(shell, game, cx))
        .child(body)
        .into_any_element()
}

fn dlc_tab_label(list: Option<&DlcList>) -> String {
    match list {
        Some(list) if !list.entries.is_empty() => format!("DLCs {}", list.entries.len()),
        _ => "DLCs".to_string(),
    }
}

fn header(
    shell: &Shell,
    game: &Game,
    list: Option<&DlcList>,
    narrow: bool,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let actions = actions(shell, game, list, cx);
    // Next to the title the buttons would squeeze it to nothing, so they go under it.
    let (beside, below) = if narrow {
        (None, Some(div().pt(px(4.)).child(actions)))
    } else {
        (Some(actions), None)
    };
    let status = status_line(shell, game, list);
    let theme = cx.theme();
    let page_bg = theme.colors.content1;
    let muted = theme.muted();
    let ambient = game.art.hero_blur.as_ref().or(game.art.hero.as_ref());

    let mut tags = h_flex().gap(px(6.)).flex_wrap().text_color(muted).child(
        Chip::new(
            "runtime",
            match game.runtime {
                Runtime::Native => "Native",
                Runtime::Proton => "Proton",
            },
        )
        .size(ControlSize::Sm)
        .start_icon(runtime_icon(game)),
    );
    for (ix, installed) in game.installed.iter().enumerate() {
        let label = match &installed.version {
            Some(version) => format!("{} {version}", installed.unlocker.name()),
            None => installed.unlocker.name().to_string(),
        };
        let color = if game.conflict() == Some(installed.unlocker) {
            Color::Warning
        } else {
            Color::Primary
        };
        tags = tags.child(
            Chip::new(("installed", ix), label)
                .size(ControlSize::Sm)
                .variant(Variant::Faded)
                .color(color),
        );
    }
    tags = tags.child(div().pl(px(4.)).child(match &game.store {
        Store::Steam { app_id } => format!("App {app_id}"),
        Store::Epic { .. } => "Epic, through Heroic".to_string(),
    }));

    div()
        .relative()
        .flex_none()
        .overflow_hidden()
        .children(ambient.map(|path| {
            img(path.clone())
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .object_fit(ObjectFit::Cover)
                .opacity(0.4)
        }))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(page_bg.opacity(0.), 0.2),
                    linear_color_stop(page_bg, 1.),
                )),
        )
        .child(
            h_flex()
                .relative()
                .items_end()
                .gap(px(20.))
                .px(px(PAD_X))
                .pt(px(22.))
                .pb(px(18.))
                .child(
                    div()
                        .flex_none()
                        .w(px(92.))
                        .h(px(138.))
                        .rounded(px(8.))
                        .shadow_lg()
                        .child(cover_art(game, px(8.), cx)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(26.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(game.title.clone()),
                        )
                        .child(tags)
                        .child(div().text_color(muted).child(status))
                        .children(below),
                )
                .children(beside),
        )
}

/// The ways to unlock a game that has nothing installed, the recommended one first.
fn choices(game: &Game) -> Vec<Action> {
    match (&game.store, game.runtime) {
        (Store::Epic { .. }, _) => vec![Action::Install(Unlocker::ScreamApi)],
        (_, Runtime::Native) => vec![
            Action::Install(Unlocker::CreamLinux),
            Action::Install(Unlocker::Smoke),
            Action::InstallHook,
        ],
        (_, Runtime::Proton) => vec![Action::Install(Unlocker::Smoke), Action::InstallHook],
    }
}

fn choice_title(action: Action) -> &'static str {
    match action {
        Action::InstallHook => "Smoke, hook mode",
        other => other.unlocker().name(),
    }
}

/// Why `action` can't run right now, if it can't.
fn install_blocked(game: &Game, action: Action, list: Option<&DlcList>) -> Option<&'static str> {
    match action {
        Action::Install(Unlocker::CreamLinux) if list.is_none_or(|list| list.loading) => {
            Some("Waiting for the DLC list")
        }
        Action::Install(Unlocker::Smoke)
            if game.runtime == Runtime::Proton && game.api_files.is_empty() =>
        {
            Some("Nothing to replace")
        }
        Action::Install(Unlocker::ScreamApi | Unlocker::Koaloader) => {
            Some("ScreamAPI isn't available")
        }
        _ => None,
    }
}

/// The install button, with the other choices behind a caret next to it.
fn install_buttons(
    shell_state: &Shell,
    game: &Game,
    list: Option<&DlcList>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let mut choices = choices(game);
    let first = choices.remove(0);
    let blocked = install_blocked(game, first, list);
    let store = game.store.clone();
    let main = Button::new(
        "install",
        blocked.map_or_else(
            || format!("Install {}", first.unlocker().name()),
            str::to_string,
        ),
    )
    .color(Color::Primary)
    .start_icon(IconName::ArrowDown)
    .disabled(blocked.is_some())
    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.run(store.clone(), first, cx)));
    if choices.is_empty() {
        return main.into_any_element();
    }

    let others: Vec<(Action, Option<&'static str>, Option<String>)> = choices
        .into_iter()
        .map(|action| {
            (
                action,
                install_blocked(game, action, list),
                vote_text(shell_state, game, action.unlocker()),
            )
        })
        .collect();
    let (shell, store) = (cx.entity().downgrade(), game.store.clone());
    let picker = Picker::of(shell_state, game);
    // Quick picks only: the descriptions and the hook DLL choice live in the Which unlocker section.
    let more = Popover::new("install-more")
        .placement(Placement::BottomEnd)
        .trigger(
            Button::icon(
                "install-more-trigger",
                IconName::ChevronDown,
                "Other ways to install",
            )
            .color(Color::Primary)
            .variant(Variant::Solid),
        )
        .content(move |_, cx| {
            let theme = cx.theme();
            let (muted, line) = (theme.muted(), theme.colors.border);
            let mut column = v_flex().w(px(280.)).gap(px(10.));
            for (ix, (action, blocked, votes)) in others.iter().cloned().enumerate() {
                let (shell, store) = (shell.clone(), store.clone());
                let picker = picker.as_ref().filter(|_| action == Action::InstallHook);
                let label = blocked.map_or_else(|| "Install".to_string(), str::to_string);
                let label = match picker {
                    Some(picker) => picker.button_label(label),
                    None => label,
                };
                let detail = [picker.and_then(Picker::summary), votes]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", ");
                column = column.child(
                    h_flex()
                        .gap(px(12.))
                        .when(ix > 0, |this| {
                            this.pt(px(10.)).border_t_1().border_color(line)
                        })
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(choice_title(action)),
                                )
                                .when(!detail.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .text_size(theme::TEXT_SM)
                                            .text_color(muted)
                                            .child(detail),
                                    )
                                }),
                        )
                        .child(
                            div().flex_none().child(
                                Button::new(("install-other", ix), label)
                                    .size(ControlSize::Sm)
                                    .disabled(blocked.is_some())
                                    .on_click(move |_: &ClickEvent, _, cx| {
                                        let store = store.clone();
                                        let _ = shell
                                            .update(cx, |this, cx| this.run(store, action, cx));
                                    }),
                            ),
                        ),
                );
            }
            column
        });
    h_flex()
        .gap(px(2.))
        .child(main)
        .child(more)
        .into_any_element()
}

fn actions(
    shell: &Shell,
    game: &Game,
    list: Option<&DlcList>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    if let Some(step) = shell.jobs.get(&game.store) {
        return h_flex()
            .gap(px(10.))
            .child(Spinner::new().size(ControlSize::Sm))
            .child(step.clone())
            .into_any_element();
    }
    let store = game.store.clone();
    let mut row = h_flex().gap(px(8.));
    if game.is_unlocked() {
        if let Some((unlocker, latest)) = shell.update_for(game) {
            let store = store.clone();
            row = row.child(
                Button::new("update", format!("Update to {latest}"))
                    .color(Color::Primary)
                    .start_icon(IconName::ArrowUp)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.run(store.clone(), Action::Update(unlocker), cx)
                    })),
            );
        }
        for (ix, installed) in game.installed.iter().enumerate() {
            let unlocker = installed.unlocker;
            if !matches!(unlocker, Unlocker::CreamLinux | Unlocker::Smoke) {
                continue;
            }
            let store = store.clone();
            row = row.child(
                Button::new(("remove", ix), format!("Remove {}", unlocker.name()))
                    .start_icon(IconName::Trash)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.run(store.clone(), Action::Remove(unlocker), cx)
                    })),
            );
        }
        return row.into_any_element();
    }
    row.child(install_buttons(shell, game, list, cx))
        .into_any_element()
}

fn status_line(shell: &Shell, game: &Game, list: Option<&DlcList>) -> String {
    let base = base_status(game, list);
    match shell.update_for(game) {
        Some((_, latest)) => format!("{base} {latest} is out."),
        None => base,
    }
}

fn base_status(game: &Game, list: Option<&DlcList>) -> String {
    let counts = list
        .filter(|list| !list.loading || !list.entries.is_empty())
        .map(|list| {
            let on = list.entries.iter().filter(|e| e.enabled).count();
            (on, list.entries.len())
        });
    if let Some(installed) = game.installed.first() {
        return match counts {
            Some((on, total)) if total > 0 => format!(
                "{} is installed, {on} of {total} DLCs unlocked.",
                installed.unlocker.name()
            ),
            _ => format!("{} is installed.", installed.unlocker.name()),
        };
    }
    let build = match (&game.store, game.runtime) {
        (Store::Epic { .. }, _) => "Epic game",
        (_, Runtime::Native) => "Native Linux build",
        (_, Runtime::Proton) => "Runs through Proton",
    };
    match counts {
        Some((_, 0)) => format!("{build}. No DLC on Steam."),
        Some((_, 1)) => format!("{build}. 1 DLC on Steam."),
        Some((_, total)) => format!("{build}. {total} DLCs on Steam."),
        None => format!("{build}."),
    }
}

fn notes(shell: &Shell, game: &Game, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let theme = cx.theme();
    let (danger, warning, primary) = (
        theme.colors.danger,
        theme.colors.warning,
        theme.colors.primary,
    );
    let store = game.store.clone();
    let mut notes = Vec::new();

    if let Some((action, error)) = shell.errors.get(&store) {
        let action = *action;
        let (retry, dismiss) = (store.clone(), store.clone());
        notes.push(note(
            danger,
            IconName::Alert,
            format!(
                "{} {} didn't work: {error}",
                action.verb(),
                action.unlocker().name()
            ),
            vec![
                Button::new("retry", "Try again")
                    .size(ControlSize::Sm)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.run(retry.clone(), action, cx)
                    }))
                    .into_any_element(),
                Button::icon("dismiss-error", IconName::Close, "Dismiss")
                    .size(ControlSize::Sm)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.errors.remove(&dismiss);
                        cx.notify();
                    }))
                    .into_any_element(),
            ],
        ));
    }

    if let Some(unlocker) = game.conflict() {
        let text = match unlocker {
            Unlocker::CreamLinux => {
                "CreamLinux files are still here, but the game runs through Proton now, so they do nothing."
            }
            _ => {
                "Windows Smoke files are still here, but the game runs natively now, so they do nothing."
            }
        };
        let fix = store.clone();
        let busy = shell.jobs.contains_key(&store);
        notes.push(note(
            warning,
            IconName::Warning,
            text,
            vec![
                Button::new("fix-conflict", "Remove them")
                    .size(ControlSize::Sm)
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.run(fix.clone(), Action::Remove(unlocker), cx)
                    }))
                    .into_any_element(),
            ],
        ));
    }

    if !game.is_unlocked()
        && matches!(game.store, Store::Steam { .. })
        && game.runtime == Runtime::Proton
        && game.api_files.is_empty()
    {
        notes.push(note(
            warning,
            IconName::Warning,
            "No steam_api DLL in this game, so Smoke has nothing to replace. Hook mode may still work.",
            Vec::new(),
        ));
    }

    if matches!(game.store, Store::Epic { .. }) && !game.is_unlocked() {
        notes.push(note(
            warning,
            IconName::Warning,
            "GitHub took ScreamAPI down, so there's nowhere to download it from. Epic games can't be unlocked for now.",
            Vec::new(),
        ));
    }

    if let Some(launch) = shell.launch_notes.get(&store) {
        let done = store.clone();
        let mut buttons = Vec::new();
        if let Some(option) = &launch.option {
            buttons.push(copy_launch_button("copy-launch-note", option.clone()));
        }
        notes.push(note(
            primary,
            IconName::Info,
            launch.text.clone(),
            buttons
                .into_iter()
                .chain([Button::new("launch-done", "Done")
                    .size(ControlSize::Sm)
                    .variant(Variant::Ghost)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.launch_notes.remove(&done);
                        cx.notify();
                    }))
                    .into_any_element()])
                .collect(),
        ));
    }
    notes
}

/// A tinted line between the header and the columns, for things that need attention on this game.
fn note(
    color: gpui::Hsla,
    icon: IconName,
    text: impl Into<SharedString>,
    buttons: Vec<AnyElement>,
) -> AnyElement {
    div()
        .flex_none()
        .px(px(PAD_X))
        .pb(px(10.))
        .child(
            h_flex()
                .gap(px(10.))
                .pl(px(14.))
                .pr(px(8.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(color.opacity(0.1))
                .child(Icon::new(icon).size(px(16.)).color(color))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_color(color)
                        .child(text.into()),
                )
                .child(h_flex().flex_none().gap(px(6.)).children(buttons)),
        )
        .into_any_element()
}

fn copy_launch_button(id: &'static str, option: String) -> AnyElement {
    Button::new(id, "Copy")
        .size(ControlSize::Sm)
        .start_icon(IconName::Copy)
        .on_click(move |_: &ClickEvent, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(option.clone()));
            piece_native::toast(piece_native::Toast::success("Copied"), cx);
        })
        .into_any_element()
}

/// A + button with a small field for a DLC id, for DLCs Steam doesn't list.
fn add_dlc_button(shell: &Shell, busy: bool, cx: &mut Context<Shell>) -> AnyElement {
    if busy {
        return div().into_any_element();
    }
    let (input, entity) = (shell.dlc_add.clone(), cx.entity().downgrade());
    Popover::new("add-dlc")
        .placement(Placement::BottomEnd)
        .trigger(
            Button::icon("add-dlc-trigger", IconName::Plus, "Add a DLC by id")
                .size(ControlSize::Sm),
        )
        .content(move |_, cx| {
            let muted = cx.theme().muted();
            let entity = entity.clone();
            v_flex()
                .w(px(260.))
                .gap(px(8.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Add a DLC by id"),
                )
                .child(
                    div()
                        .text_size(theme::TEXT_SM)
                        .text_color(muted)
                        .child("For DLCs Steam doesn't list. The id is in the store link."),
                )
                .child(
                    h_flex()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&input).size(ControlSize::Sm)),
                        )
                        .child(
                            Button::new("add-dlc-submit", "Add")
                                .size(ControlSize::Sm)
                                .color(Color::Primary)
                                .on_click(move |_: &ClickEvent, _, cx| {
                                    let _ = entity.update(cx, |this, cx| this.submit_dlc_add(cx));
                                }),
                        ),
                )
        })
        .into_any_element()
}

fn dlc_pane(
    shell: &Shell,
    game: &Game,
    list: Option<&DlcList>,
    show_title: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let busy = shell.jobs.contains_key(&game.store);
    let add_button = list
        .filter(|list| !list.loading && matches!(game.store, Store::Steam { .. }))
        .map(|_| add_dlc_button(shell, busy, cx));
    let theme = cx.theme();
    let muted = theme.muted();
    let Store::Steam { app_id } = game.store else {
        return message(
            "Epic games have no DLC list here. ScreamAPI unlocks their DLC without one.",
            muted,
        )
        .into_any_element();
    };
    let Some(list) = list else {
        return div().into_any_element();
    };
    let total = list.entries.len();
    let on = list.entries.iter().filter(|e| e.enabled).count();
    let query = shell.dlc_search.read(cx).value().trim().to_lowercase();

    let count = if list.loading && total > 0 {
        format!("{total} so far")
    } else if total > 0 {
        format!("{on} of {total} on")
    } else {
        String::new()
    };
    let all_on = on == total;

    let head = h_flex()
        .flex_none()
        .min_h(px(54.))
        .px(px(PAD_X))
        .gap(px(10.))
        .when(show_title, |this| {
            this.child(
                div()
                    .text_size(theme::TEXT_LG)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("DLCs"),
            )
        })
        .child(
            div()
                .text_color(muted)
                .font_features(tabular_figures())
                .child(count),
        )
        .when(list.loading && total > 0, |this| {
            this.child(Spinner::new().size(ControlSize::Sm))
        })
        .child(div().flex_1())
        .when(total > 8, |this| {
            this.child(
                div().w(px(200.)).flex_shrink_1().min_w(px(110.)).child(
                    Input::new(&shell.dlc_search)
                        .size(ControlSize::Sm)
                        .start_icon(IconName::Search),
                ),
            )
        })
        .when(total > 0, |this| {
            this.child(
                Button::new(
                    "all-dlcs",
                    if all_on {
                        "Turn all off"
                    } else {
                        "Turn all on"
                    },
                )
                .variant(Variant::Ghost)
                .size(ControlSize::Sm)
                .disabled(busy)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_all_dlcs(app_id, !all_on, cx)
                })),
            )
        })
        .children(add_button);

    let body = if total == 0 {
        if list.loading {
            h_flex()
                .px(px(PAD_X))
                .py(px(8.))
                .gap(px(10.))
                .text_color(muted)
                .child(Spinner::new().size(ControlSize::Sm))
                .child("Asking Steam for the DLC list")
                .into_any_element()
        } else if let Some(error) = &list.error {
            v_flex()
                .px(px(PAD_X))
                .py(px(8.))
                .gap(px(10.))
                .items_start()
                .child(
                    div()
                        .text_color(muted)
                        .child(format!("Couldn't get the DLC list: {error}")),
                )
                .child(
                    Button::new("retry-dlcs", "Try again")
                        .size(ControlSize::Sm)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.retry_dlcs(cx))),
                )
                .into_any_element()
        } else {
            message(
                "Steam lists no DLC for this game. Add one by id if you know it.",
                muted,
            )
            .into_any_element()
        }
    } else {
        let shown = filtered(list, &query).len();
        let hover = theme.colors.content2;
        let query_for_rows = query.clone();
        let rows = uniform_list(
            "dlc-list",
            shown,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let Some(list) = this.dlcs.get(&app_id) else {
                    return Vec::new();
                };
                let muted = cx.theme().muted();
                filtered(list, &query_for_rows)[range]
                    .iter()
                    .map(|&ix| {
                        let entry = &list.entries[ix];
                        let id = entry.dlc.id;
                        h_flex()
                            .id(("dlc", id))
                            .w_full()
                            .h(px(36.))
                            .px(px(10.))
                            .gap(px(12.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(|style| style.bg(hover))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle_dlc(app_id, id, cx)),
                            )
                            // No handler on the box itself, the row's click toggles it.
                            .child(Checkbox::new(("dlc-check", id)).checked(entry.enabled))
                            .child(div().flex_1().truncate().child(entry.dlc.name.clone()))
                            .child(
                                div()
                                    .text_size(theme::TEXT_SM)
                                    .text_color(muted)
                                    .font_features(tabular_figures())
                                    .child(id.to_string()),
                            )
                    })
                    .collect()
            }),
        )
        .flex_1()
        .px(px(PAD_X - 10.))
        .pb(px(16.));
        let hint = (!game.is_unlocked()).then(|| {
            div()
                .px(px(PAD_X))
                .pb(px(8.))
                .text_size(theme::TEXT_SM)
                .text_color(muted)
                .child(
                    "Pick what to unlock. It's saved into the unlocker's config when you install.",
                )
        });
        let empty = (shown == 0).then(|| message("No DLC matches that search.", muted));
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .children(hint)
            .children(empty)
            .child(rows)
            .into_any_element()
    };

    v_flex()
        .size_full()
        .min_h(px(0.))
        .child(head)
        .child(body)
        .into_any_element()
}

fn filtered(list: &DlcList, query: &str) -> Vec<usize> {
    list.entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            query.is_empty()
                || e.dlc.name.to_lowercase().contains(query)
                || e.dlc.id.to_string().contains(query)
        })
        .map(|(ix, _)| ix)
        .collect()
}

fn message(text: &'static str, color: gpui::Hsla) -> impl IntoElement {
    div().px(px(PAD_X)).py(px(8.)).text_color(color).child(text)
}

fn side_scroll(
    shell: &Shell,
    game: &Game,
    list: Option<&DlcList>,
    cx: &mut Context<Shell>,
) -> gpui::Stateful<gpui::Div> {
    v_flex()
        .id("game-side")
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .overflow_y_scroll()
        .px(px(PAD_X))
        .pb(px(16.))
        .child(unlocker_section(shell, game, list, cx))
        .child(files_section(game, cx))
}

fn section(title: &'static str, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    v_flex()
        .py(px(16.))
        .gap(px(10.))
        .border_b_1()
        .border_color(theme.colors.border)
        .child(
            div()
                .text_size(theme::TEXT_SM)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted())
                .child(title),
        )
}

fn unlocker_section(
    shell: &Shell,
    game: &Game,
    list: Option<&DlcList>,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let smoke_options = list
        .filter(|_| crate::dlcs::Saved::of(game) == crate::dlcs::Saved::Smoke)
        .and_then(|list| list.smoke);
    let smoke_switches = smoke_options.map(|options| smoke_switches(game, options, cx));
    let theme = cx.theme();
    let (muted, code_bg, line) = (theme.muted(), theme.colors.content1, theme.colors.border);
    if game.installed.is_empty() {
        let mut body = section("Which unlocker", cx);
        let busy = shell.jobs.contains_key(&game.store);
        for (ix, action) in choices(game).into_iter().enumerate() {
            let alternative = ix > 0;
            let store = game.store.clone();
            let unlocker = action.unlocker();
            let blocked = install_blocked(game, action, list);
            let picker = Picker::of(shell, game).filter(|_| action == Action::InstallHook);
            let label = format!("Install {} instead", choice_title(action));
            let label = match &picker {
                Some(picker) => picker.button_label(label),
                None => label,
            };
            let picker = picker.map(|picker| picker.select(cx));
            body = body.child(
                v_flex()
                    .gap(px(6.))
                    .when(alternative, |this| {
                        this.pt(px(12.)).border_t_1().border_color(line)
                    })
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(choice_title(action)),
                            )
                            .when(!alternative, |this| {
                                this.child(
                                    Chip::new("recommended", "Recommended")
                                        .size(ControlSize::Sm)
                                        .variant(Variant::Faded)
                                        .color(Color::Primary),
                                )
                            })
                            .child(div().flex_1())
                            .children(vote_text(shell, game, unlocker).map(|votes| {
                                div()
                                    .text_size(theme::TEXT_SM)
                                    .text_color(muted)
                                    .child(votes)
                            }))
                            .children(
                                shell
                                    .latest
                                    .get(&unlocker)
                                    .map(|v| div().text_color(muted).child(v.clone())),
                            ),
                    )
                    .child(
                        div()
                            .text_size(theme::TEXT_SM)
                            .text_color(muted)
                            .child(description(game.runtime, action)),
                    )
                    .children(picker)
                    .when(alternative, |this| {
                        this.child(
                            h_flex().child(
                                Button::new(("install-instead", ix), label)
                                    .size(ControlSize::Sm)
                                    .disabled(busy || blocked.is_some())
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.run(store.clone(), action, cx)
                                    })),
                            ),
                        )
                    }),
            );
        }
        return body;
    }

    let mut body = section("Unlocker", cx);
    for installed in &game.installed {
        body = body.child(
            h_flex()
                .gap(px(10.))
                .child(div().w(px(90.)).text_color(muted).child("Installed"))
                .child(match &installed.version {
                    Some(version) => format!("{} {version}", installed.unlocker.name()),
                    None => installed.unlocker.name().to_string(),
                }),
        );
    }
    if let Some(picker) = Picker::of(shell, game).filter(Picker::is_installed) {
        let busy = shell.jobs.contains_key(&game.store);
        let store = game.store.clone();
        let switch = picker.changed().then(|| {
            h_flex().child(
                Button::new("change-proxy", picker.button_label("Switch DLL".into()))
                    .size(ControlSize::Sm)
                    .color(Color::Primary)
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.run(store.clone(), Action::ChangeProxy, cx)
                    })),
            )
        });
        body = body.child(
            h_flex()
                .gap(px(10.))
                .items_start()
                .child(
                    div()
                        .w(px(90.))
                        .pt(px(4.))
                        .text_color(muted)
                        .child("Hook DLL"),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(8.))
                        .child(picker.select(cx))
                        .children(switch),
                ),
        );
    }
    // CreamLinux in a Proton game is a leftover, its launch option would only break the game.
    let launch_option = game
        .installed
        .iter()
        .filter(|i| !(i.unlocker == Unlocker::CreamLinux && game.runtime == Runtime::Proton))
        .find_map(|i| i.launch_option.clone());
    if let Some(option) = launch_option {
        body = body
            .child(
                div()
                    .text_size(theme::TEXT_SM)
                    .text_color(muted)
                    .child("Launch option for Steam"),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .px(px(9.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(code_bg)
                            .text_size(theme::TEXT_SM)
                            .child(option.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .child(copy_launch_button("copy-launch", option)),
                    ),
            );
    }
    body.children(smoke_switches)
        .children(did_it_work(shell, game, cx))
}

/// What others reported for `unlocker` in this game, once fetched.
fn vote_text(shell: &Shell, game: &Game, unlocker: Unlocker) -> Option<String> {
    let Store::Steam { app_id } = game.store else {
        return None;
    };
    let name = creamlinux_core::votes::api_name(unlocker)?;
    let votes = shell
        .votes
        .get(&app_id)?
        .iter()
        .find(|v| v.unlocker == name)?;
    Some(format!("{} worked, {} didn't", votes.success, votes.fail))
}

/// Asks whether the installed unlocker works, with reporting on. Your last answer stays marked
/// and can be changed.
fn did_it_work(shell: &Shell, game: &Game, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let Store::Steam { app_id } = game.store else {
        return None;
    };
    if !shell.settings.reporting_opted_in || game.conflict().is_some() {
        return None;
    }
    let unlocker = game
        .installed
        .iter()
        .map(|installed| installed.unlocker)
        .find(|u| creamlinux_core::votes::api_name(*u).is_some())?;
    let own = crate::reports::own_vote(&shell.own_reports, app_id, unlocker);
    let sending = shell.reporting.is_some();
    let theme = cx.theme();
    let muted = theme.muted();
    let answer = |id: &'static str, label: &'static str, icon: IconName, worked: bool| {
        let game = game.clone();
        Button::new(id, label)
            .size(ControlSize::Sm)
            .start_icon(icon)
            .when(own == Some(worked), |button| {
                button.color(Color::Primary).variant(Variant::Faded)
            })
            .disabled(sending)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.report(&game, unlocker, worked, cx)
            }))
    };
    let question = match own {
        Some(_) => format!("Your report for {} is in. Changed?", unlocker.name()),
        None => format!("Did {} work in this game?", unlocker.name()),
    };
    let row = v_flex()
        .gap(px(6.))
        .child(
            div()
                .text_size(theme::TEXT_SM)
                .text_color(muted)
                .child(question),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .child(answer("report-worked", "It works", IconName::Check, true))
                .child(answer(
                    "report-failed",
                    "It doesn't",
                    IconName::Close,
                    false,
                )),
        );
    Some(row.into_any_element())
}

/// Smoke's two settings worth a switch. The DLC list covers which DLCs it unlocks.
fn smoke_switches(game: &Game, options: SmokeOptions, cx: &mut Context<Shell>) -> AnyElement {
    let Store::Steam { app_id } = game.store else {
        return div().into_any_element();
    };
    let entity = cx.entity().downgrade();
    let set = move |options: SmokeOptions, cx: &mut gpui::App| {
        let _ = entity.update(cx, |this, cx| this.set_smoke_options(app_id, options, cx));
    };
    let set_logging = set.clone();
    v_flex()
        .gap(px(10.))
        .pt(px(4.))
        .child(
            Switch::new("smoke-logging")
                .checked(options.logging)
                .label("Write a log")
                .description("smoke.log.jsonl next to Smoke. For when DLCs stay locked. Slows some games down.")
                .on_change(move |on, _, cx| {
                    set_logging(
                        SmokeOptions {
                            logging: *on,
                            ..options
                        },
                        cx,
                    )
                }),
        )
        .child(
            Switch::new("smoke-inventory")
                .checked(options.inventory)
                .label("Unlock inventory items")
                .description("Adds the game's item definitions to the Steam inventory.")
                .on_change(move |on, _, cx| {
                    set(
                        SmokeOptions {
                            inventory: *on,
                            ..options
                        },
                        cx,
                    )
                }),
        )
        .into_any_element()
}

fn description(runtime: Runtime, action: Action) -> &'static str {
    match (action, runtime) {
        (Action::InstallHook, Runtime::Proton) => {
            return "Leaves steam_api alone and loads Smoke next to the game exe, through Koaloader if needed. Try it when the game breaks with steam_api replaced. Needs a launch option in Steam.";
        }
        (Action::InstallHook, Runtime::Native) => {
            return "Leaves the game's files alone, a launch option in Steam loads Smoke. Keeps working after game updates.";
        }
        _ => {}
    }
    match (action.unlocker(), runtime) {
        (Unlocker::CreamLinux, _) => {
            "Native Linux unlocker. Needs a launch option in Steam, shown here after install."
        }
        (Unlocker::Smoke, Runtime::Native) => {
            "Replaces libsteam_api.so and keeps the original as a backup. No launch option needed."
        }
        (Unlocker::Smoke, Runtime::Proton) => {
            "Replaces the steam_api DLLs and keeps the originals as backups. Works with Proton."
        }
        (Unlocker::ScreamApi | Unlocker::Koaloader, _) => {
            "Replaces the EOS SDK DLL. Simple, works for most Epic games. Koaloader is there for games that check that file."
        }
    }
}

fn files_section(game: &Game, cx: &mut Context<Shell>) -> impl IntoElement {
    let theme = cx.theme();
    let muted = theme.muted();
    let title = if game.is_unlocked() {
        "Files"
    } else {
        "Location"
    };
    let path = game.path.clone();
    section(title, cx)
        .child(
            div()
                .text_size(theme::TEXT_SM)
                .text_color(muted)
                .child(SharedString::from(game.path.display().to_string())),
        )
        .children(game.api_files.iter().map(|file| {
            div()
                .text_size(theme::TEXT_SM)
                .text_color(muted)
                .child(SharedString::from(file.display().to_string()))
        }))
        .child(
            h_flex().child(
                Button::new("open-folder", "Open folder")
                    .size(ControlSize::Sm)
                    .start_icon(IconName::Folder)
                    .on_click(move |_: &ClickEvent, _, cx| cx.open_with_system(&path)),
            ),
        )
}
