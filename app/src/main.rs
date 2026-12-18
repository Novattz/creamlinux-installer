mod brand;
mod desktop;
mod dlcs;
mod hooks;
mod jobs;
mod library;
mod logging;
mod paths;
mod reports;
mod settings;
mod ui;
mod update;

use gpui::{App, prelude::*, px, size};
use gpui_platform::application;
use piece_native::Assets;

fn main() {
    // gpui reports window and GPU failures through `log`, so without a logger they vanish.
    logging::init();
    std::thread::spawn(desktop::install);

    application().with_assets(Assets).run(|cx: &mut App| {
        piece_native::init(cx);
        ui::bind_keys(cx);
        let mut options = piece_native::window_options(brand::NAME, size(px(1280.), px(800.)), cx);
        options.app_id = Some(brand::APP_ID.into());
        let opening = cx.open_window(options, |window, cx| {
            cx.new(|cx| ui::Shell::new(window, cx))
        });
        // With no window the app would otherwise sit idle forever, so fail loudly instead.
        cx.spawn(async move |cx| {
            if let Err(error) = opening.await {
                log::error!("failed to open the window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
