mod game;
mod hook;
mod library;
mod rail;
mod settings;

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use creamlinux_core::{
    Game, Runtime, Store, Unlocker,
    cream_ini::Entry,
    dlc::{self, Dlc},
    manifest::ProxyChoice,
    unlocker::cache::UnlockerCache,
    votes::Votes,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, FontWeight, IntoElement, KeyBinding,
    Render, ScrollHandle, Subscription, Window, actions, deferred, div, img, prelude::*, px,
};
use piece_native::{
    ActiveTheme, Button, ControlSize, Icon, IconName, Input, InputEvent, InputState, Kbd, Root,
    TitleBar, Variant, custom::Dismiss, h_flex, tabular_figures, theme, v_flex,
};

use crate::{
    brand,
    dlcs::{self, DlcEvent, SmokeOptions},
    hooks::HookInfo,
    jobs::{self, Action, Dlcs, HookOptions, JobEvent},
    library::Scan,
    reports::LocalReport,
};
pub use library::{StatusFilter, StoreFilter};

/// From this window width the title bar search sits in the exact middle of the window.
const CENTERED_SEARCH_FROM: f32 = 900.;

actions!(
    creamlinux,
    [
        FocusSearch,
        GoBack,
        ToggleRail,
        PreviousGame,
        NextGame,
        OpenSettings
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-k", FocusSearch, None),
        // Text fields bind escape and the arrows in their own context, which wins while focused.
        KeyBinding::new("escape", GoBack, None),
        KeyBinding::new("alt-left", GoBack, None),
        KeyBinding::new("ctrl-b", ToggleRail, None),
        KeyBinding::new("up", PreviousGame, None),
        KeyBinding::new("down", NextGame, None),
        KeyBinding::new("ctrl-s", OpenSettings, None),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Library,
    Game,
}

#[derive(Default)]
pub struct DlcList {
    pub entries: Vec<Entry>,
    /// Added by id, see [`Dlcs::added`].
    pub added: Vec<Dlc>,
    pub loading: bool,
    pub error: Option<String>,
    /// Read from Smoke's config when Smoke is installed.
    pub smoke: Option<SmokeOptions>,
    /// Bumped on each change, so only the last of a quick run of toggles gets written.
    saves: u64,
}

/// The app's own update, see `crate::update`.
#[derive(Clone)]
pub enum AppUpdate {
    Checking,
    /// Nothing newer, or the check failed. Failures only go to the log.
    Current,
    Available(crate::update::Release),
    Installing(String),
    /// Installed, takes effect on restart from this path.
    Ready(PathBuf),
    Failed(String),
}

pub enum HookState {
    Loading,
    Ready(Rc<HookInfo>),
    Failed(String),
}

impl DlcList {
    fn snapshot(&self) -> Dlcs {
        Dlcs {
            entries: self.entries.clone(),
            added: self.added.clone(),
        }
    }
}

pub struct Shell {
    focus: FocusHandle,
    search: Entity<InputState>,
    dlc_search: Entity<InputState>,
    dlc_add: Entity<InputState>,
    settings: crate::settings::Settings,
    settings_open: bool,
    /// Bytes of downloads and DLC lists, None while counting.
    cache_size: Option<u64>,
    /// Reset was clicked once, the next click resets.
    reset_armed: bool,
    /// None until the first scan finishes.
    scan: Option<Scan>,
    view: View,
    selected: Option<Store>,
    rail_open: bool,
    rail_scroll: ScrollHandle,
    dlcs: HashMap<u32, DlcList>,
    /// What hook mode would do in each Proton game, loaded when its page opens.
    hooks: HashMap<u32, HookState>,
    /// The hook mode DLL picked on a game's page. Missing means the installed or remembered one.
    proxy_picks: HashMap<u32, ProxyChoice>,
    /// Replacing the game's own DLL was clicked once in this game, the next click goes ahead.
    replace_armed: Option<u32>,
    /// Community votes per game, fetched when its page first opens.
    votes: HashMap<u32, Vec<Votes>>,
    /// The reports you sent, from reports.json.
    own_reports: Vec<LocalReport>,
    /// A report is on its way for this game.
    reporting: Option<u32>,
    /// Games waiting for "Update all", one runs at a time.
    update_queue: VecDeque<Store>,
    app_update: AppUpdate,
    agent: dlc::Agent,
    /// ~/.cache/creamlinux, None without a home folder.
    cache_root: Option<PathBuf>,
    /// The newest release of each unlocker, once known.
    latest: HashMap<Unlocker, String>,
    /// The current step of each running job.
    jobs: HashMap<Store, String>,
    errors: HashMap<Store, (Action, String)>,
    /// Games that just got CreamLinux and still need the launch option set in Steam.
    launch_notes: HashMap<Store, jobs::LaunchNote>,
    store: StoreFilter,
    status: StatusFilter,
    cover_width: f32,
    /// Which tab shows when the game page is too narrow for two columns.
    narrow_tab: game::Tab,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a game"));
        let dlc_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search DLCs"));
        let dlc_add = cx.new(|cx| InputState::new(window, cx).placeholder("DLC id"));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
                InputEvent::Change(_) => cx.notify(),
                InputEvent::Submit => {
                    if let Some(store) = this.search_hits(cx).first().map(|g| g.store.clone()) {
                        this.jump_to(store, window, cx);
                    }
                }
                _ => {}
            }),
            cx.subscribe_in(&dlc_search, window, |_, _, event, _, cx| {
                if let InputEvent::Change(_) = event {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&dlc_add, window, |this, _, event, _, cx| {
                if let InputEvent::Submit = event {
                    this.submit_dlc_add(cx);
                }
            }),
        ];
        let settings = crate::settings::load();
        piece_native::Theme::set_icon_variant(settings.icon_style.variant(), cx);
        let shell = Self {
            focus: cx.focus_handle(),
            search,
            dlc_search,
            dlc_add,
            settings,
            settings_open: false,
            cache_size: None,
            reset_armed: false,
            scan: None,
            view: View::Library,
            selected: None,
            rail_open: true,
            rail_scroll: ScrollHandle::new(),
            dlcs: HashMap::new(),
            hooks: HashMap::new(),
            proxy_picks: HashMap::new(),
            replace_armed: None,
            votes: HashMap::new(),
            own_reports: crate::reports::load_local(),
            reporting: None,
            update_queue: VecDeque::new(),
            app_update: AppUpdate::Checking,
            agent: dlc::agent(brand::NAME),
            cache_root: crate::paths::cache_dir(),
            latest: HashMap::new(),
            jobs: HashMap::new(),
            errors: HashMap::new(),
            launch_notes: HashMap::new(),
            store: StoreFilter::All,
            status: StatusFilter::Everything,
            cover_width: library::DEFAULT_COVER_WIDTH,
            narrow_tab: game::Tab::Dlcs,
            _subscriptions: subscriptions,
        };
        shell.rescan(cx);
        shell.refresh_unlockers(cx);
        shell.check_app_update(cx);
        shell
    }

    fn check_app_update(&self, cx: &mut Context<Self>) {
        let agent = self.agent.clone();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move { crate::update::check(&agent) })
                .await;
            let state = match found {
                Ok(Some(release)) => AppUpdate::Available(release),
                Ok(None) => AppUpdate::Current,
                Err(error) => {
                    log::warn!("can't check for app updates: {error:#}");
                    AppUpdate::Current
                }
            };
            this.update(cx, |this, cx| {
                this.app_update = state;
                cx.notify();
            })
        })
        .detach();
    }

    fn install_app_update(&mut self, cx: &mut Context<Self>) {
        let AppUpdate::Available(release) = self.app_update.clone() else {
            return;
        };
        if crate::update::blocked().is_some() {
            return;
        }
        self.app_update = AppUpdate::Installing(release.version.clone());
        cx.notify();
        let agent = self.agent.clone();
        cx.spawn(async move |this, cx| {
            let installed = cx
                .background_executor()
                .spawn(async move { crate::update::install(&agent, &release) })
                .await;
            this.update(cx, |this, cx| {
                this.app_update = match installed {
                    Ok(path) => AppUpdate::Ready(path),
                    Err(error) => {
                        log::warn!("app update failed: {error:#}");
                        AppUpdate::Failed(format!("{error:#}"))
                    }
                };
                cx.notify();
            })
        })
        .detach();
    }

    fn restart_app(&mut self, cx: &mut Context<Self>) {
        if let AppUpdate::Ready(path) = &self.app_update {
            cx.set_restart_path(path.clone());
            cx.restart();
        }
    }

    /// Fetches the newest releases. Offline, whatever is already downloaded counts as newest.
    fn refresh_unlockers(&self, cx: &mut Context<Self>) {
        let Some(root) = self.cache_root.clone() else {
            return;
        };
        let agent = self.agent.clone();
        cx.spawn(async move |this, cx| {
            let latest = cx
                .background_executor()
                .spawn(async move {
                    let cache = UnlockerCache::new(root);
                    [Unlocker::CreamLinux, Unlocker::Smoke]
                        .into_iter()
                        .filter_map(|unlocker| {
                            let version = cache.refresh(&agent, unlocker).or_else(|error| {
                                log::warn!("can't check {} releases: {error:#}", unlocker.name());
                                cache.latest(unlocker).ok_or(error)
                            });
                            version.ok().map(|version| (unlocker, version))
                        })
                        .collect::<HashMap<_, _>>()
                })
                .await;
            this.update(cx, |this, cx| {
                this.latest = latest;
                cx.notify();
            })
        })
        .detach();
    }

    /// An installed unlocker that has a newer release.
    fn update_for(&self, game: &Game) -> Option<(Unlocker, &str)> {
        game.installed.iter().find_map(|installed| {
            let latest = self.latest.get(&installed.unlocker)?;
            let current = installed.version.as_deref()?;
            (current != latest).then_some((installed.unlocker, latest.as_str()))
        })
    }

    fn run(&mut self, store: Store, action: Action, cx: &mut Context<Self>) {
        let mut hook = HookOptions::default();
        if let (Action::InstallHook | Action::ChangeProxy, Store::Steam { app_id }) =
            (action, &store)
        {
            let app_id = *app_id;
            hook.choice = self.proxy_pick(app_id);
            hook.replace_shipped = self.pick_is_shipped(app_id, &hook.choice);
            if hook.replace_shipped && self.replace_armed != Some(app_id) {
                self.replace_armed = Some(app_id);
                cx.notify();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(4)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.replace_armed == Some(app_id) {
                            this.replace_armed = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
                return;
            }
        }
        self.replace_armed = None;
        self.run_with(store, action, None, hook, cx);
    }

    /// `dlcs` overrides the list from the page, Undo uses it to put back what a remove took.
    fn run_with(
        &mut self,
        store: Store,
        action: Action,
        dlcs: Option<Dlcs>,
        hook: HookOptions,
        cx: &mut Context<Self>,
    ) {
        if self.jobs.contains_key(&store) {
            return;
        }
        let Some(game) = self
            .scan
            .as_ref()
            .and_then(|scan| scan.games.iter().find(|g| g.store == store))
            .cloned()
        else {
            return;
        };
        let Some(cache_root) = self.cache_root.clone() else {
            self.errors.insert(
                store,
                (action, "No home folder to keep downloads in".into()),
            );
            cx.notify();
            return;
        };
        let dlcs = dlcs.unwrap_or_else(|| match &game.store {
            Store::Steam { app_id } => self
                .dlcs
                .get(app_id)
                .map(DlcList::snapshot)
                .unwrap_or_default(),
            Store::Epic { .. } => Dlcs::default(),
        });
        let title = game.title.clone();
        let events = jobs::start(jobs::Request {
            game,
            action,
            dlcs,
            hook: hook.clone(),
            cache_root,
            agent: self.agent.clone(),
        });
        self.errors.remove(&store);
        self.launch_notes.remove(&store);
        self.jobs.insert(
            store.clone(),
            format!("{} {}", action.verb(), action.unlocker().name()),
        );
        cx.notify();

        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let applied = this.update(cx, |this, cx| {
                    match event {
                        JobEvent::Step(step) => {
                            this.jobs.insert(store.clone(), step);
                        }
                        JobEvent::Finished(result) => {
                            this.jobs.remove(&store);
                            this.finish(store.clone(), action, &hook, &title, result, cx);
                        }
                    }
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn finish(
        &mut self,
        store: Store,
        action: Action,
        hook: &HookOptions,
        title: &str,
        result: Result<Box<jobs::Done>, String>,
        cx: &mut Context<Self>,
    ) {
        let done = match result {
            Ok(done) => *done,
            Err(error) => {
                self.errors.insert(store, (action, error));
                return;
            }
        };
        if let Store::Steam { app_id } = store {
            if matches!(action, Action::InstallHook | Action::ChangeProxy) {
                self.settings.remember_proxy(app_id, &hook.choice);
                self.save_settings(cx);
            }
            // The files changed, so did what hook mode would do.
            self.hooks.remove(&app_id);
            self.proxy_picks.remove(&app_id);
        }
        if let Some(scan) = &mut self.scan
            && let Some(game) = scan.games.iter_mut().find(|g| g.store == store)
        {
            *game = done.game;
        }
        if let Some(note) = done.note {
            self.launch_notes.insert(store.clone(), note);
        }
        if matches!(
            action,
            Action::Install(Unlocker::Smoke) | Action::InstallHook
        ) && let Store::Steam { app_id } = store
            && let Some(list) = self.dlcs.get_mut(&app_id)
        {
            // A fresh install has no logging and does inject inventory items, Smoke's defaults.
            list.smoke.get_or_insert(SmokeOptions {
                logging: false,
                inventory: true,
            });
        }
        if let Action::Remove(unlocker) = action {
            let entity = cx.entity().downgrade();
            let mut toast =
                piece_native::Toast::new(format!("{} removed from {title}", unlocker.name()));
            if let Some(undo) = done.undo {
                toast = toast.action("Undo", move |_, cx| {
                    let (dlcs, hook) = (undo.dlcs.clone(), undo.hook.clone());
                    let store = store.clone();
                    let _ = entity.update(cx, |this, cx| {
                        this.run_with(store, undo.action, Some(dlcs), hook, cx)
                    });
                });
            }
            piece_native::toast(toast, cx);
        }
        self.load_hook(cx);
        if let Some(next) = self.update_queue.pop_front() {
            self.update_next(next, cx);
        }
    }

    /// Queues every game with an update, see [`Self::update_queue`].
    fn update_all(&mut self, cx: &mut Context<Self>) {
        let waiting: Vec<Store> = self
            .scan
            .iter()
            .flat_map(|scan| &scan.games)
            .filter(|game| self.update_for(game).is_some() && !self.jobs.contains_key(&game.store))
            .map(|game| game.store.clone())
            .collect();
        self.update_queue.extend(waiting);
        if let Some(next) = self.update_queue.pop_front() {
            self.update_next(next, cx);
        }
        cx.notify();
    }

    /// Starts one queued update. A game that no longer needs one is skipped.
    fn update_next(&mut self, store: Store, cx: &mut Context<Self>) {
        let unlocker = self
            .scan
            .as_ref()
            .and_then(|scan| scan.games.iter().find(|g| g.store == store))
            .and_then(|game| self.update_for(game))
            .map(|(unlocker, _)| unlocker);
        match unlocker {
            Some(unlocker) if !self.jobs.contains_key(&store) => {
                self.run(store, Action::Update(unlocker), cx)
            }
            _ => {
                if let Some(next) = self.update_queue.pop_front() {
                    self.update_next(next, cx);
                }
            }
        }
    }

    fn load_votes(&mut self, cx: &mut Context<Self>) {
        let Some(Store::Steam { app_id }) = self.selected_game().map(|g| g.store.clone()) else {
            return;
        };
        if self.votes.contains_key(&app_id) {
            return;
        }
        // Inserted at once so the page doesn't ask again while this is on its way.
        self.votes.insert(app_id, Vec::new());
        let found = crate::reports::fetch(self.agent.clone(), app_id);
        cx.spawn(async move |this, cx| {
            let Ok(found) = found.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.votes.insert(app_id, found);
                cx.notify();
            });
        })
        .detach();
    }

    fn report(&mut self, game: &Game, unlocker: Unlocker, worked: bool, cx: &mut Context<Self>) {
        let Store::Steam { app_id } = game.store else {
            return;
        };
        if !self.settings.reporting_opted_in || self.reporting.is_some() {
            return;
        }
        self.reporting = Some(app_id);
        cx.notify();
        let sent = crate::reports::send(
            self.agent.clone(),
            app_id,
            game.path.clone(),
            unlocker,
            worked,
        );
        cx.spawn(async move |this, cx| {
            let Ok(result) = sent.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.reporting = None;
                let text = match result {
                    Ok(reports) => {
                        this.own_reports = reports;
                        // Fetched again so the counts include this report.
                        this.votes.remove(&app_id);
                        this.load_votes(cx);
                        "Thanks, your report was sent".to_string()
                    }
                    Err(error) => format!("Couldn't send the report: {error}"),
                };
                piece_native::toast(piece_native::Toast::new(text), cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The DLL hook mode would use in this game: picked on the page, else what's installed, else
    /// what was picked last time.
    fn proxy_pick(&self, app_id: u32) -> ProxyChoice {
        if let Some(pick) = self.proxy_picks.get(&app_id) {
            return pick.clone();
        }
        if let Some(HookState::Ready(info)) = self.hooks.get(&app_id)
            && let Some(hook) = &info.installed
        {
            return hook.proxy_choice.clone();
        }
        self.settings.proxy_pref(app_id)
    }

    fn pick_is_shipped(&self, app_id: u32, choice: &ProxyChoice) -> bool {
        let (Some(HookState::Ready(info)), ProxyChoice::Manual(dll)) =
            (self.hooks.get(&app_id), choice)
        else {
            return false;
        };
        info.plan
            .choices
            .iter()
            .any(|c| c.shipped && c.dll == dll.as_str())
    }

    fn set_proxy_pick(&mut self, app_id: u32, choice: ProxyChoice, cx: &mut Context<Self>) {
        self.proxy_picks.insert(app_id, choice);
        self.replace_armed = None;
        cx.notify();
    }

    /// Works out the hook mode plan for the open game, if it's a Proton game with nothing
    /// installed or with Smoke.
    fn load_hook(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.selected_game() else {
            return;
        };
        let Store::Steam { app_id } = game.store else {
            return;
        };
        let wanted = game.runtime == Runtime::Proton
            && game
                .installed
                .iter()
                .all(|installed| installed.unlocker == Unlocker::Smoke);
        if !wanted
            || self.jobs.contains_key(&game.store)
            || matches!(
                self.hooks.get(&app_id),
                Some(HookState::Loading | HookState::Ready(_))
            )
        {
            return;
        }
        let results = crate::hooks::load(self.agent.clone(), game.clone());
        self.hooks.insert(app_id, HookState::Loading);
        cx.spawn(async move |this, cx| {
            let state = match results.recv().await {
                Ok(Ok(info)) => HookState::Ready(Rc::new(info)),
                Ok(Err(error)) => HookState::Failed(error),
                Err(_) => HookState::Failed("the plan stopped early".into()),
            };
            this.update(cx, |this, cx| {
                this.hooks.insert(app_id, state);
                cx.notify();
            })
        })
        .detach();
    }

    fn rescan(&self, cx: &mut Context<Self>) {
        let custom = self.settings.custom_libraries();
        cx.spawn(async move |this, cx| {
            let started = Instant::now();
            let scan = cx
                .background_executor()
                .spawn(async move { crate::library::scan(&custom) })
                .await;
            log::info!(
                "found {} games in {} folders in {:.1}s",
                scan.games.len(),
                scan.folders.len(),
                started.elapsed().as_secs_f32()
            );
            this.update(cx, |this, cx| {
                this.scan = Some(scan);
                cx.notify();
            })
        })
        .detach();
    }

    fn query(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_lowercase()
    }

    /// The library's order: the filters apply, the search doesn't. The rail and previous/next use it too.
    fn ordered_games(&self) -> Vec<&Game> {
        let Some(scan) = &self.scan else {
            return Vec::new();
        };
        let (mut unlocked, rest): (Vec<&Game>, Vec<&Game>) = scan
            .games
            .iter()
            .filter(|game| {
                self.store.matches(game)
                    && self.status.matches(game, self.update_for(game).is_some())
            })
            .partition(|game| game.is_unlocked());
        unlocked.extend(rest);
        unlocked
    }

    fn search_hits(&self, cx: &App) -> Vec<&Game> {
        let query = self.query(cx);
        if query.is_empty() {
            return Vec::new();
        }
        let Some(scan) = &self.scan else {
            return Vec::new();
        };
        scan.games
            .iter()
            .filter(|game| game.title.to_lowercase().contains(&query))
            .collect()
    }

    fn selected_game(&self) -> Option<&Game> {
        let selected = self.selected.as_ref()?;
        self.scan
            .as_ref()?
            .games
            .iter()
            .find(|game| &game.store == selected)
    }

    pub fn open_game(&mut self, store: Store, cx: &mut Context<Self>) {
        if self.selected.as_ref() != Some(&store) {
            self.dlc_search
                .update(cx, |search, cx| search.set_value("", cx));
            self.narrow_tab = game::Tab::Dlcs;
        }
        self.selected = Some(store.clone());
        self.view = View::Game;
        if let Some(ix) = self.ordered_games().iter().position(|g| g.store == store) {
            // The rail's first child is its tool row.
            self.rail_scroll.scroll_to_item(ix + 1);
        }
        self.load_dlcs(cx);
        self.load_hook(cx);
        self.load_votes(cx);
        cx.notify();
    }

    fn jump_to(&mut self, store: Store, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.set_value("", cx));
        window.focus(&self.focus, cx);
        self.open_game(store, cx);
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.view != View::Game {
            return;
        }
        let order = self.ordered_games();
        let Some(ix) = order
            .iter()
            .position(|g| Some(&g.store) == self.selected.as_ref())
        else {
            return;
        };
        let next = ix.checked_add_signed(delta).and_then(|ix| order.get(ix));
        if let Some(store) = next.map(|g| g.store.clone()) {
            self.open_game(store, cx);
        }
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            self.close_settings(cx);
        } else if self.view != View::Library {
            self.view = View::Library;
            cx.notify();
        }
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            return;
        }
        self.settings_open = true;
        self.reset_armed = false;
        self.measure_cache(cx);
        cx.notify();
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.reset_armed = false;
        cx.notify();
    }

    fn set_icon_style(&mut self, style: crate::settings::IconStyle, cx: &mut Context<Self>) {
        self.settings.icon_style = style;
        piece_native::Theme::set_icon_variant(style.variant(), cx);
        self.save_settings(cx);
        cx.notify();
    }

    fn save_settings(&self, cx: &mut Context<Self>) {
        if let Err(error) = crate::settings::save(&self.settings) {
            log::warn!("can't save the settings: {error:#}");
            piece_native::toast(
                piece_native::Toast::new(format!("Couldn't save the settings: {error:#}")),
                cx,
            );
        }
    }

    fn finish_first_run(&mut self, cx: &mut Context<Self>) {
        self.settings.show_disclaimer = false;
        self.settings.reporting_has_seen_prompt = true;
        self.save_settings(cx);
        cx.notify();
    }

    fn set_reporting(&mut self, on: bool, cx: &mut Context<Self>) {
        self.settings.reporting_opted_in = on;
        self.settings.reporting_has_seen_prompt = true;
        if !on {
            crate::settings::forget_reporting_id();
        }
        self.save_settings(cx);
        cx.notify();
    }

    /// Asks for a folder with the system's picker, then scans again with it.
    fn pick_library(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add library folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            // Stored as the library root, the folder holding steamapps, whichever one was picked.
            let root = cx
                .background_executor()
                .spawn(async move { creamlinux_core::steam::normalize_library(&path) })
                .await;
            let _ = this.update(cx, |this, cx| match root {
                Ok(root) => {
                    let root = root.display().to_string();
                    if !this.settings.custom_steam_paths.contains(&root) {
                        this.settings.custom_steam_paths.push(root);
                        this.save_settings(cx);
                        this.rescan(cx);
                    }
                }
                Err(error) => {
                    piece_native::toast(piece_native::Toast::new(format!("{error:#}")), cx);
                }
            });
        })
        .detach();
    }

    fn remove_library(&mut self, folder: &std::path::Path, cx: &mut Context<Self>) {
        let folder = folder.display().to_string();
        self.settings
            .custom_steam_paths
            .retain(|path| *path != folder);
        self.save_settings(cx);
        self.rescan(cx);
    }

    fn measure_cache(&mut self, cx: &mut Context<Self>) {
        self.cache_size = None;
        cx.spawn(async move |this, cx| {
            let size = cx
                .background_executor()
                .spawn(async { crate::settings::cache_size() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cache_size = Some(size);
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_cache(&mut self, cx: &mut Context<Self>) {
        if !self.jobs.is_empty() {
            return;
        }
        self.cache_size = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { crate::settings::clear_cache() })
                .await;
            let _ = this.update(cx, |this, cx| {
                let text = match result {
                    Ok(()) => "Cleared the downloads and DLC lists".to_string(),
                    Err(error) => format!("Couldn't clear everything: {error:#}"),
                };
                piece_native::toast(piece_native::Toast::new(text), cx);
                this.measure_cache(cx);
            });
        })
        .detach();
    }

    /// The first click arms it for a few seconds, the second resets.
    fn reset_settings(&mut self, cx: &mut Context<Self>) {
        if !self.reset_armed {
            self.reset_armed = true;
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = this.update(cx, |this, cx| {
                    this.reset_armed = false;
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        self.reset_armed = false;
        crate::settings::forget_reporting_id();
        // The first run page was seen already, it doesn't need to come back.
        self.settings = crate::settings::Settings::default();
        self.settings.show_disclaimer = false;
        piece_native::Theme::set_icon_variant(self.settings.icon_style.variant(), cx);
        self.save_settings(cx);
        self.rescan(cx);
        piece_native::toast(piece_native::Toast::new("Settings reset"), cx);
    }

    fn load_dlcs(&mut self, cx: &mut Context<Self>) {
        let Some(game) = self.selected_game() else {
            return;
        };
        let Store::Steam { app_id } = game.store else {
            return;
        };
        if self
            .dlcs
            .get(&app_id)
            .is_some_and(|list| list.loading || list.error.is_none())
        {
            return;
        }
        let request = dlcs::Request {
            app_id,
            game_dir: game.path.clone(),
            saved: dlcs::Saved::of(game),
            cache_dir: crate::paths::cache_dir(),
            agent: self.agent.clone(),
        };
        self.dlcs.insert(
            app_id,
            DlcList {
                loading: true,
                ..DlcList::default()
            },
        );
        let events = dlcs::load(request);
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let applied = this.update(cx, |this, cx| {
                    let list = this.dlcs.entry(app_id).or_default();
                    match event {
                        DlcEvent::Smoke { added, options } => {
                            list.added = added;
                            list.smoke = Some(options);
                        }
                        DlcEvent::Replace(entries) => list.entries = entries,
                        DlcEvent::Found(entry) => {
                            match list
                                .entries
                                .binary_search_by_key(&entry.dlc.id, |e| e.dlc.id)
                            {
                                Ok(ix) => list.entries[ix].dlc.name = entry.dlc.name,
                                Err(ix) => list.entries.insert(ix, entry),
                            }
                        }
                        DlcEvent::Finished(result) => {
                            list.loading = false;
                            list.error = result.err();
                        }
                    }
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The game a DLC list belongs to, unless a job is changing its files right now.
    fn idle_game(&self, app_id: u32) -> Option<Game> {
        let store = Store::Steam { app_id };
        if self.jobs.contains_key(&store) {
            return None;
        }
        self.scan
            .as_ref()?
            .games
            .iter()
            .find(|g| g.store == store)
            .cloned()
    }

    /// Writes the list a moment after the last change, off the UI thread.
    fn save_dlcs(&mut self, app_id: u32, cx: &mut Context<Self>) {
        let Some(list) = self.dlcs.get_mut(&app_id) else {
            return;
        };
        list.saves += 1;
        let save = list.saves;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let Ok(Some((game, dlcs))) = this.update(cx, |this, _| {
                let list = this.dlcs.get(&app_id).filter(|list| list.saves == save)?;
                Some((this.idle_game(app_id)?, list.snapshot()))
            }) else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move { dlcs::save(&game, &dlcs) })
                .await;
            if let Err(error) = result {
                log::warn!("can't save the DLCs of {app_id}: {error:#}");
                let _ = this.update(cx, |_, cx| {
                    piece_native::toast(
                        piece_native::Toast::new(format!("Couldn't save the DLCs: {error:#}")),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn toggle_dlc(&mut self, app_id: u32, id: u32, cx: &mut Context<Self>) {
        if self.idle_game(app_id).is_none() {
            return;
        }
        if let Some(entry) = self
            .dlcs
            .get_mut(&app_id)
            .and_then(|list| list.entries.iter_mut().find(|e| e.dlc.id == id))
        {
            entry.enabled = !entry.enabled;
            self.save_dlcs(app_id, cx);
        }
    }

    /// Turns every DLC on or off, with Undo since it throws away a hand-picked selection.
    fn set_all_dlcs(&mut self, app_id: u32, on: bool, cx: &mut Context<Self>) {
        if self.idle_game(app_id).is_none() {
            return;
        }
        let Some(list) = self.dlcs.get_mut(&app_id) else {
            return;
        };
        let before = list.entries.clone();
        for entry in &mut list.entries {
            entry.enabled = on;
        }
        let count = list.entries.len();
        self.save_dlcs(app_id, cx);
        let entity = cx.entity().downgrade();
        let text = format!("Turned {count} DLCs {}", if on { "on" } else { "off" });
        piece_native::toast(
            piece_native::Toast::new(text).action("Undo", move |_, cx| {
                let before = before.clone();
                let _ = entity.update(cx, |this, cx| {
                    if let Some(list) = this.dlcs.get_mut(&app_id) {
                        list.entries = before;
                        this.save_dlcs(app_id, cx);
                    }
                });
            }),
            cx,
        );
    }

    /// Adds a DLC Steam doesn't list, looking its name up first.
    fn add_dlc(&mut self, app_id: u32, text: &str, cx: &mut Context<Self>) {
        let Ok(id) = text.trim().parse::<u32>() else {
            piece_native::toast(
                piece_native::Toast::new("A DLC id is a number, like 1086480"),
                cx,
            );
            return;
        };
        let Some(list) = self.dlcs.get(&app_id) else {
            return;
        };
        if id == app_id || list.entries.iter().any(|e| e.dlc.id == id) {
            piece_native::toast(
                piece_native::Toast::new(format!("{id} is already in the list")),
                cx,
            );
            return;
        }
        let agent = self.agent.clone();
        cx.spawn(async move |this, cx| {
            let name = cx
                .background_executor()
                .spawn(async move { dlc::name(&agent, id) })
                .await
                .unwrap_or_else(|error| {
                    log::warn!("no name for DLC {id}: {error:#}");
                    None
                })
                .unwrap_or_else(|| format!("DLC {id}"));
            let _ = this.update(cx, |this, cx| {
                let Some(list) = this.dlcs.get_mut(&app_id) else {
                    return;
                };
                let dlc = Dlc { id, name };
                if let Err(ix) = list.entries.binary_search_by_key(&id, |e| e.dlc.id) {
                    list.entries.insert(
                        ix,
                        Entry {
                            dlc: dlc.clone(),
                            enabled: true,
                        },
                    );
                    list.added.push(dlc);
                    this.save_dlcs(app_id, cx);
                }
            });
        })
        .detach();
    }

    fn submit_dlc_add(&mut self, cx: &mut Context<Self>) {
        let Some(Store::Steam { app_id }) = self.selected.clone() else {
            return;
        };
        let text = self.dlc_add.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        self.dlc_add.update(cx, |input, cx| input.set_value("", cx));
        self.add_dlc(app_id, &text, cx);
    }

    fn set_smoke_options(&mut self, app_id: u32, options: SmokeOptions, cx: &mut Context<Self>) {
        let Some(game) = self.idle_game(app_id) else {
            return;
        };
        if let Some(list) = self.dlcs.get_mut(&app_id) {
            list.smoke = Some(options);
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { dlcs::save_smoke_options(&game, options) })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |_, cx| {
                    piece_native::toast(
                        piece_native::Toast::new(format!("Couldn't save the setting: {error:#}")),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn retry_dlcs(&mut self, cx: &mut Context<Self>) {
        if let Some(Store::Steam { app_id }) = self.selected {
            self.dlcs.remove(&app_id);
            self.load_dlcs(cx);
        }
    }

    fn title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> TitleBar {
        let crumb = (self.view == View::Game)
            .then(|| {
                self.selected_game()
                    .map(|game| self.crumb(game, cx).into_any_element())
            })
            .flatten();
        let bar = TitleBar::new().child(
            h_flex()
                .gap(px(6.))
                .child(
                    Icon::new(IconName::Diamond)
                        .variant(piece_native::IconVariant::Solid)
                        .size(px(14.))
                        .color(cx.theme().colors.primary),
                )
                .child(div().font_weight(FontWeight::MEDIUM).child(brand::NAME)),
        );
        if self.settings.show_disclaimer {
            return bar;
        }
        let wide = f32::from(window.viewport_size().width) >= CENTERED_SEARCH_FROM;
        let search = self.search_field(window, cx).into_any_element();
        let gear = Button::icon("open-settings", IconName::Settings, "Settings")
            .size(ControlSize::Sm)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_settings(cx)));
        let bar = bar.children(crumb);
        // Narrow windows have no room for it in the middle, it takes the space left instead.
        if wide {
            bar.center(search).child(div().flex_1()).child(gear)
        } else {
            bar.child(div().flex_1())
                .child(search)
                .child(div().flex_1())
                .child(gear)
        }
    }

    fn crumb(&self, game: &Game, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let order = self.ordered_games();
        let ix = order.iter().position(|g| g.store == game.store);
        let has_prev = ix.is_some_and(|ix| ix > 0);
        let has_next = ix.is_some_and(|ix| ix + 1 < order.len());
        h_flex()
            .min_w(px(0.))
            .gap(px(6.))
            .pl(px(10.))
            .child(
                Button::new("back", "Library")
                    .variant(Variant::Ghost)
                    .size(ControlSize::Sm)
                    .start_icon(IconName::ChevronLeft)
                    .tooltip("Back (Esc)")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_back(cx))),
            )
            .child(div().text_color(theme.subtle()).child("/"))
            .child(
                div()
                    .max_w(px(320.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(game.title.clone()),
            )
            .when(!self.rail_open, |this| {
                this.child(
                    Button::icon("show-rail", IconName::Grid, "Show covers (Ctrl B)")
                        .size(ControlSize::Sm)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.rail_open = true;
                            cx.notify();
                        })),
                )
            })
            .child(
                Button::icon("previous", IconName::ChevronUp, "Previous game (Up)")
                    .size(ControlSize::Sm)
                    .disabled(!has_prev)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.step(-1, cx))),
            )
            .child(
                Button::icon("next", IconName::ChevronDown, "Next game (Down)")
                    .size(ControlSize::Sm)
                    .disabled(!has_next)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.step(1, cx))),
            )
    }

    /// In the library the search filters the grid. Elsewhere it lists matches to jump to.
    fn search_field(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_hits = self.view != View::Library && self.search.read(cx).is_focused(window);
        let hits = if show_hits {
            self.search_hits(cx)
        } else {
            Vec::new()
        };
        let theme = cx.theme();
        let menu = (!hits.is_empty()).then(|| {
            let rows = hits.into_iter().take(7).enumerate().map(|(ix, game)| {
                let store = game.store.clone();
                h_flex()
                    .id(("hit", ix))
                    .h(px(36.))
                    .px(px(8.))
                    .gap(px(10.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(ix == 0, |this| this.bg(theme.hover()))
                    .hover(|style| style.bg(theme.hover()))
                    .child(match &game.art.icon {
                        Some(icon) => img(icon.clone())
                            .size(px(20.))
                            .rounded(px(4.))
                            .into_any_element(),
                        None => div().size(px(20.)).into_any_element(),
                    })
                    .child(div().flex_1().truncate().child(game.title.clone()))
                    // Mouse down, because the field loses focus on press and the menu goes away.
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.jump_to(store.clone(), window, cx)
                        }),
                    )
            });
            deferred(
                v_flex()
                    .absolute()
                    .top(px(34.))
                    .left_0()
                    .w_full()
                    .p(px(4.))
                    .rounded(px(10.))
                    .bg(theme.floating_bg())
                    .border_1()
                    .border_color(theme.floating_border())
                    .shadow_lg()
                    .children(rows),
            )
        });
        div()
            .relative()
            .w(px(340.))
            .child(
                Input::new(&self.search)
                    .size(ControlSize::Sm)
                    .start_icon(IconName::Search)
                    .end_slot(Kbd::new("ctrl-k")),
            )
            .children(menu)
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let left = match &self.scan {
            None => vec!["Looking for games".to_string()],
            Some(scan) => {
                let unlocked = scan.games.iter().filter(|g| g.is_unlocked()).count();
                vec![
                    format!("{} games", scan.games.len()),
                    format!("{unlocked} unlocked"),
                ]
            }
        };
        let fetching = self.dlcs.values().filter(|list| list.loading).count();
        let working = match self.jobs.len() {
            0 => None,
            1 => self.jobs.iter().next().and_then(|(store, step)| {
                let game = self
                    .scan
                    .as_ref()?
                    .games
                    .iter()
                    .find(|g| &g.store == store)?;
                Some(format!("{}: {step}", game.title))
            }),
            n => Some(format!("{n} jobs running")),
        };
        let versions: Vec<String> = [Unlocker::CreamLinux, Unlocker::Smoke]
            .into_iter()
            .filter_map(|u| Some(format!("{} {}", u.name(), self.latest.get(&u)?)))
            .collect();
        let foreground = theme.colors.foreground;
        let dot = if self.scan.is_some() {
            theme.colors.success
        } else {
            theme.colors.warning
        };
        h_flex()
            .flex_none()
            .h(px(26.))
            .px(px(14.))
            .gap(px(16.))
            .border_t_1()
            .border_color(theme.colors.border)
            .text_size(theme::TEXT_XS)
            .font_features(tabular_figures())
            .text_color(theme.muted())
            .child(div().size(px(6.)).rounded_full().bg(dot))
            .children(left)
            .children(working.map(|text| div().text_color(foreground).child(text)))
            .when(fetching > 0, |this| this.child("Loading DLC lists"))
            .child(div().flex_1())
            .children(self.app_update_hint(cx))
            .child(versions.join(" · "))
    }

    /// A newer app or a finished update, in the status bar so it's seen without opening Settings.
    fn app_update_hint(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, text, restart) = match &self.app_update {
            AppUpdate::Available(release) => (
                "app-update-hint",
                format!("{} {} is out", brand::NAME, release.version),
                false,
            ),
            AppUpdate::Ready(_) => (
                "app-restart-hint",
                "Restart to finish updating".into(),
                true,
            ),
            _ => return None,
        };
        let accent = cx.theme().colors.primary;
        Some(
            div()
                .id(id)
                .cursor_pointer()
                .text_color(accent)
                .hover(|style| style.underline())
                .child(text)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if restart {
                        this.restart_app(cx)
                    } else {
                        this.open_settings(cx)
                    }
                }))
                .into_any_element(),
        )
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Clicking empty space can leave nothing focused, and then the shortcuts go nowhere.
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }
        let theme = cx.theme();
        let (page_bg, foreground) = (theme.colors.content1, theme.colors.foreground);
        let page = match (self.view, self.selected_game().is_some()) {
            _ if self.settings.show_disclaimer => settings::first_run(self, cx),
            (View::Game, true) => h_flex()
                .flex_1()
                .min_h(px(0.))
                .items_start()
                .when(self.rail_open, |this| this.child(rail::render(self, cx)))
                .child(game::render(self, window, cx))
                .into_any_element(),
            _ => library::render(self, window, cx),
        };

        Root::new(
            v_flex()
                .size_full()
                .track_focus(&self.focus)
                .bg(page_bg)
                .text_color(foreground)
                .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                    this.search
                        .update(cx, |search, cx| search.focus(window, cx));
                }))
                .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                    for search in [this.search.clone(), this.dlc_search.clone()] {
                        if search.read(cx).is_focused(window) {
                            search.update(cx, |search, cx| search.set_value("", cx));
                            window.focus(&this.focus, cx);
                        }
                    }
                }))
                .on_action(cx.listener(|this, _: &GoBack, _, cx| this.go_back(cx)))
                .on_action(cx.listener(|this, _: &ToggleRail, _, cx| {
                    if this.view == View::Game {
                        this.rail_open = !this.rail_open;
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &PreviousGame, _, cx| this.step(-1, cx)))
                .on_action(cx.listener(|this, _: &NextGame, _, cx| this.step(1, cx)))
                .on_action(cx.listener(|this, _: &OpenSettings, _, cx| this.open_settings(cx)))
                .child(self.title_bar(window, cx))
                .child(page)
                .child(self.status_bar(cx))
                .child(settings::modal(self, cx)),
        )
    }
}

fn runtime_icon(game: &Game) -> Icon {
    Icon::new(match game.runtime {
        creamlinux_core::Runtime::Native => IconName::Linux,
        creamlinux_core::Runtime::Proton => IconName::Windows,
    })
}

/// A game's art, or its name on a plain tile when Steam has none cached.
fn cover_art(game: &Game, radius: gpui::Pixels, cx: &App) -> gpui::AnyElement {
    let theme = cx.theme();
    let (bg, fg) = (theme.colors.content3, theme.muted());
    let fallback = move |title: String| {
        div()
            .size_full()
            .rounded(radius)
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .p(px(10.))
            .text_center()
            .text_size(theme::TEXT_SM)
            .text_color(fg)
            .child(title)
    };
    match &game.art.capsule {
        Some(path) => {
            let title = game.title.clone();
            img(path.clone())
                .size_full()
                .rounded(radius)
                .object_fit(gpui::ObjectFit::Cover)
                .with_fallback(move || fallback(title.clone()).into_any_element())
                .into_any_element()
        }
        None => fallback(game.title.clone()).into_any_element(),
    }
}
