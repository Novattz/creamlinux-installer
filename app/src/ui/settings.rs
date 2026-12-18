//! The Settings modal and the first run page.

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, IntoElement, SharedString, div, prelude::*, px,
};
use piece_native::{
    ActiveTheme, Button, Chip, Color, ControlSize, IconName, Modal, ModalSize, SegmentItem,
    SegmentedControl, Spinner, Switch, Variant, h_flex, theme, v_flex,
};

use std::path::Path;

use super::{AppUpdate, Shell};
use crate::{brand, settings::IconStyle};

const PAD_X: f32 = 32.;

pub fn modal(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let line = cx.theme().colors.border;
    let divider = || div().h_px().bg(line);
    let entity = cx.entity().downgrade();
    Modal::new("settings")
        .open(shell.settings_open)
        .size(ModalSize::Lg)
        .title("Settings")
        .on_close(move |_, cx| {
            let _ = entity.update(cx, |this, cx| this.close_settings(cx));
        })
        .child(libraries(shell, cx))
        .child(divider())
        .child(appearance(shell, cx))
        .child(divider())
        .child(reporting(shell, cx))
        .child(divider())
        .child(storage(shell, cx))
        .child(divider())
        .child(app_settings(shell, cx))
}

fn section(title: &'static str, cx: &Context<Shell>) -> gpui::Div {
    v_flex().py(px(4.)).gap(px(12.)).child(
        div()
            .text_size(theme::TEXT_SM)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().muted())
            .child(title),
    )
}

/// A setting: what it is on the left, its control on the right.
fn row(
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &Context<Shell>,
) -> impl IntoElement {
    let muted = cx.theme().muted();
    h_flex()
        .gap(px(16.))
        .child(
            v_flex()
                .flex_1()
                .min_w(px(0.))
                .gap(px(2.))
                .child(title.into())
                .children(description.map(|text| {
                    div()
                        .text_size(theme::TEXT_SM)
                        .text_color(muted)
                        .child(text)
                })),
        )
        .child(div().flex_none().child(control))
}

fn libraries(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let custom = shell.settings.custom_libraries();
    let found: Vec<_> = shell
        .scan
        .as_ref()
        .map(|scan| scan.folders.clone())
        .unwrap_or_default();
    // The scan lists `steamapps` folders, a folder from the settings may be that or its parent.
    let same = |found: &Path, custom: &Path| found == custom || found.parent() == Some(custom);
    let mut body = section("Library folders", cx);
    for (ix, folder) in found.iter().enumerate() {
        let added = custom.iter().find(|c| same(folder, c)).cloned();
        let control =
            if let Some(folder) = added {
                Button::new(("remove-library", ix), "Remove")
                    .size(ControlSize::Sm)
                    .variant(Variant::Ghost)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.remove_library(&folder, cx)
                    }))
                    .into_any_element()
            } else {
                Chip::new(("steam-library", ix), "From Steam")
                    .size(ControlSize::Sm)
                    .variant(Variant::Faded)
                    .into_any_element()
            };
        let shown = match folder.file_name() {
            Some(name) if name == "steamapps" => folder.parent().unwrap_or(folder),
            _ => folder,
        };
        body = body.child(row(
            SharedString::from(shown.display().to_string()),
            None,
            control,
            cx,
        ));
    }
    // Added folders the scan didn't take, because they hold no Steam library.
    let missing = custom.iter().filter(|c| !found.iter().any(|f| same(f, c)));
    for (ix, folder) in missing.enumerate() {
        let folder_for_remove = folder.clone();
        body = body.child(row(
            SharedString::from(folder.display().to_string()),
            Some("No Steam library found in this folder.".into()),
            Button::new(("remove-missing-library", ix), "Remove")
                .size(ControlSize::Sm)
                .variant(Variant::Ghost)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.remove_library(&folder_for_remove, cx)
                })),
            cx,
        ));
    }
    body.child(
        h_flex().child(
            Button::new("add-library", "Add a folder")
                .size(ControlSize::Sm)
                .start_icon(IconName::Plus)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_library(cx))),
        ),
    )
}

fn appearance(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let entity = cx.entity().downgrade();
    let picker = SegmentedControl::new("icon-style")
        .size(ControlSize::Sm)
        .items(
            IconStyle::ALL
                .iter()
                .map(|style| SegmentItem::new(style.value(), style.label())),
        )
        .selected(shell.settings.icon_style.value())
        .on_change(move |value, _, cx| {
            let Some(style) = IconStyle::ALL
                .iter()
                .copied()
                .find(|s| s.value() == value.as_ref())
            else {
                return;
            };
            let _ = entity.update(cx, |this, cx| this.set_icon_style(style, cx));
        });
    section("Appearance", cx).child(row("Icons", None, picker, cx))
}

fn reporting(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let entity = cx.entity().downgrade();
    section("Community", cx).child(
        reporting_switch("reporting", shell.settings.reporting_opted_in).on_change(
            move |on, _, cx| {
                let on = *on;
                let _ = entity.update(cx, |this, cx| this.set_reporting(on, cx));
            },
        ),
    )
}

fn reporting_switch(id: &'static str, on: bool) -> Switch {
    Switch::new(id)
        .checked(on)
        .label("Share whether unlockers work")
        .description(
            "After an install you can say if it worked. That goes to api.shibe.fun with the game's id and a hash that can't be traced back to you, and everyone sees the counts before installing.",
        )
}

fn storage(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let size = match shell.cache_size {
        Some(bytes) => format!("{} on disk.", human_size(bytes)),
        None => "Counting...".to_string(),
    };
    section("Storage", cx).child(row(
        "Downloads and DLC lists",
        Some(
            format!(
                "Unlocker releases and cached DLC names. They're fetched again when needed. {size}"
            )
            .into(),
        ),
        Button::new("clear-cache", "Clear")
            .size(ControlSize::Sm)
            .disabled(shell.cache_size == Some(0) || !shell.jobs.is_empty())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_cache(cx))),
        cx,
    ))
}

fn app_settings(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    section(brand::NAME, cx)
        .child(version_row(shell, cx))
        .child(row(
            "Config folder",
            crate::paths::config_dir().map(|dir| dir.display().to_string().into()),
            Button::new("open-config", "Open")
                .size(ControlSize::Sm)
                .start_icon(IconName::Folder)
                .on_click(|_: &ClickEvent, _, cx| {
                    if let Some(dir) = crate::paths::config_dir() {
                        let _ = std::fs::create_dir_all(&dir);
                        cx.open_with_system(&dir);
                    }
                }),
            cx,
        ))
        .child(row(
            "Reset settings",
            Some("Forgets added folders and the reporting choice. Games aren't touched.".into()),
            Button::new(
                "reset-settings",
                if shell.reset_armed {
                    "Click again to reset"
                } else {
                    "Reset"
                },
            )
            .size(ControlSize::Sm)
            .color(if shell.reset_armed {
                Color::Danger
            } else {
                Color::Default
            })
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reset_settings(cx))),
            cx,
        ))
}

fn version_row(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let (description, control): (String, Option<AnyElement>) = match &shell.app_update {
        AppUpdate::Checking => ("Checking for updates".into(), None),
        AppUpdate::Current => ("Up to date".into(), None),
        AppUpdate::Available(release) => match crate::update::blocked() {
            Some(reason) => (format!("{} is out. {reason}.", release.version), None),
            None => (
                format!("{} is out", release.version),
                Some(
                    Button::new("app-update", format!("Update to {}", release.version))
                        .size(ControlSize::Sm)
                        .color(Color::Primary)
                        .start_icon(IconName::ArrowDown)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.install_app_update(cx)),
                        )
                        .into_any_element(),
                ),
            ),
        },
        AppUpdate::Installing(version) => (
            format!("Downloading {version}"),
            Some(Spinner::new().size(ControlSize::Sm).into_any_element()),
        ),
        AppUpdate::Ready(_) => (
            "Updated, restart to use the new version".into(),
            Some(
                Button::new("app-restart", "Restart")
                    .size(ControlSize::Sm)
                    .color(Color::Primary)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.restart_app(cx)))
                    .into_any_element(),
            ),
        ),
        AppUpdate::Failed(error) => (
            format!("The update failed: {error}"),
            Some(
                Button::new("app-update-retry", "Check again")
                    .size(ControlSize::Sm)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.app_update = AppUpdate::Checking;
                        this.check_app_update(cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        ),
    };
    row(
        format!("Version {}", crate::update::CURRENT),
        Some(description.into()),
        div().children(control),
        cx,
    )
}

fn human_size(bytes: u64) -> String {
    const MB: f64 = 1024. * 1024.;
    match bytes {
        0 => "Nothing".to_string(),
        b if (b as f64) < MB => format!("{} KB", b.div_ceil(1024)),
        b => format!("{:.0} MB", b as f64 / MB),
    }
}

/// Shown once, before the first scan is used. It says what the app does and asks about reporting.
pub fn first_run(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted();
    let entity = cx.entity().downgrade();
    let paragraph = |text: &'static str| div().text_color(muted).child(text);
    v_flex()
        .flex_1()
        .min_h(px(0.))
        .justify_center()
        .items_center()
        .px(px(PAD_X))
        .child(
            v_flex()
                .w(px(520.))
                .gap(px(16.))
                .child(
                    div()
                        .text_size(px(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Welcome to {}", brand::NAME)),
                )
                .child(paragraph(
                    "It installs DLC unlockers into your Steam games: CreamLinux for native Linux games, Smoke for games that run through Proton.",
                ))
                .child(paragraph(
                    "It doesn't download DLC content. An unlocker tells the game which DLCs to treat as owned, so their files have to be in the game already. For many games they are.",
                ))
                .child(paragraph(
                    "Unlockers break Steam's terms of service. Use them at your own risk, Steam can close accounts.",
                ))
                .child(div().pt(px(8.)).child(
                    reporting_switch("first-run-reporting", shell.settings.reporting_opted_in)
                        .on_change(move |on, _, cx| {
                            let on = *on;
                            let _ = entity.update(cx, |this, cx| {
                                this.settings.reporting_opted_in = on;
                                cx.notify();
                            });
                        }),
                ))
                .child(
                    h_flex().pt(px(8.)).child(
                        Button::new("first-run-done", "Get started")
                            .color(Color::Primary)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.finish_first_run(cx)
                            })),
                    ),
                ),
        )
        .into_any_element()
}
