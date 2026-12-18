//! Which DLL Smoke's hook mode stands in for in a Proton game, picked in the Unlocker section.
//! The install popover only says which one it'll use.

use creamlinux_core::{
    Game, Runtime, Store,
    manifest::ProxyChoice,
    unlocker::smoke::{self, Pick},
};
use gpui::{AnyElement, App, Context, IntoElement, SharedString, div, prelude::*, px};
use piece_native::{
    ActiveTheme, ControlSize, Select, SelectOption, Spinner, h_flex, theme, v_flex,
};

use super::{HookState, Shell};

const AUTO: &str = "auto";

#[derive(Clone)]
pub struct Picker {
    app_id: u32,
    state: State,
}

#[derive(Clone)]
enum State {
    Loading,
    Failed(SharedString),
    Ready(Ready),
}

#[derive(Clone)]
struct Ready {
    options: Vec<Opt>,
    selected: SharedString,
    /// The DLL the selection comes down to, Automatic's pick included.
    dll: SharedString,
    /// The launch option the selected DLL needs.
    launch: SharedString,
    /// The game ships the selected DLL, picking it replaces the game's copy.
    replaces: Option<SharedString>,
    /// The choice of the hook install that's already there.
    installed: Option<SharedString>,
    armed: bool,
}

#[derive(Clone)]
struct Opt {
    value: SharedString,
    label: SharedString,
    description: SharedString,
}

fn value_of(choice: &ProxyChoice) -> SharedString {
    match choice {
        ProxyChoice::Auto => AUTO.into(),
        ProxyChoice::Manual(dll) => dll.clone().into(),
    }
}

fn choice_of(value: &str) -> ProxyChoice {
    if value == AUTO {
        ProxyChoice::Auto
    } else {
        ProxyChoice::Manual(value.to_string())
    }
}

fn auto_description(pick: &Pick) -> String {
    match (pick.koaloader, pick.fallback) {
        (false, _) => format!("{}, the game imports it", pick.dll),
        (true, false) => format!("{} through Koaloader, the game imports it", pick.dll),
        (true, true) => format!(
            "{} through Koaloader. Nothing in the game imports it, so it may not load",
            pick.dll
        ),
    }
}

impl Picker {
    /// None for games hook mode in Proton doesn't apply to.
    pub fn of(shell: &Shell, game: &Game) -> Option<Self> {
        let Store::Steam { app_id } = game.store else {
            return None;
        };
        if game.runtime != Runtime::Proton {
            return None;
        }
        let state = match shell.hooks.get(&app_id) {
            None | Some(HookState::Loading) => State::Loading,
            Some(HookState::Failed(error)) => State::Failed(error.clone().into()),
            Some(HookState::Ready(info)) => {
                let plan = &info.plan;
                let choice = shell.proxy_pick(app_id);
                let dll = match &choice {
                    ProxyChoice::Auto => plan.auto.dll.clone(),
                    ProxyChoice::Manual(dll) => dll.clone(),
                };
                let mut options = vec![Opt {
                    value: AUTO.into(),
                    label: "Automatic".into(),
                    description: auto_description(&plan.auto).into(),
                }];
                options.extend(plan.choices.iter().map(|c| {
                    let way = if c.koaloader {
                        "Through Koaloader"
                    } else {
                        "Smoke itself"
                    };
                    let description = if c.shipped {
                        format!("{way}, replaces the game's own copy")
                    } else {
                        way.to_string()
                    };
                    Opt {
                        value: c.dll.into(),
                        label: c.dll.into(),
                        description: description.into(),
                    }
                }));
                State::Ready(Ready {
                    options,
                    selected: value_of(&choice),
                    dll: dll.clone().into(),
                    launch: smoke::wine_override_for(&dll).into(),
                    replaces: shell
                        .pick_is_shipped(app_id, &choice)
                        .then(|| dll.clone().into()),
                    installed: info
                        .installed
                        .as_ref()
                        .map(|hook| value_of(&hook.proxy_choice)),
                    armed: shell.replace_armed == Some(app_id),
                })
            }
        };
        Some(Self { app_id, state })
    }

    /// The picked DLL in a few words, for the install popover.
    pub fn summary(&self) -> Option<String> {
        let State::Ready(ready) = &self.state else {
            return None;
        };
        Some(format!("Uses {}", ready.dll))
    }

    /// A hook install is there and another DLL is picked.
    pub fn changed(&self) -> bool {
        match &self.state {
            State::Ready(ready) => ready
                .installed
                .as_ref()
                .is_some_and(|installed| *installed != ready.selected),
            _ => false,
        }
    }

    pub fn is_installed(&self) -> bool {
        matches!(&self.state, State::Ready(ready) if ready.installed.is_some())
    }

    /// `label` once the first click on replacing the game's own DLL asks for a second.
    pub fn button_label(&self, label: String) -> String {
        match &self.state {
            State::Ready(Ready {
                armed: true,
                replaces: Some(dll),
                ..
            }) => format!("Click again to replace {dll}"),
            _ => label,
        }
    }

    pub fn select(&self, cx: &mut Context<Shell>) -> AnyElement {
        let State::Ready(ready) = &self.state else {
            return self.waiting(cx);
        };
        let app_id = self.app_id;
        let shell = cx.entity().downgrade();
        let select = Select::new(("proxy-dll", app_id as usize))
            .size(ControlSize::Sm)
            .full_width(true)
            .options(
                ready
                    .options
                    .iter()
                    .map(|opt| SelectOption::new(opt.value.clone(), opt.label.clone())),
            )
            .selected(Some(ready.selected.clone()))
            .on_change(move |value, _, cx| {
                let _ = shell.update(cx, |this, cx| {
                    this.set_proxy_pick(app_id, choice_of(value), cx)
                });
            });
        v_flex()
            .gap(px(6.))
            .child(select)
            .child(details(ready, cx))
            .into_any_element()
    }

    fn waiting(&self, cx: &App) -> AnyElement {
        let muted = cx.theme().muted();
        match &self.state {
            State::Failed(error) => div()
                .text_size(theme::TEXT_SM)
                .text_color(muted)
                .child(format!("Can't pick a DLL by hand: {error}"))
                .into_any_element(),
            _ => h_flex()
                .gap(px(8.))
                .text_size(theme::TEXT_SM)
                .text_color(muted)
                .child(Spinner::new().size(ControlSize::Sm))
                .child("Looking at the game exe")
                .into_any_element(),
        }
    }
}

fn details(ready: &Ready, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    let (muted, code_bg) = (theme.muted(), theme.colors.content1);
    let about = ready
        .options
        .iter()
        .find(|opt| opt.value == ready.selected)
        .map(|opt| opt.description.clone());
    v_flex()
        .gap(px(6.))
        .text_size(theme::TEXT_SM)
        .children(about.map(|text| div().text_color(muted).child(text)))
        .children(ready.replaces.as_ref().map(|dll| {
            div().text_color(muted).child(format!(
                "The game has its own {dll}. It's kept as {dll}.creamlinux-orig and put back when Smoke is removed."
            ))
        }))
        // An install that stays as it is shows its launch option in the Unlocker section already.
        .when(ready.installed.as_ref() != Some(&ready.selected), |this| {
            this.child(
                div()
                    .px(px(9.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(code_bg)
                    .child(ready.launch.clone()),
            )
        })
}
