use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;

use eframe::egui::{
    self, Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use pianobox::config::{self, LoginConfig};
use pianobox::control::{Command, Event, MusicKind, Rating, State, Station, Track};
#[cfg(target_os = "windows")]
use pianobox::media::{MediaCommand, MediaKeys};

use crate::panels::{self, ManageState, SearchState, SidebarPanel};
use crate::theme::{self, Gradient};
use crate::worker::{self, WorkerCommand, WorkerEvent};

const FULL_SIZE: Vec2 = vec2(1280.0, 800.0);
const MIN_FULL_SIZE: Vec2 = vec2(1240.0, 760.0);
const COMPACT_SIZE: Vec2 = vec2(464.0, 100.0);

pub struct Options {
    pub helper: PathBuf,
    pub config: PathBuf,
}

#[derive(PartialEq, Eq)]
enum SetupAction {
    None,
    Save,
    Cancel,
}

struct SetupState {
    user: String,
    password: String,
    error: Option<String>,
    had_login: bool,
    can_cancel: bool,
    focus: bool,
}

#[derive(Default)]
struct MainAction {
    commands: Vec<Command>,
    open_setup: bool,
    open_lyrics: bool,
    compact: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct LyricsKey {
    title: String,
    artist: String,
    album: String,
    duration: i64,
}

impl LyricsKey {
    fn from_track(track: &Track) -> Self {
        Self {
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            duration: track.duration,
        }
    }
}

#[derive(Clone)]
struct LyricLine {
    time_ms: Option<u64>,
    text: String,
}

enum LyricsStatus {
    Loading,
    Ready(Vec<LyricLine>),
    Unavailable(String),
}

struct LyricsState {
    key: LyricsKey,
    status: LyricsStatus,
    scroll: f32,
    follow: bool,
}

#[derive(Default)]
struct CompactAction {
    commands: Vec<Command>,
    expand: bool,
}

enum CoverState {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

pub struct PianoboxApp {
    helper: PathBuf,
    config_path: PathBuf,
    commands: Option<Sender<WorkerCommand>>,
    events: Option<Receiver<WorkerEvent>>,
    worker: Option<JoinHandle<()>>,
    #[cfg(target_os = "windows")]
    media_keys: Option<MediaKeys>,
    #[cfg(target_os = "windows")]
    media_tx: Sender<MediaCommand>,
    #[cfg(target_os = "windows")]
    media_rx: Receiver<MediaCommand>,
    ready: bool,
    covers: HashMap<String, CoverState>,
    cover_tx: Sender<(String, Option<egui::ColorImage>)>,
    cover_rx: Receiver<(String, Option<egui::ColorImage>)>,
    lyrics_open: bool,
    lyrics: Option<LyricsState>,
    lyrics_tx: Sender<(LyricsKey, Result<Vec<LyricLine>, String>)>,
    lyrics_rx: Receiver<(LyricsKey, Result<Vec<LyricLine>, String>)>,
    state: Option<State>,
    volume: i32,
    explanation: Option<String>,
    last_error: Option<String>,
    notice: Option<String>,
    setup: Option<SetupState>,
    sidebar_panel: Option<SidebarPanel>,
    manage: Option<ManageState>,
    panel_scroll: f32,
    compact: bool,
    station_scroll: f32,
    queue_scroll: f32,
    history_scroll: f32,
}

impl PianoboxApp {
    pub fn new(cc: &eframe::CreationContext<'_>, options: Options) -> Self {
        theme::install_fonts(&cc.egui_ctx);
        cc.egui_ctx.set_visuals(egui::Visuals::dark());

        let (login, load_error) = match config::load_login(&options.config) {
            Ok(login) => (login, None),
            Err(error) => (LoginConfig::default(), Some(format!("{error:#}"))),
        };
        let (cover_tx, cover_rx) = std::sync::mpsc::channel();
        let (lyrics_tx, lyrics_rx) = std::sync::mpsc::channel();
        #[cfg(target_os = "windows")]
        let (media_tx, media_rx) = std::sync::mpsc::channel();
        let mut app = Self {
            helper: options.helper,
            config_path: options.config,
            commands: None,
            events: None,
            worker: None,
            #[cfg(target_os = "windows")]
            media_keys: None,
            #[cfg(target_os = "windows")]
            media_tx,
            #[cfg(target_os = "windows")]
            media_rx,
            ready: false,
            covers: HashMap::new(),
            cover_tx,
            cover_rx,
            lyrics_open: false,
            lyrics: None,
            lyrics_tx,
            lyrics_rx,
            state: None,
            volume: 0,
            explanation: None,
            last_error: None,
            notice: None,
            setup: None,
            sidebar_panel: None,
            manage: None,
            panel_scroll: 0.0,
            compact: false,
            station_scroll: 0.0,
            queue_scroll: 0.0,
            history_scroll: 0.0,
        };
        #[cfg(target_os = "windows")]
        app.start_media_keys(cc);
        if login.has_login() && load_error.is_none() {
            app.start_worker(cc.egui_ctx.clone());
        } else {
            app.open_setup(&login, load_error, false);
        }
        app
    }

    #[cfg(target_os = "windows")]
    fn start_media_keys(&mut self, cc: &eframe::CreationContext<'_>) {
        use raw_window_handle::HasWindowHandle;
        let hwnd = cc
            .window_handle()
            .ok()
            .and_then(|handle| pianobox::media::hwnd_from_raw_handle(handle.as_raw()));
        let Some(hwnd) = hwnd else {
            eprintln!("pianobox: media keys unavailable: no window handle");
            return;
        };
        let media_tx = self.media_tx.clone();
        match MediaKeys::start(hwnd, move |command| {
            let _ = media_tx.send(command);
        }) {
            Ok(keys) => self.media_keys = Some(keys),
            Err(error) => eprintln!("pianobox: media keys unavailable: {error:#}"),
        }
    }

    #[cfg(target_os = "windows")]
    fn drain_media(&mut self) {
        while let Ok(command) = self.media_rx.try_recv() {
            if let Some(commands) = &self.commands {
                let _ = commands.send(WorkerCommand::Media(command));
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn update_media(&mut self, event: &Event) {
        if let Some(media) = self.media_keys.as_mut() {
            match event {
                Event::TrackStarted { track } => media.set_track(track),
                Event::PlaybackChanged { playback } | Event::Progress { playback } => {
                    media.set_playback(playback);
                }
                Event::State { state } => media.set_playback(&state.playback),
                _ => {}
            }
        }
    }

    fn open_setup(&mut self, login: &LoginConfig, error: Option<String>, can_cancel: bool) {
        self.setup = Some(SetupState {
            user: login.user.clone().unwrap_or_default(),
            password: String::new(),
            error,
            had_login: login.has_login(),
            can_cancel,
            focus: true,
        });
    }

    fn start_worker(&mut self, ctx: egui::Context) {
        self.stop_worker();
        let (commands, events, worker) =
            worker::spawn(self.helper.clone(), Some(self.config_path.clone()), ctx);
        self.commands = Some(commands);
        self.events = Some(events);
        self.worker = Some(worker);
        self.ready = false;
        self.state = None;
        self.volume = 0;
        self.explanation = None;
        self.last_error = None;
        self.notice = None;
        self.sidebar_panel = None;
        self.manage = None;
        self.lyrics_open = false;
        self.lyrics = None;
        self.panel_scroll = 0.0;
        self.station_scroll = 0.0;
        self.queue_scroll = 0.0;
        self.history_scroll = 0.0;
    }

    fn stop_worker(&mut self) {
        if let Some(commands) = self.commands.take() {
            let _ = commands.send(WorkerCommand::Quit);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        self.events = None;
    }

    fn open_setup_from_running(&mut self) {
        self.stop_worker();
        self.ready = false;
        self.state = None;
        self.volume = 0;
        self.explanation = None;
        self.last_error = None;
        self.sidebar_panel = None;
        self.manage = None;
        self.lyrics_open = false;
        self.lyrics = None;
        let login = config::load_login(&self.config_path).unwrap_or_default();
        self.open_setup(&login, None, true);
    }

    fn finish_setup(&mut self, ctx: &egui::Context) {
        let Some(setup) = self.setup.as_ref() else {
            return;
        };
        let user = setup.user.trim().to_owned();
        let password = if setup.password.is_empty() && setup.had_login {
            None
        } else {
            Some(setup.password.clone())
        };
        if let Err(error) = config::save_login(&self.config_path, &user, password.as_deref()) {
            if let Some(setup) = self.setup.as_mut() {
                setup.error = Some(format!("{error:#}"));
            }
            return;
        }
        self.setup = None;
        self.start_worker(ctx.clone());
    }

    fn cancel_setup(&mut self, ctx: &egui::Context) {
        self.setup = None;
        self.start_worker(ctx.clone());
    }

    fn set_compact(&mut self, compact: bool, ctx: &egui::Context) {
        self.compact = compact;
        if compact {
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(COMPACT_SIZE));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(COMPACT_SIZE));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(MIN_FULL_SIZE));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(FULL_SIZE));
        }
    }

    fn drain_worker(&mut self) {
        loop {
            let next = self
                .events
                .as_ref()
                .and_then(|events| events.try_recv().ok());
            match next {
                Some(WorkerEvent::Event(event)) => {
                    #[cfg(target_os = "windows")]
                    self.update_media(&event);
                    self.apply_event(event);
                }
                Some(WorkerEvent::Notice(message)) => self.show_notice(message),
                Some(WorkerEvent::Error(message)) => {
                    self.show_error(message);
                }
                None => break,
            }
        }
    }

    fn panel_is_busy(panel: &SidebarPanel) -> bool {
        match panel {
            SidebarPanel::Add(search) | SidebarPanel::AddMusic { search, .. } => {
                search.searching || search.submitting
            }
            SidebarPanel::Rename { submitting, .. }
            | SidebarPanel::Shared { submitting, .. }
            | SidebarPanel::Delete { submitting, .. }
            | SidebarPanel::QuickMix { submitting, .. } => *submitting,
            SidebarPanel::Account { .. } => true,
            SidebarPanel::Genres(_) => true,
            SidebarPanel::Menu { .. } => false,
        }
    }

    fn panel_awaiting_stations(panel: &SidebarPanel) -> bool {
        match panel {
            SidebarPanel::Add(search) => search.submitting,
            SidebarPanel::Rename { submitting, .. }
            | SidebarPanel::Shared { submitting, .. }
            | SidebarPanel::Delete { submitting, .. }
            | SidebarPanel::QuickMix { submitting, .. } => *submitting,
            SidebarPanel::Genres(genre) => genre.submitting.is_some(),
            _ => false,
        }
    }

    fn panel_set_error(panel: &mut SidebarPanel, message: String) {
        match panel {
            SidebarPanel::Add(search) | SidebarPanel::AddMusic { search, .. } => {
                search.searching = false;
                search.submitting = false;
                search.error = Some(message);
            }
            SidebarPanel::Rename {
                error, submitting, ..
            }
            | SidebarPanel::Shared {
                error, submitting, ..
            }
            | SidebarPanel::Delete {
                error, submitting, ..
            }
            | SidebarPanel::QuickMix {
                error, submitting, ..
            } => {
                *error = Some(message);
                *submitting = false;
            }
            SidebarPanel::Account { error, saving, .. } => {
                *error = Some(message);
                *saving = false;
            }
            SidebarPanel::Genres(genre) => {
                genre.error = Some(message);
                genre.submitting = None;
            }
            SidebarPanel::Menu { .. } => {}
        }
    }

    /// Show an error. When a sidebar form is waiting for a reply, the error
    /// stays in that form so the user can fix the input.
    fn show_error(&mut self, message: String) {
        if let Some(manage) = self.manage.as_mut() {
            manage.set_error(message);
            return;
        }
        if let Some(panel) = self.sidebar_panel.as_mut() {
            if Self::panel_is_busy(panel) {
                Self::panel_set_error(panel, message);
                return;
            }
        }
        self.last_error = Some(message);
    }

    /// Show a short status message. An Add music form closes on success.
    fn show_notice(&mut self, message: String) {
        let close = matches!(
            &self.sidebar_panel,
            Some(SidebarPanel::AddMusic { search, .. }) if search.submitting
        );
        if close {
            self.sidebar_panel = None;
        }
        self.last_error = None;
        self.notice = Some(message);
    }

    fn poll_lyrics(&mut self) {
        while let Ok((key, result)) = self.lyrics_rx.try_recv() {
            if let Some(lyrics) = self.lyrics.as_mut() {
                if lyrics.key == key {
                    lyrics.status = match result {
                        Ok(lines) => {
                            if lines.iter().all(|line| line.time_ms.is_none()) {
                                lyrics.follow = false;
                            }
                            LyricsStatus::Ready(lines)
                        }
                        Err(message) => LyricsStatus::Unavailable(message),
                    };
                }
            }
        }
    }

    /// Start a lyrics lookup for this track, unless it is already loaded.
    fn ensure_lyrics(&mut self, ctx: &egui::Context, track: &Track) {
        let key = LyricsKey::from_track(track);
        if self.lyrics.as_ref().is_some_and(|lyrics| lyrics.key == key) {
            return;
        }
        self.lyrics = Some(LyricsState {
            key: key.clone(),
            status: LyricsStatus::Loading,
            scroll: 0.0,
            follow: true,
        });
        let tx = self.lyrics_tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = fetch_lyrics(&key);
            let _ = tx.send((key, result));
            ctx.request_repaint();
        });
    }

    fn poll_covers(&mut self, ctx: &egui::Context) {
        while let Ok((url, image)) = self.cover_rx.try_recv() {
            let state = match image {
                Some(image) => {
                    let texture = ctx.load_texture(
                        format!("cover:{url}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    );
                    CoverState::Ready(texture)
                }
                None => CoverState::Failed,
            };
            self.covers.insert(url, state);
        }
    }

    /// Return the loaded cover texture for a URL, or start a download once.
    fn cover_texture(&mut self, ctx: &egui::Context, url: &str) -> Option<egui::TextureHandle> {
        let url = url.trim();
        if url.is_empty() {
            return None;
        }
        match self.covers.get(url) {
            Some(CoverState::Ready(texture)) => Some(texture.clone()),
            Some(_) => None,
            None => {
                self.covers.insert(url.to_owned(), CoverState::Loading);
                let target = url.to_owned();
                let tx = self.cover_tx.clone();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let image = fetch_cover(&target).ok();
                    let _ = tx.send((target, image));
                    ctx.request_repaint();
                });
                None
            }
        }
    }

    fn apply_event(&mut self, event: Event) {
        match event {
            Event::Ready { .. } => {
                self.ready = true;
            }
            Event::LoggedIn => {
                self.last_error = None;
            }
            Event::Stations { stations } => {
                if let Some(state) = &mut self.state {
                    state.stations = stations;
                }
                let done = self
                    .sidebar_panel
                    .as_ref()
                    .is_some_and(Self::panel_awaiting_stations);
                if done {
                    self.sidebar_panel = None;
                }
            }
            Event::StationChanged { station } => {
                if let Some(state) = &mut self.state {
                    state.station = Some(station);
                }
            }
            Event::TrackStarted { track } => {
                self.explanation = None;
                if let Some(state) = &mut self.state {
                    state.track = Some(track);
                }
            }
            Event::PlaybackChanged { playback } | Event::Progress { playback } => {
                self.volume = playback.volume;
                if let Some(state) = &mut self.state {
                    state.playback = playback;
                }
            }
            Event::Queue { queue } => {
                if let Some(state) = &mut self.state {
                    state.queue = queue;
                }
            }
            Event::History { history } => {
                if let Some(state) = &mut self.state {
                    state.history = history;
                }
            }
            Event::RatingChanged { .. } => {}
            Event::Explanation { text } => {
                self.explanation = Some(text);
            }
            Event::SearchResults { results, .. } => {
                if let Some(SidebarPanel::Add(search) | SidebarPanel::AddMusic { search, .. }) =
                    self.sidebar_panel.as_mut()
                {
                    search.searching = false;
                    search.results = Some(results);
                    self.panel_scroll = 0.0;
                }
            }
            Event::GenreStations { categories } => {
                if let Some(SidebarPanel::Genres(genre)) = self.sidebar_panel.as_mut() {
                    genre.categories = Some(categories);
                    self.panel_scroll = 0.0;
                }
            }
            Event::StationInfo { info } => {
                if let Some(manage) = self.manage.as_mut() {
                    manage.apply_info(info);
                }
            }
            Event::StationModes { station, modes } => {
                if let Some(manage) = self.manage.as_mut() {
                    manage.apply_modes(&station, modes);
                }
            }
            Event::AccountSettings {
                username,
                explicit_content_filter,
            } => {
                if let Some(SidebarPanel::Account {
                    username: panel_user,
                    explicit,
                    saving,
                    error,
                }) = self.sidebar_panel.as_mut()
                {
                    *panel_user = Some(username);
                    *explicit = Some(explicit_content_filter);
                    *saving = false;
                    *error = None;
                }
            }
            Event::State { state } => {
                self.volume = state.playback.volume;
                self.state = Some(state);
            }
            Event::Error { message } => {
                self.show_error(message);
            }
            Event::Exited { reason } => {
                self.ready = false;
                self.last_error = Some(format!("Helper exited: {reason}"));
            }
            Event::Unknown { .. } => {}
        }
    }

    fn send(&mut self, command: Command) {
        self.last_error = None;
        self.notice = None;
        let failed = match &self.commands {
            Some(commands) => commands.send(WorkerCommand::Helper(command)).is_err(),
            None => true,
        };
        if failed {
            self.last_error = Some("Helper worker is not running".to_owned());
        }
    }

    fn scroll_with_wheel(ui: &egui::Ui, rect: Rect, current: f32, max: f32) -> f32 {
        let mut value = current.clamp(0.0, max);
        if let Some(pointer) = ui.ctx().pointer_hover_pos() {
            if rect.contains(pointer) {
                let delta = ui.input(|i| i.smooth_scroll_delta.y);
                if delta != 0.0 {
                    value = (value - delta).clamp(0.0, max);
                }
            }
        }
        value
    }

    // ------------------------------------------------------------- main screen

    fn draw_main(&mut self, ui: &mut egui::Ui, action: &mut MainAction) {
        let painter = ui.painter().clone();
        let screen = ui.max_rect();
        let state = self.state.clone();

        painter.rect_filled(screen, 0.0, theme::BG);
        theme::glow(
            &painter,
            pos2(screen.right() - 260.0, screen.top() + 100.0),
            260.0,
            theme::ACCENT_GLOW,
            31,
        );
        theme::glow(
            &painter,
            pos2(screen.left() + 390.0, screen.bottom() - 70.0),
            210.0,
            theme::ACCENT_GLOW_BLUE,
            26,
        );

        let pad = 24.0;
        let content_top = screen.top() + 104.0;
        let content_bottom = screen.bottom() - pad;
        let col_h = (content_bottom - content_top).max(0.0);
        let sidebar = Rect::from_min_size(
            pos2(screen.left() + pad, screen.top() + pad),
            vec2(236.0, screen.height() - 2.0 * pad),
        );
        let right_w = 328.0;
        let right_x = screen.right() - pad - right_w;
        let center_x = sidebar.right() + 28.0;
        let center_w = (right_x - 24.0 - center_x).max(360.0);

        let hero_h = (col_h - 224.0).max(300.0);
        let hero = Rect::from_min_size(pos2(center_x, content_top), vec2(center_w, hero_h));
        let volume =
            Rect::from_min_size(pos2(center_x, hero.bottom() + 24.0), vec2(center_w, 72.0));
        let hint_y = volume.bottom() + 20.0;
        let hint = Rect::from_min_max(
            pos2(center_x, hint_y),
            pos2(center_x + center_w, content_bottom),
        );

        let queue_card = Rect::from_min_size(pos2(right_x, content_top), vec2(right_w, 296.0));
        let history_top = queue_card.bottom() + 24.0;
        let history_card = Rect::from_min_max(
            pos2(right_x, history_top),
            pos2(right_x + right_w, content_bottom),
        );

        self.draw_sidebar(ui, &painter, sidebar, state.as_ref(), action);
        self.draw_header(ui, &painter, screen, state.as_ref(), action);
        self.draw_hero(ui, &painter, hero, state.as_ref(), action);
        self.draw_volume(ui, &painter, volume, state.as_ref(), action);
        self.draw_hint(&painter, hint);
        self.draw_queue(ui, &painter, queue_card, state.as_ref());
        self.draw_history(ui, &painter, history_card, state.as_ref(), action);
        if self.manage.is_some() {
            panels::draw_manage_overlay(
                ui,
                &painter,
                screen,
                &mut self.manage,
                &mut action.commands,
            );
        }
        self.draw_lyrics_overlay(ui, &painter, screen, state.as_ref());
    }

    fn draw_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        rect: Rect,
        state: Option<&State>,
        action: &mut MainAction,
    ) {
        theme::card(
            painter,
            rect,
            24.0,
            theme::SIDEBAR,
            Some(theme::STROKE_SIDEBAR),
        );
        theme::brand_tile(painter, pos2(rect.left() + 20.0, rect.top() + 20.0), 40.0);
        theme::text(
            painter,
            pos2(rect.left() + 72.0, rect.top() + 25.0),
            Align2::LEFT_TOP,
            "Pianobox",
            theme::bold(21.0),
            theme::TEXT_STRONG,
        );
        theme::text(
            painter,
            pos2(rect.left() + 72.0, rect.top() + 52.0),
            Align2::LEFT_TOP,
            "for Pandora",
            theme::regular(12.0),
            theme::TEXT_MUTED,
        );
        let logged_in = state.is_some_and(|s| s.logged_in);
        if self.sidebar_panel.is_some() {
            self.draw_sidebar_panel(ui, painter, rect, action);
            return;
        }
        theme::wrapped(
            painter,
            pos2(rect.left() + 24.0, rect.top() + 104.0),
            "STATIONS",
            theme::semi(11.0),
            theme::TEXT_MUTED,
            150.0,
            1,
            Some(14.0),
            1.1,
        );
        if logged_in {
            let add_rect = Rect::from_center_size(
                pos2(rect.right() - 29.0, rect.top() + 111.0),
                vec2(24.0, 24.0),
            );
            let response = ui.interact(add_rect, ui.scope_id().with("add-station"), Sense::click());
            let hovered = response.hovered();
            theme::card(
                painter,
                add_rect,
                8.0,
                if hovered {
                    theme::BUTTON_HOVER
                } else {
                    Color32::from_rgb(24, 32, 54)
                },
                Some(if hovered {
                    theme::STROKE_ACTIVE
                } else {
                    theme::STROKE_BUTTON
                }),
            );
            let color = if hovered {
                theme::ACCENT_SOFT
            } else {
                Color32::from_rgb(152, 163, 189)
            };
            let c = add_rect.center();
            painter.line_segment(
                [pos2(c.x - 4.5, c.y), pos2(c.x + 4.5, c.y)],
                Stroke::new(1.6, color),
            );
            painter.line_segment(
                [pos2(c.x, c.y - 4.5), pos2(c.x, c.y + 4.5)],
                Stroke::new(1.6, color),
            );
            let response = response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Add station");
            if response.clicked() {
                self.sidebar_panel = Some(SidebarPanel::Add(SearchState::new()));
                self.panel_scroll = 0.0;
            }

            // Account settings button, left of the add button.
            let gear_rect = Rect::from_center_size(
                pos2(rect.right() - 59.0, rect.top() + 111.0),
                vec2(24.0, 24.0),
            );
            let gear_response = ui.interact(
                gear_rect,
                ui.scope_id().with("account-settings"),
                Sense::click(),
            );
            let gear_hovered = gear_response.hovered();
            theme::card(
                painter,
                gear_rect,
                8.0,
                if gear_hovered {
                    theme::BUTTON_HOVER
                } else {
                    Color32::from_rgb(24, 32, 54)
                },
                Some(if gear_hovered {
                    theme::STROKE_ACTIVE
                } else {
                    theme::STROKE_BUTTON
                }),
            );
            let gear_color = if gear_hovered {
                theme::ACCENT_SOFT
            } else {
                Color32::from_rgb(152, 163, 189)
            };
            gear_icon(painter, gear_rect.center(), gear_color);
            let gear_response = gear_response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Account settings");
            if gear_response.clicked() {
                self.sidebar_panel = Some(SidebarPanel::Account {
                    username: None,
                    explicit: None,
                    saving: false,
                    error: None,
                });
                self.panel_scroll = 0.0;
                action.commands.push(Command::GetSettings);
            }
        }

        let stations: Vec<Station> = state.map(|s| s.stations.clone()).unwrap_or_default();
        let current_id = state.and_then(|s| s.station.as_ref()).map(|s| s.id.clone());
        let playing = state.is_some_and(|s| s.track.is_some() && !s.playback.paused);

        let list_rect = Rect::from_min_max(
            pos2(rect.left() + 12.0, rect.top() + 126.0),
            pos2(rect.right() - 12.0, rect.bottom() - 72.0),
        );
        let step = 48.0;
        let content_h = (stations.len() as f32 * step - 4.0).max(0.0);
        let max_scroll = (content_h - list_rect.height()).max(0.0);
        self.station_scroll =
            Self::scroll_with_wheel(ui, list_rect, self.station_scroll, max_scroll);

        let clip = painter.with_clip_rect(list_rect);
        if stations.is_empty() {
            let message = if logged_in {
                "No stations yet."
            } else {
                "Waiting for stations..."
            };
            theme::text(
                &clip,
                pos2(list_rect.left() + 14.0, list_rect.top() + 18.0),
                Align2::LEFT_CENTER,
                message,
                theme::regular(12.0),
                theme::TEXT_MUTED,
            );
        }
        for (index, station) in stations.iter().enumerate() {
            let row = Rect::from_min_size(
                pos2(
                    rect.left() + 16.0,
                    list_rect.top() + 6.0 + index as f32 * step - self.station_scroll,
                ),
                vec2(204.0, 44.0),
            );
            if !row.intersects(list_rect) {
                continue;
            }
            let visible = row.intersect(list_rect);
            let response = ui.interact(
                visible,
                ui.scope_id().with(("station-row", station.id.as_str())),
                Sense::click(),
            );
            let selected = current_id.as_deref() == Some(station.id.as_str());
            let can_pick = logged_in && !selected;
            let hovered = can_pick && response.hovered();

            if selected {
                theme::card(
                    &clip,
                    row,
                    14.0,
                    Color32::from_rgb(29, 39, 66),
                    Some(theme::STROKE_ACTIVE),
                );
            } else if hovered {
                theme::card(&clip, row, 14.0, theme::ITEM, Some(theme::STROKE_SOFT));
            }

            let dot = if selected {
                theme::ACCENT
            } else {
                Color32::from_rgb(63, 75, 104)
            };
            clip.circle_filled(
                pos2(row.left() + 23.0, row.center().y),
                if selected { 5.0 } else { 4.0 },
                dot,
            );

            let name_color = if !logged_in {
                theme::TEXT_MUTED
            } else if selected || hovered {
                theme::TEXT_STRONG
            } else {
                Color32::from_rgb(183, 192, 214)
            };
            let name_width = if selected {
                if playing { 110.0 } else { 130.0 }
            } else if station.is_quickmix {
                86.0
            } else {
                130.0
            };
            theme::wrapped(
                &clip,
                pos2(row.left() + 38.0, row.center().y - 10.0),
                &station.name,
                theme::medium(15.0),
                name_color,
                name_width,
                1,
                Some(20.0),
                0.0,
            );

            if selected {
                if playing {
                    for (i, height) in [6.0_f32, 12.0, 8.0].iter().enumerate() {
                        let bx = row.left() + 155.0 + i as f32 * 7.0;
                        clip.rect_filled(
                            Rect::from_min_size(
                                pos2(bx, row.center().y - height / 2.0),
                                vec2(3.0, *height),
                            ),
                            1.5,
                            theme::ACCENT,
                        );
                    }
                }
            } else if station.is_quickmix {
                theme::text(
                    &clip,
                    pos2(row.right() - 32.0, row.center().y),
                    Align2::RIGHT_CENTER,
                    "QuickMix",
                    theme::regular(10.5),
                    theme::TEXT_MUTED,
                );
            }

            let menu_rect =
                Rect::from_center_size(pos2(row.right() - 16.0, row.center().y), vec2(24.0, 24.0));
            let menu_response = ui.interact(
                menu_rect,
                ui.scope_id().with(("station-menu", station.id.as_str())),
                Sense::click(),
            );
            let menu_hovered = logged_in && menu_response.hovered();
            if logged_in {
                if menu_hovered {
                    theme::card(
                        &clip,
                        menu_rect,
                        8.0,
                        theme::BUTTON_HOVER,
                        Some(theme::STROKE_ACTIVE),
                    );
                }
                let color = if menu_hovered {
                    theme::ACCENT_SOFT
                } else {
                    Color32::from_rgb(96, 107, 134)
                };
                let c = menu_rect.center();
                for dx in [-5.0_f32, 0.0, 5.0] {
                    clip.circle_filled(pos2(c.x + dx, c.y), 1.5, color);
                }
                let menu_response = menu_response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Station options");
                if menu_response.clicked() {
                    self.sidebar_panel = Some(SidebarPanel::Menu {
                        station_id: station.id.clone(),
                        name: station.name.clone(),
                        is_quickmix: station.is_quickmix,
                    });
                    self.panel_scroll = 0.0;
                }
            }

            if can_pick && !menu_hovered {
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    action.commands.push(Command::SelectStation {
                        station: station.id.clone(),
                    });
                }
            }
        }

        // Login / change account button.
        let setup_rect = Rect::from_min_size(
            pos2(rect.left() + 16.0, rect.bottom() - 60.0),
            vec2(204.0, 44.0),
        );
        let response = ui.interact(setup_rect, ui.scope_id().with("open-setup"), Sense::click());
        let hovered = response.hovered();
        theme::card(
            painter,
            setup_rect,
            14.0,
            if hovered {
                theme::BUTTON
            } else {
                Color32::from_rgb(22, 29, 48)
            },
            Some(if hovered {
                theme::STROKE_ACTIVE
            } else {
                theme::STROKE_BUTTON
            }),
        );
        theme::text(
            painter,
            setup_rect.center(),
            Align2::CENTER_CENTER,
            "Login / Change account",
            theme::semi(13.0),
            if hovered {
                theme::TEXT
            } else {
                theme::TEXT_SOFT
            },
        );
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            action.open_setup = true;
        }
    }

    fn draw_sidebar_panel(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        rect: Rect,
        action: &mut MainAction,
    ) {
        let stations = self
            .state
            .as_ref()
            .map(|state| state.stations.as_slice())
            .unwrap_or(&[]);
        let open = panels::draw_sidebar_panel(
            ui,
            painter,
            rect,
            &mut self.sidebar_panel,
            stations,
            &mut self.panel_scroll,
            &mut action.commands,
        );
        if let Some(open) = open {
            self.sidebar_panel = None;
            self.panel_scroll = 0.0;
            action.commands.push(Command::GetStationInfo {
                station: open.station_id.clone(),
            });
            if !open.is_quickmix {
                action.commands.push(Command::GetStationModes {
                    station: open.station_id.clone(),
                });
            }
            self.manage = Some(ManageState::new(open));
        }
    }

    fn draw_header(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        screen: Rect,
        state: Option<&State>,
        action: &mut MainAction,
    ) {
        let content_right = screen.right() - 24.0;
        let center_x = screen.left() + 24.0 + 236.0 + 28.0;

        theme::text(
            painter,
            pos2(center_x, screen.top() + 30.0),
            Align2::LEFT_TOP,
            "Now Playing",
            theme::bold(28.0),
            theme::TEXT_STRONG,
        );
        let subtitle = match state {
            Some(s) if s.logged_in => match &s.station {
                Some(station) => format!("{} · {}", station.name, s.playback.state),
                None => "Select a station to start listening.".to_owned(),
            },
            Some(_) => "Logging in...".to_owned(),
            None => {
                if self.last_error.is_some() {
                    "Helper error".to_owned()
                } else if self.ready {
                    "Waiting for stations...".to_owned()
                } else {
                    "Waiting for the helper...".to_owned()
                }
            }
        };
        theme::text(
            painter,
            pos2(center_x, screen.top() + 68.0),
            Align2::LEFT_TOP,
            subtitle,
            theme::regular(13.0),
            theme::TEXT_DIM,
        );

        // Compact player toggle in the top right corner.
        let toggle = Rect::from_min_size(
            pos2(content_right - 30.0, screen.top() + 40.0),
            vec2(30.0, 30.0),
        );
        let response = ui.interact(toggle, ui.scope_id().with("compact-toggle"), Sense::click());
        let hovered = response.hovered();
        theme::card(
            painter,
            toggle,
            10.0,
            if hovered { theme::BUTTON } else { theme::CARD },
            Some(if hovered {
                theme::STROKE_ACTIVE
            } else {
                theme::STROKE_CARD
            }),
        );
        let icon_color = if hovered {
            theme::ACCENT_SOFT
        } else {
            Color32::from_rgb(152, 163, 189)
        };
        let icon = Rect::from_center_size(toggle.center() - vec2(0.0, 1.0), vec2(16.0, 10.0));
        painter.rect_stroke(icon, 2.5, Stroke::new(1.4, icon_color), StrokeKind::Inside);
        painter.rect_filled(
            Rect::from_min_size(pos2(icon.left() + 4.0, icon.bottom() - 4.0), vec2(8.0, 2.0)),
            1.0,
            icon_color,
        );
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Compact player");
        if response.clicked() {
            action.compact = true;
        }
    }

    fn draw_hero(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: Rect,
        state: Option<&State>,
        action: &mut MainAction,
    ) {
        theme::card(painter, rect, 28.0, theme::CARD, Some(theme::STROKE_CARD));
        let inner = rect.shrink(24.0);
        let track = state.and_then(|s| s.track.as_ref());
        let has_track = track.is_some();
        let can_control = state.is_some_and(|s| s.logged_in) && has_track;

        // Controls sit at the bottom of the card. The top part holds the art and the info.
        let transport_bottom = rect.bottom() - 28.0;
        let pause_size = 56.0;
        let pause_rect = Rect::from_min_size(
            pos2(inner.left(), transport_bottom - pause_size),
            Vec2::splat(pause_size),
        );
        let center_y = pause_rect.center().y;
        let labels_y = pause_rect.top() - 12.0 - 16.0;
        let bar_y = labels_y - 10.0 - 6.0;
        let divider_y = bar_y - 18.0;
        let top_bottom = divider_y - 12.0;

        let art_size = (inner.width() - 24.0 - 260.0)
            .min(top_bottom - inner.top())
            .clamp(140.0, 224.0);
        let art = Rect::from_min_size(inner.min, Vec2::splat(art_size));
        let art_radius = (art_size * 0.098).clamp(12.0, 22.0);
        let cover = track.and_then(|t| self.cover_texture(ui.ctx(), &t.cover_art));
        match cover {
            Some(texture) => theme::image_rounded(painter, art, art_radius, &texture),
            None => draw_album_art(painter, art),
        }

        let info_x = art.right() + 24.0;
        let info_w = (inner.right() - info_x).max(120.0);
        theme::wrapped(
            painter,
            pos2(info_x, inner.top() + 10.0),
            "CURRENT TRACK",
            theme::semi(11.0),
            theme::ACCENT_SOFT,
            info_w,
            1,
            Some(15.0),
            1.2,
        );
        let title_size = if info_w < 290.0 { 30.0 } else { 34.0 };
        let title_text = track
            .map(|t| t.title.as_str())
            .unwrap_or("No track playing");
        let title_color = if has_track {
            theme::TEXT_STRONG
        } else {
            theme::TEXT_SOFT
        };
        let title_rect = theme::wrapped(
            painter,
            pos2(info_x, inner.top() + 26.0),
            title_text,
            theme::bold(title_size),
            title_color,
            info_w,
            2,
            Some(title_size * 1.2),
            0.0,
        );
        let artist_y = title_rect.bottom() + 6.0;
        let artist_rect = if let Some(track) = track {
            theme::wrapped(
                painter,
                pos2(info_x, artist_y),
                &track.artist,
                theme::medium(17.0),
                Color32::from_rgb(213, 220, 236),
                info_w,
                1,
                Some(23.0),
                0.0,
            )
        } else {
            theme::wrapped(
                painter,
                pos2(info_x, artist_y),
                "Select a station to start listening.",
                theme::regular(14.0),
                theme::TEXT_DIM,
                info_w,
                1,
                Some(20.0),
                0.0,
            )
        };
        let mut flow_y = artist_rect.bottom() + 3.0;
        if let Some(track) = track {
            if !track.album.is_empty() {
                let album = theme::wrapped(
                    painter,
                    pos2(info_x, flow_y),
                    &track.album,
                    theme::regular(13.0),
                    theme::TEXT_MUTED,
                    info_w,
                    1,
                    Some(18.0),
                    0.0,
                );
                flow_y = album.bottom();
            }
            let chip = draw_rating_chip(painter, pos2(info_x, flow_y + 12.0), track.rating);
            flow_y = chip.bottom();

            // Small track actions: bookmark and station from the current track.
            let rows: [[(&str, Command); 2]; 2] = [
                [
                    (
                        "Bookmark song",
                        Command::Bookmark {
                            kind: MusicKind::Song,
                        },
                    ),
                    (
                        "Bookmark artist",
                        Command::Bookmark {
                            kind: MusicKind::Artist,
                        },
                    ),
                ],
                [
                    (
                        "Station from song",
                        Command::CreateStationFromTrack {
                            kind: MusicKind::Song,
                        },
                    ),
                    (
                        "Station from artist",
                        Command::CreateStationFromTrack {
                            kind: MusicKind::Artist,
                        },
                    ),
                ],
            ];
            let button_h = 24.0;
            let mut by = flow_y + 12.0;
            for row in &rows {
                let mut bx = info_x;
                for (label, command) in row {
                    let font = theme::semi(11.5);
                    let width = theme::text_width(painter, label, &font) + 20.0;
                    if bx + width > info_x + info_w {
                        break;
                    }
                    let button = Rect::from_min_size(pos2(bx, by), vec2(width, button_h));
                    let response = ui.interact(
                        button,
                        ui.scope_id().with(("track-action", *label)),
                        Sense::click(),
                    );
                    let hovered = can_control && response.hovered();
                    theme::card(
                        painter,
                        button,
                        12.0,
                        if hovered {
                            theme::BUTTON_HOVER
                        } else {
                            theme::BUTTON
                        },
                        Some(if hovered {
                            theme::STROKE_ACTIVE
                        } else {
                            theme::STROKE_BUTTON
                        }),
                    );
                    theme::text(
                        painter,
                        button.center(),
                        Align2::CENTER_CENTER,
                        label,
                        font,
                        if !can_control {
                            theme::TEXT_MUTED
                        } else if hovered {
                            theme::TEXT
                        } else {
                            theme::TEXT_SOFT
                        },
                    );
                    if can_control {
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            action.commands.push(command.clone());
                        }
                    }
                    bx += width + 8.0;
                }
                by += button_h + 6.0;
            }
            // Lyrics button.
            let label = "Lyrics";
            let font = theme::semi(11.5);
            let width = theme::text_width(painter, label, &font) + 20.0;
            let button = Rect::from_min_size(pos2(info_x, by), vec2(width, button_h));
            let response = ui.interact(
                button,
                ui.scope_id().with("track-action-lyrics"),
                Sense::click(),
            );
            let hovered = can_control && response.hovered();
            theme::card(
                painter,
                button,
                12.0,
                if hovered {
                    theme::BUTTON_HOVER
                } else {
                    theme::BUTTON
                },
                Some(if hovered {
                    theme::STROKE_ACTIVE
                } else {
                    theme::STROKE_BUTTON
                }),
            );
            theme::text(
                painter,
                button.center(),
                Align2::CENTER_CENTER,
                label,
                font,
                if !can_control {
                    theme::TEXT_MUTED
                } else if hovered {
                    theme::TEXT
                } else {
                    theme::TEXT_SOFT
                },
            );
            if can_control {
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    action.open_lyrics = true;
                }
            }
            by += button_h + 6.0;
            flow_y = by - 6.0;
        }

        // Explain card fills the space between the info block and the progress divider.
        let explain_rect = Rect::from_min_max(
            pos2(info_x, flow_y + 12.0),
            pos2(info_x + info_w, top_bottom),
        );
        if explain_rect.height() >= 38.0 {
            let explain_text: Option<&str> = match (&self.explanation, has_track) {
                (_, false) => None,
                (Some(text), true) if text.is_empty() => Some("(No explanation)"),
                (Some(text), true) => Some(text.as_str()),
                (None, true) => None,
            };
            let placeholder = if has_track {
                "Click to ask Pandora why this track was picked."
            } else {
                "Select a station and a track to ask why it was picked."
            };
            let response = ui.interact(
                explain_rect,
                ui.scope_id().with("explain-card"),
                Sense::click(),
            );
            let hovered = can_control && response.hovered();
            let border = if hovered {
                theme::STROKE_ACTIVE
            } else {
                Color32::from_rgb(39, 50, 79)
            };
            theme::card(painter, explain_rect, 16.0, theme::CARD_INNER, Some(border));
            theme::wrapped(
                painter,
                pos2(explain_rect.left() + 16.0, explain_rect.top() + 10.0),
                "WHY THIS TRACK",
                theme::semi(10.0),
                theme::ACCENT_SOFT,
                explain_rect.width() - 32.0,
                1,
                Some(13.0),
                1.0,
            );
            let body_top = explain_rect.top() + 27.0;
            let line_h = 17.0;
            let rows =
                (((explain_rect.bottom() - 8.0 - body_top) / line_h).floor() as usize).max(1);
            let body = explain_text.unwrap_or(placeholder);
            let body_color = if explain_text.is_some() {
                theme::TEXT_SOFT
            } else {
                theme::TEXT_MUTED
            };
            theme::wrapped(
                painter,
                pos2(explain_rect.left() + 16.0, body_top),
                body,
                theme::regular(12.5),
                body_color,
                explain_rect.width() - 32.0,
                rows,
                Some(line_h),
                0.0,
            );
            if can_control {
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    action.commands.push(Command::Explain);
                }
                if let Some(text) = explain_text {
                    let _ = response.on_hover_text(text);
                }
            }
        }

        // Divider and progress bar.
        painter.rect_filled(
            Rect::from_min_size(pos2(inner.left(), divider_y), vec2(inner.width(), 1.0)),
            0.0,
            Color32::from_rgb(32, 41, 64),
        );
        let playback = state.map(|s| &s.playback);
        let duration = playback.map(|p| p.duration.max(0)).unwrap_or(0);
        let elapsed = playback.map(|p| p.elapsed.max(0)).unwrap_or(0);
        let fraction = if has_track && duration > 0 {
            (elapsed as f32 / duration as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let track_bar = Rect::from_min_size(pos2(inner.left(), bar_y), vec2(inner.width(), 6.0));
        painter.rect_filled(track_bar, 3.0, Color32::from_rgb(35, 44, 68));
        if fraction > 0.0 {
            let fill_w = (track_bar.width() * fraction).max(6.0);
            painter.rect_filled(
                Rect::from_min_size(track_bar.min, vec2(fill_w, track_bar.height())),
                3.0,
                theme::ACCENT,
            );
        }
        if has_track {
            painter.circle_filled(
                pos2(
                    track_bar.left() + track_bar.width() * fraction,
                    track_bar.center().y,
                ),
                7.0,
                Color32::WHITE,
            );
        }
        theme::text(
            painter,
            pos2(track_bar.left(), labels_y),
            Align2::LEFT_TOP,
            format_time(elapsed),
            theme::semi(12.0),
            theme::TEXT_SOFT,
        );
        theme::text(
            painter,
            pos2(track_bar.right(), labels_y),
            Align2::RIGHT_TOP,
            format_time(duration),
            theme::semi(12.0),
            theme::TEXT_MUTED,
        );

        // Play/Pause.
        let paused = state.is_some_and(|s| s.playback.paused || s.track.is_none());
        let response = ui.interact(pause_rect, ui.scope_id().with("play-pause"), Sense::click());
        let hovered = can_control && response.hovered();
        let stops: &[Color32] = if can_control {
            &theme::PLAY_STOPS
        } else {
            &theme::PLAY_STOPS_OFF
        };
        theme::gradient_rect(
            painter,
            pause_rect,
            pause_size / 2.0,
            stops,
            Gradient::Vertical,
        );
        if hovered {
            painter.circle_stroke(
                pause_rect.center(),
                pause_size / 2.0 - 1.0,
                Stroke::new(2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 70)),
            );
        }
        let icon_color = if can_control {
            Color32::WHITE
        } else {
            Color32::from_rgb(168, 178, 204)
        };
        if paused {
            theme::play_icon(
                painter,
                pause_rect.center() + vec2(2.0, 0.0),
                icon_color,
                20.0,
            );
        } else {
            theme::pause_icon(painter, pause_rect.center(), icon_color, 22.0);
        }
        let response = response.on_hover_text(if paused { "Play" } else { "Pause" });
        let response = if can_control {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        if can_control && response.clicked() {
            action.commands.push(if paused {
                Command::Play
            } else {
                Command::Pause
            });
        }

        // Next.
        let next_rect = Rect::from_min_size(
            pos2(pause_rect.right() + 12.0, center_y - 22.0),
            vec2(104.0, 44.0),
        );
        let response = ui.interact(next_rect, ui.scope_id().with("next-track"), Sense::click());
        let hovered = can_control && response.hovered();
        theme::card(
            painter,
            next_rect,
            14.0,
            if hovered {
                theme::BUTTON_HOVER
            } else {
                theme::BUTTON
            },
            Some(if hovered {
                theme::STROKE_ACTIVE
            } else {
                theme::STROKE_BUTTON
            }),
        );
        let next_color = if can_control {
            Color32::from_rgb(230, 235, 247)
        } else {
            Color32::from_rgb(110, 120, 146)
        };
        theme::next_icon(
            painter,
            pos2(next_rect.left() + 26.0, next_rect.center().y),
            next_color,
            16.0,
        );
        theme::text(
            painter,
            pos2(next_rect.left() + 44.0, next_rect.center().y),
            Align2::LEFT_CENTER,
            "Next",
            theme::semi(14.0),
            next_color,
        );
        let response = response.on_hover_text("Next track");
        let response = if can_control {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        if can_control && response.clicked() {
            action.commands.push(Command::Next);
        }

        // Rating pills, right aligned.
        let rating = track.map(|t| t.rating).unwrap_or(0);
        let specs: [(&str, Rating, f32, bool); 3] = [
            ("Love", Rating::Love, 84.0, true),
            ("Ban", Rating::Ban, 76.0, false),
            ("Tired", Rating::Tired, 88.0, false),
        ];
        let mut x = inner.right() - (84.0 + 8.0 + 76.0 + 8.0 + 88.0);
        for (label, kind, width, has_heart) in specs {
            let button = Rect::from_min_size(pos2(x, center_y - 22.0), vec2(width, 44.0));
            x += width + 8.0;
            let active_value = match kind {
                Rating::Love => 1,
                Rating::Ban => 2,
                Rating::Tired => 3,
            };
            let active = rating == active_value;
            let response = ui.interact(button, ui.scope_id().with(("rate", label)), Sense::click());
            let hovered = can_control && response.hovered();
            let (fill, stroke, color) = match (active, kind) {
                (true, Rating::Love) => (theme::LOVED_BG, theme::LOVED_STROKE, theme::LOVED_TEXT),
                (true, Rating::Ban) => (theme::BANNED_BG, theme::BANNED_STROKE, theme::BANNED_TEXT),
                (true, Rating::Tired) => (theme::TIRED_BG, theme::TIRED_STROKE, theme::TIRED_TEXT),
                (false, _) if hovered => (theme::BUTTON_HOVER, theme::STROKE_ACTIVE, theme::TEXT),
                (false, _) => (
                    theme::BUTTON,
                    theme::STROKE_BUTTON,
                    if can_control {
                        Color32::from_rgb(230, 235, 247)
                    } else {
                        Color32::from_rgb(110, 120, 146)
                    },
                ),
            };
            theme::card(painter, button, 14.0, fill, Some(stroke));
            let font = theme::semi(13.0);
            if has_heart {
                let tw = theme::text_width(painter, label, &font);
                let content_w = 12.0 + 6.0 + tw;
                let start = button.center().x - content_w / 2.0;
                let heart_color = if !can_control {
                    color
                } else if active {
                    color
                } else {
                    theme::LOVED_HEART
                };
                theme::heart(
                    painter,
                    pos2(start + 6.0, button.center().y),
                    12.0,
                    heart_color,
                );
                theme::text(
                    painter,
                    pos2(start + 18.0, button.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    font,
                    color,
                );
            } else {
                theme::text(
                    painter,
                    button.center(),
                    Align2::CENTER_CENTER,
                    label,
                    font,
                    color,
                );
            }
            let response = response.on_hover_text(match kind {
                Rating::Love => "Love this track",
                Rating::Ban => "Ban this track",
                Rating::Tired => "Tired of this track",
            });
            let response = if can_control {
                response.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                response
            };
            if can_control && response.clicked() && !(kind == Rating::Love && rating == 1) {
                action.commands.push(Command::Rate {
                    rating: kind,
                    history_index: None,
                });
            }
        }
    }

    fn draw_volume(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: Rect,
        state: Option<&State>,
        action: &mut MainAction,
    ) {
        theme::card(painter, rect, 20.0, theme::CARD, Some(theme::STROKE_CARD));
        let center_y = rect.center().y;
        let enabled = state.is_some_and(|s| s.logged_in);
        let label_color = if enabled {
            theme::TEXT_SOFT
        } else {
            theme::TEXT_MUTED
        };
        theme::speaker_icon(
            painter,
            pos2(rect.left() + 24.0, center_y - 10.0),
            20.0,
            if enabled {
                Color32::from_rgb(152, 163, 189)
            } else {
                Color32::from_rgb(90, 100, 124)
            },
        );
        theme::text(
            painter,
            pos2(rect.left() + 52.0, center_y),
            Align2::LEFT_CENTER,
            "Volume",
            theme::semi(13.0),
            label_color,
        );

        let track_x = rect.left() + 140.0;
        let track_right = rect.right() - 24.0 - 96.0 - 16.0;
        let track_w = (track_right - track_x).max(60.0);
        let track = Rect::from_min_size(pos2(track_x, center_y - 3.0), vec2(track_w, 6.0));
        painter.rect_filled(track, 3.0, Color32::from_rgb(35, 44, 68));

        let slider = ui.interact(
            track.expand2(vec2(0.0, 14.0)),
            ui.scope_id().with("volume-slider"),
            Sense::click_and_drag(),
        );
        if enabled {
            let pointer = ui.input(|i| i.pointer.interact_pos());
            let clicked = slider.clicked();
            if slider.dragged() || clicked {
                if let Some(pos) = pointer {
                    let t = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0);
                    let volume = (-30.0 + t * 35.0).round() as i32;
                    if volume != self.volume {
                        self.volume = volume;
                        if clicked {
                            action.commands.push(Command::SetVolume { volume });
                        }
                    }
                }
            }
            if slider.drag_stopped() {
                action.commands.push(Command::SetVolume {
                    volume: self.volume,
                });
            }
        }

        let t = ((self.volume + 30) as f32 / 35.0).clamp(0.0, 1.0);
        if enabled && t > 0.0 {
            painter.rect_filled(
                Rect::from_min_size(
                    track.min,
                    vec2((track.width() * t).max(6.0), track.height()),
                ),
                3.0,
                theme::ACCENT,
            );
        }
        painter.circle_filled(
            pos2(track.left() + track.width() * t, center_y),
            8.0,
            if enabled {
                Color32::WHITE
            } else {
                Color32::from_rgb(140, 148, 170)
            },
        );
        theme::text(
            painter,
            pos2(rect.right() - 24.0, center_y),
            Align2::RIGHT_CENTER,
            format!("{} dB", self.volume),
            theme::semi(13.0),
            if enabled {
                Color32::from_rgb(230, 235, 247)
            } else {
                theme::TEXT_MUTED
            },
        );
    }

    fn draw_hint(&self, painter: &egui::Painter, rect: Rect) {
        if let Some(error) = &self.last_error {
            theme::card(
                painter,
                rect,
                20.0,
                theme::ERROR_BG,
                Some(theme::ERROR_STROKE),
            );
            theme::text(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 26.0),
                Align2::LEFT_CENTER,
                "Something went wrong",
                theme::semi(14.0),
                Color32::from_rgb(255, 179, 179),
            );
            let rows = (((rect.height() - 48.0 - 10.0) / 18.0).floor() as usize).max(1);
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 44.0),
                error,
                theme::regular(12.5),
                Color32::from_rgb(255, 154, 154),
                rect.width() - 48.0,
                rows,
                Some(18.0),
                0.0,
            );
        } else if let Some(notice) = &self.notice {
            theme::card(
                painter,
                rect,
                20.0,
                theme::GREEN_BG,
                Some(theme::GREEN_STROKE),
            );
            theme::text(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 26.0),
                Align2::LEFT_CENTER,
                "Done",
                theme::semi(13.0),
                theme::GREEN_TEXT,
            );
            let rows = (((rect.height() - 50.0) / 18.0).floor() as usize).max(1);
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 44.0),
                notice,
                theme::regular(12.5),
                theme::GREEN_TEXT,
                rect.width() - 48.0,
                rows,
                Some(18.0),
                0.0,
            );
        } else {
            theme::card(painter, rect, 20.0, theme::CARD, Some(theme::STROKE_CARD));
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 18.0),
                "Media keys work while Pianobox is open",
                theme::semi(14.0),
                Color32::from_rgb(230, 235, 247),
                rect.width() - 48.0,
                1,
                Some(20.0),
                0.0,
            );
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 46.0),
                "Play/Pause toggles playback. Next skips the track.",
                theme::regular(12.5),
                theme::TEXT_BODY,
                rect.width() - 48.0,
                1,
                Some(18.0),
                0.0,
            );
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 68.0),
                "Previous is off because pianobar has no previous-track command.",
                theme::regular(12.5),
                theme::TEXT_MUTED,
                rect.width() - 48.0,
                1,
                Some(18.0),
                0.0,
            );
        }
    }

    fn draw_queue(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: Rect,
        state: Option<&State>,
    ) {
        theme::card(painter, rect, 24.0, theme::CARD, Some(theme::STROKE_CARD));
        theme::text(
            painter,
            pos2(rect.left() + 24.0, rect.top() + 31.0),
            Align2::LEFT_CENTER,
            "Up Next",
            theme::bold(16.0),
            theme::TEXT_STRONG,
        );
        let queue: Vec<Track> = state.map(|s| s.queue.clone()).unwrap_or_default();
        let count = format!(
            "{} {}",
            queue.len(),
            if queue.len() == 1 { "track" } else { "tracks" }
        );
        theme::text(
            painter,
            pos2(rect.right() - 24.0, rect.top() + 31.0),
            Align2::RIGHT_CENTER,
            count,
            theme::regular(11.5),
            theme::TEXT_MUTED,
        );

        let footer_y = rect.bottom() - 74.0;
        theme::wrapped(
            painter,
            pos2(rect.left() + 24.0, footer_y),
            "Pandora adds more tracks as the station plays.",
            theme::regular(11.5),
            theme::TEXT_MUTED,
            rect.width() - 48.0,
            2,
            Some(17.0),
            0.0,
        );

        let list_rect = Rect::from_min_max(
            pos2(rect.left() + 8.0, rect.top() + 54.0),
            pos2(rect.right() - 8.0, footer_y - 8.0),
        );
        if queue.is_empty() {
            theme::text(
                painter,
                pos2(rect.left() + 24.0, list_rect.top() + 14.0),
                Align2::LEFT_CENTER,
                "Queue is empty.",
                theme::regular(12.0),
                theme::TEXT_MUTED,
            );
            return;
        }

        let step = 72.0;
        let content_h = queue.len() as f32 * step - 8.0;
        let max_scroll = (content_h - list_rect.height()).max(0.0);
        self.queue_scroll = Self::scroll_with_wheel(ui, list_rect, self.queue_scroll, max_scroll);

        let clip = painter.with_clip_rect(list_rect);
        for (index, track) in queue.iter().enumerate() {
            let item = Rect::from_min_size(
                pos2(
                    rect.left() + 16.0,
                    list_rect.top() + 2.0 + index as f32 * step - self.queue_scroll,
                ),
                vec2(rect.width() - 32.0, 64.0),
            );
            if !item.intersects(list_rect) {
                continue;
            }
            let active = index == 0;
            theme::card(
                &clip,
                item,
                16.0,
                if active {
                    theme::ITEM_ACTIVE
                } else {
                    theme::ITEM
                },
                Some(if active {
                    Color32::from_rgb(43, 55, 96)
                } else {
                    theme::STROKE_SOFT
                }),
            );
            let thumb = Rect::from_min_size(item.min + vec2(12.0, 12.0), Vec2::splat(40.0));
            match self.cover_texture(ui.ctx(), &track.cover_art) {
                Some(texture) => theme::image_rounded(&clip, thumb, 10.0, &texture),
                None => {
                    let colors = theme::THUMBS[index % theme::THUMBS.len()];
                    theme::gradient_rect(&clip, thumb, 10.0, &colors, Gradient::Vertical);
                }
            }
            let text_w = item.width() - 64.0 - 56.0;
            theme::wrapped(
                &clip,
                pos2(item.left() + 64.0, item.top() + 11.0),
                &track.title,
                theme::semi(14.0),
                theme::TEXT,
                text_w,
                1,
                Some(19.0),
                0.0,
            );
            let detail = format!("{} · {}", track.artist, track.album);
            theme::wrapped(
                &clip,
                pos2(item.left() + 64.0, item.top() + 34.0),
                &detail,
                theme::regular(11.0),
                theme::TEXT_DIM,
                text_w,
                1,
                Some(15.0),
                0.0,
            );
            theme::text(
                &clip,
                pos2(item.right() - 12.0, item.top() + 21.0),
                Align2::RIGHT_CENTER,
                format_time(track.duration),
                theme::regular(11.0),
                theme::TEXT_MUTED,
            );
        }
    }

    fn draw_history(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        rect: Rect,
        state: Option<&State>,
        action: &mut MainAction,
    ) {
        theme::card(painter, rect, 24.0, theme::CARD, Some(theme::STROKE_CARD));
        theme::text(
            painter,
            pos2(rect.left() + 24.0, rect.top() + 31.0),
            Align2::LEFT_CENTER,
            "History",
            theme::bold(16.0),
            theme::TEXT_STRONG,
        );
        let history: Vec<Track> = state.map(|s| s.history.clone()).unwrap_or_default();
        let count = format!(
            "{} {}",
            history.len(),
            if history.len() == 1 {
                "track"
            } else {
                "tracks"
            }
        );
        theme::text(
            painter,
            pos2(rect.right() - 24.0, rect.top() + 31.0),
            Align2::RIGHT_CENTER,
            count,
            theme::regular(11.5),
            theme::TEXT_MUTED,
        );
        let list_rect = Rect::from_min_max(
            pos2(rect.left() + 8.0, rect.top() + 56.0),
            pos2(rect.right() - 8.0, rect.bottom() - 8.0),
        );
        if history.is_empty() {
            theme::text(
                painter,
                pos2(rect.left() + 24.0, list_rect.top() + 14.0),
                Align2::LEFT_CENTER,
                "No history yet.",
                theme::regular(12.0),
                theme::TEXT_MUTED,
            );
            return;
        }

        let step = 66.0;
        let content_h = history.len() as f32 * step;
        let max_scroll = (content_h - list_rect.height()).max(0.0);
        self.history_scroll =
            Self::scroll_with_wheel(ui, list_rect, self.history_scroll, max_scroll);

        let can_control = state.is_some_and(|s| s.logged_in);
        let clip = painter.with_clip_rect(list_rect);
        for (index, track) in history.iter().enumerate() {
            let y = list_rect.top() + index as f32 * step - self.history_scroll;
            if y + step < list_rect.top() || y > list_rect.bottom() {
                continue;
            }
            let thumb = Rect::from_min_size(pos2(rect.left() + 24.0, y + 4.0), Vec2::splat(40.0));
            match self.cover_texture(ui.ctx(), &track.cover_art) {
                Some(texture) => theme::image_rounded(&clip, thumb, 10.0, &texture),
                None => {
                    let colors = theme::THUMBS[(index + 2) % theme::THUMBS.len()];
                    theme::gradient_rect(&clip, thumb, 10.0, &colors, Gradient::Vertical);
                }
            }
            let text_w = rect.width() - 76.0 - 24.0 - 46.0;
            theme::wrapped(
                &clip,
                pos2(rect.left() + 76.0, y + 2.0),
                &track.title,
                theme::semi(13.5),
                Color32::from_rgb(220, 227, 245),
                text_w,
                1,
                Some(18.0),
                0.0,
            );
            let detail = format!("{} · {}", track.artist, format_time(track.duration));
            theme::wrapped(
                &clip,
                pos2(rect.left() + 76.0, y + 24.0),
                &detail,
                theme::regular(11.0),
                theme::TEXT_MUTED,
                text_w,
                1,
                Some(15.0),
                0.0,
            );
            let loved = track.rating == 1;
            let love_rect = Rect::from_min_size(
                pos2(rect.right() - 52.0, y + 2.0),
                Vec2::splat(32.0),
            );
            let response = ui.interact(
                love_rect,
                ui.scope_id().with(("history-love", index)),
                Sense::click(),
            );
            let hovered = can_control && response.hovered();
            if hovered && !loved {
                clip.circle_filled(
                    love_rect.center(),
                    16.0,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 18),
                );
            }
            let heart_color = if loved {
                theme::LOVED_HEART
            } else if !can_control {
                theme::TEXT_DIM
            } else if hovered {
                theme::LOVED_TEXT
            } else {
                theme::TEXT_MUTED
            };
            theme::heart(&clip, love_rect.center(), 13.0, heart_color);
            let response = response.on_hover_text(if loved {
                "Loved"
            } else {
                "Love this track"
            });
            let response = if can_control {
                response.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                response
            };
            if can_control && response.clicked() && !loved {
                action.commands.push(Command::Rate {
                    rating: Rating::Love,
                    history_index: Some(index),
                });
            }
            if index + 1 < history.len() {
                clip.rect_filled(
                    Rect::from_min_size(
                        pos2(rect.left() + 24.0, y + step - 6.0),
                        vec2(rect.width() - 48.0, 1.0),
                    ),
                    0.0,
                    theme::DIVIDER,
                );
            }
        }
    }

    fn draw_lyrics_overlay(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        screen: Rect,
        state: Option<&State>,
    ) {
        if !self.lyrics_open {
            return;
        }
        let track = state.and_then(|state| state.track.clone());
        if let Some(track) = &track {
            self.ensure_lyrics(ui.ctx(), track);
        }
        let elapsed_ms = state
            .map(|state| state.playback.elapsed.max(0) as u64 * 1000)
            .unwrap_or(0);

        painter.rect_filled(
            screen,
            0.0,
            Color32::from_rgba_unmultiplied(4, 6, 12, 190),
        );
        let backdrop = ui.interact(
            screen,
            ui.scope_id().with("lyrics-backdrop"),
            Sense::click(),
        );

        let card = Rect::from_center_size(
            screen.center(),
            vec2(
                720.0_f32.min(screen.width() - 48.0),
                640.0_f32.min(screen.height() - 48.0),
            ),
        );
        theme::card(
            painter,
            card,
            24.0,
            theme::SIDEBAR,
            Some(theme::STROKE_CARD),
        );
        theme::text(
            painter,
            pos2(card.left() + 28.0, card.top() + 26.0),
            Align2::LEFT_TOP,
            "LYRICS",
            theme::semi(10.5),
            theme::TEXT_MUTED,
        );
        let title = track
            .as_ref()
            .map(|track| track.title.as_str())
            .unwrap_or("No track playing");
        theme::wrapped(
            painter,
            pos2(card.left() + 28.0, card.top() + 46.0),
            title,
            theme::bold(22.0),
            theme::TEXT_STRONG,
            card.width() - 220.0,
            1,
            Some(26.0),
            0.0,
        );
        let artist = track
            .as_ref()
            .map(|track| track.artist.as_str())
            .unwrap_or("");
        theme::text(
            painter,
            pos2(card.left() + 28.0, card.top() + 78.0),
            Align2::LEFT_TOP,
            artist,
            theme::regular(13.0),
            theme::TEXT_MUTED,
        );

        let mut close = false;
        let close_rect = Rect::from_min_size(
            pos2(card.right() - 100.0, card.top() + 24.0),
            vec2(72.0, 32.0),
        );
        let response = ui.interact(
            close_rect,
            ui.scope_id().with("lyrics-close"),
            Sense::click(),
        );
        let hovered = response.hovered();
        theme::card(
            painter,
            close_rect,
            10.0,
            if hovered {
                theme::BUTTON_HOVER
            } else {
                theme::BUTTON
            },
            Some(if hovered {
                theme::STROKE_ACTIVE
            } else {
                theme::STROKE_BUTTON
            }),
        );
        theme::text(
            painter,
            close_rect.center(),
            Align2::CENTER_CENTER,
            "Close",
            theme::semi(12.0),
            if hovered {
                theme::TEXT
            } else {
                theme::TEXT_SOFT
            },
        );
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.clicked() {
            close = true;
        }

        let has_timed = self.lyrics.as_ref().is_some_and(|lyrics| {
            matches!(&lyrics.status, LyricsStatus::Ready(lines) if lines.iter().any(|line| line.time_ms.is_some()))
        });
        if has_timed {
            let follow_rect = Rect::from_min_size(
                pos2(card.right() - 184.0, card.top() + 24.0),
                vec2(76.0, 32.0),
            );
            let follow = self.lyrics.as_ref().is_some_and(|lyrics| lyrics.follow);
            let response = ui.interact(
                follow_rect,
                ui.scope_id().with("lyrics-follow"),
                Sense::click(),
            );
            let hovered = response.hovered();
            theme::card(
                painter,
                follow_rect,
                10.0,
                if follow {
                    theme::ITEM_ACTIVE
                } else if hovered {
                    theme::BUTTON_HOVER
                } else {
                    theme::BUTTON
                },
                Some(if follow || hovered {
                    theme::STROKE_ACTIVE
                } else {
                    theme::STROKE_BUTTON
                }),
            );
            theme::text(
                painter,
                follow_rect.center(),
                Align2::CENTER_CENTER,
                if follow { "Following" } else { "Follow" },
                theme::semi(12.0),
                if follow {
                    theme::ACCENT_SOFT
                } else {
                    theme::TEXT_SOFT
                },
            );
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                if let Some(lyrics) = self.lyrics.as_mut() {
                    lyrics.follow = true;
                }
            }
        }

        painter.line_segment(
            [
                pos2(card.left() + 24.0, card.top() + 102.0),
                pos2(card.right() - 24.0, card.top() + 102.0),
            ],
            Stroke::new(1.0, theme::DIVIDER),
        );
        let viewport = Rect::from_min_max(
            pos2(card.left() + 24.0, card.top() + 116.0),
            pos2(card.right() - 24.0, card.bottom() - 24.0),
        );

        if track.is_none() {
            draw_lyrics_message(painter, viewport, "No track playing.");
        } else if let Some(lyrics) = self.lyrics.as_mut() {
            match &lyrics.status {
                LyricsStatus::Loading => {
                    draw_lyrics_message(painter, viewport, "Looking up lyrics...");
                }
                LyricsStatus::Unavailable(message) => {
                    draw_lyrics_message(painter, viewport, message);
                }
                LyricsStatus::Ready(lines) => {
                    let lines = lines.clone();
                    if lines.is_empty() {
                        draw_lyrics_message(painter, viewport, "No lyrics found.");
                    } else {
                        let active = active_lyric_line(&lines, elapsed_ms);
                        let wrap_w = (viewport.width() - 48.0).max(120.0);
                        let font_active = theme::semi(18.0);
                        let font_inactive = theme::regular(16.0);
                        let mut heights = Vec::with_capacity(lines.len());
                        for (index, line) in lines.iter().enumerate() {
                            let font = if Some(index) == active {
                                font_active.clone()
                            } else {
                                font_inactive.clone()
                            };
                            let galley = painter.layout(
                                line.text.clone(),
                                font,
                                Color32::WHITE,
                                wrap_w,
                            );
                            heights.push(galley.size().y + 16.0);
                        }
                        let total_h: f32 = heights.iter().sum();
                        let max_scroll = (total_h - viewport.height()).max(0.0);
                        let wheeled =
                            Self::scroll_with_wheel(ui, viewport, lyrics.scroll, max_scroll);
                        if (wheeled - lyrics.scroll).abs() > 0.01 {
                            lyrics.follow = false;
                        }
                        lyrics.scroll = wheeled;
                        if lyrics.follow
                            && let Some(active) = active
                        {
                            let before: f32 = heights[..active].iter().sum();
                            let target =
                                before + heights[active] / 2.0 - viewport.height() / 2.0;
                            lyrics.scroll = target.clamp(0.0, max_scroll);
                        }
                        let scroll = lyrics.scroll;
                        let clip = painter.with_clip_rect(viewport);
                        let mut y = viewport.top() - scroll;
                        for (index, line) in lines.iter().enumerate() {
                            let height = heights[index];
                            if y + height >= viewport.top() && y <= viewport.bottom() {
                                let is_active = Some(index) == active;
                                let font = if is_active {
                                    font_active.clone()
                                } else {
                                    font_inactive.clone()
                                };
                                let color = if is_active {
                                    theme::TEXT_STRONG
                                } else {
                                    theme::TEXT_BODY
                                };
                                let galley = clip.layout(
                                    line.text.clone(),
                                    font,
                                    color,
                                    wrap_w,
                                );
                                let x = viewport.center().x - galley.size().x / 2.0;
                                clip.galley(pos2(x, y + 8.0), galley, color);
                            }
                            y += height;
                        }
                    }
                }
            }
        } else {
            draw_lyrics_message(painter, viewport, "Looking up lyrics...");
        }

        let outside_click = backdrop.clicked()
            && ui
                .input(|input| input.pointer.interact_pos())
                .is_some_and(|pos| !card.contains(pos));
        if outside_click || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if close {
            self.lyrics_open = false;
        }
    }

    // ---------------------------------------------------------------- setup screen

    fn draw_setup(&mut self, ui: &mut egui::Ui) -> SetupAction {
        let painter = ui.painter().clone();
        let screen = ui.max_rect();
        painter.rect_filled(screen, 0.0, theme::BG);
        theme::glow(
            &painter,
            pos2(screen.right() - 200.0, screen.top() + 60.0),
            250.0,
            theme::ACCENT_GLOW,
            31,
        );
        theme::glow(
            &painter,
            pos2(screen.left() + 100.0, screen.bottom() - 80.0),
            220.0,
            theme::ACCENT_GLOW_BLUE,
            26,
        );

        // Brand in the top-left corner.
        theme::brand_tile(
            &painter,
            pos2(screen.left() + 40.0, screen.top() + 36.0),
            40.0,
        );
        theme::text(
            &painter,
            pos2(screen.left() + 92.0, screen.top() + 40.0),
            Align2::LEFT_TOP,
            "Pianobox",
            theme::bold(21.0),
            theme::TEXT_STRONG,
        );
        theme::text(
            &painter,
            pos2(screen.left() + 92.0, screen.top() + 68.0),
            Align2::LEFT_TOP,
            "for Pandora",
            theme::regular(12.0),
            theme::TEXT_MUTED,
        );

        let card_w = 620.0;
        let card_h = 532.0;
        let card_x = screen.center().x - card_w / 2.0;
        let card_y = screen.top() + ((screen.height() - (card_h + 56.0)) / 2.0).max(56.0);
        let card = Rect::from_min_size(pos2(card_x, card_y), vec2(card_w, card_h));
        theme::card(&painter, card, 28.0, theme::CARD, Some(theme::STROKE_CARD));
        // Soft glow inside the card, kept within its edges.
        painter.circle_filled(
            pos2(card.right() - 150.0, card.top() + 170.0),
            115.0,
            Color32::from_rgba_unmultiplied(107, 92, 255, 22),
        );

        let config_path_text = self.config_path.display().to_string();
        let Some(setup) = self.setup.as_mut() else {
            return SetupAction::None;
        };
        let mut action = SetupAction::None;

        theme::brand_tile(&painter, pos2(card.left() + 40.0, card.top() + 36.0), 48.0);
        theme::text(
            &painter,
            pos2(card.left() + 40.0, card.top() + 104.0),
            Align2::LEFT_TOP,
            "Connect to Pandora",
            theme::bold(28.0),
            theme::TEXT_STRONG,
        );
        theme::wrapped(
            &painter,
            pos2(card.left() + 40.0, card.top() + 148.0),
            "Pianobox logs in through pianobar. Enter your Pandora account to start listening.",
            theme::regular(14.0),
            theme::TEXT_BODY,
            540.0,
            2,
            Some(21.0),
            0.0,
        );

        // Cancel link, shown when a saved login already exists.
        if setup.can_cancel {
            let cancel_text = "Cancel";
            let font = theme::semi(13.0);
            let tw = theme::text_width(&painter, cancel_text, &font);
            let cancel_rect = Rect::from_min_size(
                pos2(card.right() - 40.0 - tw - 10.0, card.top() + 36.0),
                vec2(tw + 20.0, 28.0),
            );
            let response = ui.interact(
                cancel_rect,
                ui.scope_id().with("setup-cancel-link"),
                Sense::click(),
            );
            let hovered = response.hovered();
            theme::text(
                &painter,
                pos2(cancel_rect.center().x, cancel_rect.center().y),
                Align2::CENTER_CENTER,
                cancel_text,
                font,
                if hovered {
                    theme::ACCENT_SOFT
                } else {
                    theme::TEXT_SOFT
                },
            );
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                action = SetupAction::Cancel;
            }
        }

        // Email field.
        theme::text(
            &painter,
            pos2(card.left() + 40.0, card.top() + 204.0),
            Align2::LEFT_TOP,
            "Email",
            theme::semi(12.0),
            theme::TEXT_SOFT,
        );
        let email_rect = Rect::from_min_size(
            pos2(card.left() + 40.0, card.top() + 226.0),
            vec2(540.0, 48.0),
        );
        theme::card(
            &painter,
            email_rect,
            14.0,
            theme::INPUT,
            Some(theme::STROKE_INPUT),
        );
        let email_widget = Rect::from_min_size(
            pos2(email_rect.left() + 16.0, email_rect.center().y - 12.0),
            vec2(email_rect.width() - 32.0, 24.0),
        );
        let email_response = ui.put(
            email_widget,
            egui::TextEdit::singleline(&mut setup.user)
                .id(ui.scope_id().with("setup-email"))
                .font(theme::regular(15.0))
                .text_color(theme::TEXT)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .align(Align2::LEFT_CENTER)
                .hint_text("you@example.com"),
        );
        if email_response.has_focus() {
            painter.rect_stroke(
                email_rect,
                14.0,
                Stroke::new(1.5, theme::ACCENT),
                StrokeKind::Inside,
            );
        }
        let email_click = ui.interact(
            email_rect,
            ui.scope_id().with("setup-email-bg"),
            Sense::click(),
        );
        if email_click.clicked() {
            email_response.request_focus();
        }

        // Password field.
        theme::text(
            &painter,
            pos2(card.left() + 40.0, card.top() + 296.0),
            Align2::LEFT_TOP,
            "Password",
            theme::semi(12.0),
            theme::TEXT_SOFT,
        );
        let pass_rect = Rect::from_min_size(
            pos2(card.left() + 40.0, card.top() + 318.0),
            vec2(540.0, 48.0),
        );
        theme::card(
            &painter,
            pass_rect,
            14.0,
            theme::INPUT,
            Some(theme::STROKE_INPUT),
        );
        let pass_widget = Rect::from_min_size(
            pos2(pass_rect.left() + 16.0, pass_rect.center().y - 12.0),
            vec2(pass_rect.width() - 32.0, 24.0),
        );
        let pass_response = ui.put(
            pass_widget,
            egui::TextEdit::singleline(&mut setup.password)
                .id(ui.scope_id().with("setup-password"))
                .font(theme::regular(15.0))
                .text_color(theme::TEXT)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .align(Align2::LEFT_CENTER)
                .password(true)
                .hint_text("Password"),
        );
        if pass_response.has_focus() {
            painter.rect_stroke(
                pass_rect,
                14.0,
                Stroke::new(1.5, theme::ACCENT),
                StrokeKind::Inside,
            );
        }
        let pass_click = ui.interact(
            pass_rect,
            ui.scope_id().with("setup-password-bg"),
            Sense::click(),
        );
        if pass_click.clicked() {
            pass_response.request_focus();
        }

        if setup.focus {
            if setup.user.is_empty() {
                email_response.request_focus();
            } else {
                pass_response.request_focus();
            }
            setup.focus = false;
        }

        // Hint line, or the save error.
        let hint_rect = Rect::from_min_size(
            pos2(card.left() + 40.0, card.top() + 376.0),
            vec2(540.0, 18.0),
        );
        if let Some(error) = &setup.error {
            let r = theme::wrapped(
                &painter,
                pos2(hint_rect.left(), hint_rect.top()),
                error,
                theme::regular(12.0),
                theme::ERROR_TEXT,
                540.0,
                1,
                Some(17.0),
                0.0,
            );
            let response =
                ui.interact(hint_rect, ui.scope_id().with("setup-error"), Sense::hover());
            let _ = response.on_hover_text(error.as_str());
            let _ = r;
        } else {
            let hint = if setup.had_login {
                "Leave empty to keep a saved password."
            } else {
                "Stored only in your config file."
            };
            theme::wrapped(
                &painter,
                pos2(hint_rect.left(), hint_rect.top()),
                hint,
                theme::regular(12.0),
                theme::TEXT_MUTED,
                540.0,
                1,
                Some(17.0),
                0.0,
            );
        }

        // Primary button.
        let button_rect = Rect::from_min_size(
            pos2(card.left() + 40.0, card.top() + 404.0),
            vec2(540.0, 52.0),
        );
        let button_response = ui.interact(
            button_rect,
            ui.scope_id().with("setup-save"),
            Sense::click(),
        );
        let hovered = button_response.hovered();
        let stops: &[Color32] = if hovered {
            &theme::BUTTON_STOPS_HOVER
        } else {
            &theme::BUTTON_STOPS
        };
        theme::gradient_rect(&painter, button_rect, 16.0, stops, Gradient::Horizontal);
        theme::text(
            &painter,
            button_rect.center(),
            Align2::CENTER_CENTER,
            "Save and connect",
            theme::bold(15.0),
            Color32::from_rgb(11, 16, 32),
        );
        let button_response = button_response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if button_response.clicked() {
            action = SetupAction::Save;
        }

        // Config note.
        painter.rect_filled(
            Rect::from_min_size(
                pos2(card.left() + 40.0, card.top() + 478.0),
                vec2(540.0, 1.0),
            ),
            0.0,
            theme::DIVIDER,
        );
        let note = format!("Config file: {config_path_text} · private (mode 0600)");
        let note_rect = theme::wrapped(
            &painter,
            pos2(card.left() + 40.0, card.top() + 492.0),
            &note,
            theme::regular(11.5),
            theme::TEXT_MUTED,
            540.0,
            1,
            Some(16.0),
            0.0,
        );
        let _ = note_rect;

        theme::text(
            &painter,
            pos2(screen.center().x, card.bottom() + 16.0),
            Align2::CENTER_TOP,
            "Pianobox logs in with pianobar and stores the account in your local config file.",
            theme::regular(12.0),
            theme::TEXT_MUTED,
        );

        if action == SetupAction::None {
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                action = SetupAction::Save;
            } else if setup.can_cancel && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                action = SetupAction::Cancel;
            }
        }
        action
    }

    // ------------------------------------------------------------- compact player

    fn draw_compact(&mut self, ui: &egui::Ui, action: &mut CompactAction) {
        let painter = ui.painter().clone();
        let screen = ui.max_rect();
        painter.rect_filled(screen, 0.0, theme::BG);

        let base = screen.min;
        let card = Rect::from_min_size(
            base + vec2(8.0, 8.0),
            vec2((screen.width() - 16.0).max(320.0), 84.0),
        );
        theme::card(&painter, card, 22.0, theme::CARD, Some(theme::STROKE_CARD));

        let state = self.state.clone();
        let track = state.as_ref().and_then(|s| s.track.clone());
        let logged_in = state.as_ref().is_some_and(|s| s.logged_in);
        let has_track = track.is_some();
        let can_control = logged_in && has_track;
        let playing = state
            .as_ref()
            .is_some_and(|s| s.track.is_some() && !s.playback.paused);

        // Album art.
        let art = Rect::from_min_size(card.min + vec2(16.0, 18.0), Vec2::splat(48.0));
        let cover = track
            .as_ref()
            .and_then(|t| self.cover_texture(ui.ctx(), &t.cover_art));
        match cover {
            Some(texture) => theme::image_rounded(&painter, art, 12.0, &texture),
            None => {
                theme::gradient_rect(&painter, art, 12.0, &theme::ART_STOPS, Gradient::Vertical);
                let bars = [
                    (11.0, 30.0, 4.0, 10.0),
                    (17.0, 24.0, 4.0, 16.0),
                    (23.0, 20.0, 4.0, 20.0),
                    (29.0, 27.0, 4.0, 13.0),
                    (35.0, 23.0, 4.0, 17.0),
                ];
                for (bx, by, bw, bh) in bars {
                    painter.rect_filled(
                        Rect::from_min_size(pos2(art.left() + bx, art.top() + by), vec2(bw, bh)),
                        2.0,
                        Color32::from_rgba_unmultiplied(255, 255, 255, 230),
                    );
                }
            }
        }

        // Controls are right aligned, so a wider window still works.
        let full_rect = Rect::from_min_size(
            pos2(card.right() - 52.0, card.top() + 26.0),
            Vec2::splat(36.0),
        );
        let love_rect = Rect::from_min_size(
            pos2(full_rect.left() - 44.0, card.top() + 26.0),
            Vec2::splat(36.0),
        );
        let next_rect = Rect::from_min_size(
            pos2(love_rect.left() - 44.0, card.top() + 26.0),
            Vec2::splat(36.0),
        );
        let pause_rect = Rect::from_min_size(
            pos2(next_rect.left() - 44.0, card.top() + 26.0),
            Vec2::splat(36.0),
        );

        // Clicking the art or the title opens the full window.
        let expand_rect = Rect::from_min_max(
            pos2(card.left() + 12.0, card.top() + 12.0),
            pos2(pause_rect.left() - 10.0, card.top() + 72.0),
        );
        let expand_response = ui.interact(
            expand_rect,
            ui.scope_id().with("compact-expand"),
            Sense::click(),
        );
        let expand_response = expand_response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Open the full window");
        if expand_response.clicked() {
            action.expand = true;
        }

        let text_x = card.left() + 76.0;
        let text_w = (pause_rect.left() - 12.0 - text_x).max(60.0);
        let title = track
            .as_ref()
            .map(|t| t.title.as_str())
            .unwrap_or("Nothing playing");
        theme::wrapped(
            &painter,
            pos2(text_x, card.top() + 13.0),
            title,
            theme::semi(14.0),
            if has_track {
                theme::TEXT_STRONG
            } else {
                theme::TEXT_SOFT
            },
            text_w,
            1,
            Some(19.0),
            0.0,
        );
        let subtitle = match (&track, state.as_ref().and_then(|s| s.station.as_ref())) {
            (Some(track), _) => track.artist.clone(),
            (None, Some(station)) => station.name.clone(),
            (None, None) => "Waiting for the helper".to_owned(),
        };
        theme::wrapped(
            &painter,
            pos2(text_x, card.top() + 36.0),
            &subtitle,
            theme::regular(11.5),
            theme::TEXT_DIM,
            text_w,
            1,
            Some(16.0),
            0.0,
        );

        // Pause / Play.
        let response = ui.interact(
            pause_rect,
            ui.scope_id().with("compact-play"),
            Sense::click(),
        );
        let hovered = can_control && response.hovered();
        let stops: &[Color32] = if can_control {
            &theme::PLAY_STOPS
        } else {
            &theme::PLAY_STOPS_OFF
        };
        theme::gradient_rect(&painter, pause_rect, 18.0, stops, Gradient::Vertical);
        if hovered {
            painter.circle_stroke(
                pause_rect.center(),
                17.0,
                Stroke::new(2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 70)),
            );
        }
        let icon_color = if can_control {
            Color32::WHITE
        } else {
            Color32::from_rgb(168, 178, 204)
        };
        if playing {
            theme::pause_icon(&painter, pause_rect.center(), icon_color, 14.0);
        } else {
            theme::play_icon(
                &painter,
                pause_rect.center() + vec2(1.0, 0.0),
                icon_color,
                13.0,
            );
        }
        let response = response.on_hover_text(if playing { "Pause" } else { "Play" });
        let response = if can_control {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        if can_control && response.clicked() {
            action.commands.push(if playing {
                Command::Pause
            } else {
                Command::Play
            });
        }

        // Next.
        let response = ui.interact(
            next_rect,
            ui.scope_id().with("compact-next"),
            Sense::click(),
        );
        let hovered = can_control && response.hovered();
        theme::card(
            &painter,
            next_rect,
            12.0,
            if hovered {
                theme::BUTTON_HOVER
            } else {
                theme::BUTTON
            },
            Some(if hovered {
                theme::STROKE_ACTIVE
            } else {
                theme::STROKE_BUTTON
            }),
        );
        let next_color = if can_control {
            Color32::from_rgb(230, 235, 247)
        } else {
            Color32::from_rgb(110, 120, 146)
        };
        theme::next_icon(&painter, next_rect.center(), next_color, 12.0);
        let response = response.on_hover_text("Next track");
        let response = if can_control {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        if can_control && response.clicked() {
            action.commands.push(Command::Next);
        }

        // Love.
        let loved = track.as_ref().is_some_and(|t| t.rating == 1);
        let response = ui.interact(
            love_rect,
            ui.scope_id().with("compact-love"),
            Sense::click(),
        );
        let hovered = can_control && response.hovered();
        let (fill, stroke) = if loved {
            (theme::LOVED_BG, theme::LOVED_STROKE)
        } else if hovered {
            (theme::BUTTON_HOVER, theme::STROKE_ACTIVE)
        } else {
            (theme::BUTTON, theme::STROKE_BUTTON)
        };
        theme::card(&painter, love_rect, 12.0, fill, Some(stroke));
        let heart_color = if !can_control {
            Color32::from_rgb(110, 120, 146)
        } else if loved {
            theme::LOVED_TEXT
        } else {
            theme::LOVED_HEART
        };
        theme::heart(&painter, love_rect.center(), 15.0, heart_color);
        let response = response.on_hover_text(if loved { "Loved" } else { "Love this track" });
        let response = if can_control {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        if can_control && response.clicked() && !loved {
            action.commands.push(Command::Rate {
                rating: Rating::Love,
                history_index: None,
            });
        }

        // Open the full player.
        let response = ui.interact(
            full_rect,
            ui.scope_id().with("compact-full"),
            Sense::click(),
        );
        let hovered = response.hovered();
        theme::card(
            &painter,
            full_rect,
            12.0,
            if hovered {
                theme::BUTTON_HOVER
            } else {
                theme::BUTTON
            },
            Some(if hovered {
                theme::STROKE_ACTIVE
            } else {
                theme::STROKE_BUTTON
            }),
        );
        let full_color = if hovered {
            theme::ACCENT_SOFT
        } else {
            Color32::from_rgb(152, 163, 189)
        };
        expand_icon(&painter, full_rect.center(), 6.5, full_color);
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Open the full player");
        if response.clicked() {
            action.expand = true;
        }

        // Progress.
        let track_bar = Rect::from_min_size(
            pos2(card.left() + 16.0, card.top() + 74.0),
            vec2(card.width() - 32.0, 4.0),
        );
        painter.rect_filled(track_bar, 2.0, Color32::from_rgb(35, 44, 68));
        let playback = state.as_ref().map(|s| &s.playback);
        let duration = playback.map(|p| p.duration.max(0)).unwrap_or(0);
        let elapsed = playback.map(|p| p.elapsed.max(0)).unwrap_or(0);
        if has_track && duration > 0 && elapsed > 0 {
            let fraction = (elapsed as f32 / duration as f32).clamp(0.0, 1.0);
            let w = (track_bar.width() * fraction).max(4.0);
            painter.rect_filled(
                Rect::from_min_size(track_bar.min, vec2(w, track_bar.height())),
                2.0,
                theme::ACCENT,
            );
        }

        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            action.expand = true;
        }
    }
}

impl eframe::App for PianoboxApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "windows")]
        self.drain_media();
        self.drain_worker();
        let ctx = ui.ctx().clone();
        self.poll_covers(&ctx);
        self.poll_lyrics();

        if self.setup.is_some() {
            let action = self.draw_setup(ui);
            match action {
                SetupAction::Save => self.finish_setup(&ctx),
                SetupAction::Cancel => self.cancel_setup(&ctx),
                SetupAction::None => {}
            }
            return;
        }

        if self.compact {
            let mut action = CompactAction::default();
            self.draw_compact(ui, &mut action);
            for command in action.commands {
                self.send(command);
            }
            if action.expand {
                self.set_compact(false, &ctx);
            }
            return;
        }

        let mut action = MainAction::default();
        self.draw_main(ui, &mut action);
        for command in action.commands {
            self.send(command);
        }
        if action.open_setup {
            self.open_setup_from_running();
        }
        if action.open_lyrics {
            self.lyrics_open = true;
            self.lyrics = None;
            if let Some(track) = self.state.as_ref().and_then(|state| state.track.clone()) {
                self.ensure_lyrics(&ctx, &track);
            }
        }
        if action.compact {
            self.set_compact(true, &ctx);
        }
    }
}

impl Drop for PianoboxApp {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

fn expand_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let s = size;
    painter.line_segment([center + vec2(-s, s), center + vec2(s, -s)], stroke);
    painter.line_segment([center + vec2(s, -s), center + vec2(0.5, -s)], stroke);
    painter.line_segment([center + vec2(s, -s), center + vec2(s, -0.5)], stroke);
    painter.line_segment([center + vec2(-s, s), center + vec2(-0.5, s)], stroke);
    painter.line_segment([center + vec2(-s, s), center + vec2(-s, 0.5)], stroke);
}

fn gear_icon(painter: &egui::Painter, center: Pos2, color: Color32) {
    painter.circle_stroke(center, 4.0, Stroke::new(1.4, color));
    for i in 0..8 {
        let angle = i as f32 * std::f32::consts::TAU / 8.0;
        let dir = vec2(angle.cos(), angle.sin());
        painter.line_segment(
            [center + dir * 5.4, center + dir * 7.2],
            Stroke::new(1.5, color),
        );
    }
}

fn draw_album_art(painter: &egui::Painter, art: Rect) {
    let radius = (art.width() * 0.098).clamp(12.0, 22.0);
    theme::gradient_rect(painter, art, radius, &theme::ART_STOPS, Gradient::Vertical);

    // Soft highlights, kept inside the rounded shape.
    let c1 = pos2(
        art.left() + art.width() * 0.66,
        art.top() + art.height() * 0.42,
    );
    painter.circle_filled(
        c1,
        art.width() * 0.26,
        Color32::from_rgba_unmultiplied(255, 255, 255, 26),
    );
    let c2 = pos2(
        art.left() + art.width() * 0.24,
        art.top() + art.height() * 0.78,
    );
    painter.circle_filled(
        c2,
        art.width() * 0.17,
        Color32::from_rgba_unmultiplied(255, 255, 255, 20),
    );

    // Equalizer bars, like the brand mark.
    let heights = [0.143, 0.25, 0.339, 0.214, 0.259];
    let bar_w = art.width() * 0.0446;
    let gap = art.width() * 0.0357;
    let total = heights.len() as f32 * bar_w + (heights.len() - 1) as f32 * gap;
    let mut x = art.center().x - total / 2.0;
    let bottom = art.bottom() - art.height() * 0.125;
    for factor in heights {
        let height = art.height() * factor;
        let bar = Rect::from_min_size(pos2(x, bottom - height), vec2(bar_w, height));
        painter.rect_filled(
            bar,
            bar_w / 2.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, 235),
        );
        x += bar_w + gap;
    }
}

fn draw_rating_chip(painter: &egui::Painter, top_left: Pos2, rating: i32) -> Rect {
    // pianobar rating values: 0 none, 1 love, 2 ban, 3 tired.
    let (label, bg, stroke, color, heart) = match rating {
        1 => (
            "Loved",
            theme::LOVED_BG,
            theme::LOVED_STROKE,
            theme::LOVED_TEXT,
            true,
        ),
        2 => (
            "Banned",
            theme::BANNED_BG,
            theme::BANNED_STROKE,
            theme::BANNED_TEXT,
            false,
        ),
        3 => (
            "Tired",
            theme::TIRED_BG,
            theme::TIRED_STROKE,
            theme::TIRED_TEXT,
            false,
        ),
        _ => (
            "Not rated",
            theme::BUTTON,
            theme::STROKE_BUTTON,
            theme::TEXT_DIM,
            false,
        ),
    };
    let font = theme::semi(12.5);
    let tw = theme::text_width(painter, label, &font);
    let content_w = if heart { 12.0 + 6.0 + tw } else { tw };
    let width = (content_w + 44.0).max(110.0);
    let rect = Rect::from_min_size(top_left, vec2(width, 30.0));
    theme::card(painter, rect, 15.0, bg, Some(stroke));
    let start = rect.center().x - content_w / 2.0;
    if heart {
        theme::heart(painter, pos2(start + 6.0, rect.center().y), 12.0, color);
        theme::text(
            painter,
            pos2(start + 18.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            font,
            color,
        );
    } else {
        theme::text(
            painter,
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font,
            color,
        );
    }
    rect
}

const LRCLIB_BASE: &str = "https://lrclib.net/api";
const LYRICS_MAX_BYTES: u64 = 2 * 1024 * 1024;

fn draw_lyrics_message(painter: &egui::Painter, rect: Rect, message: &str) {
    theme::text(
        painter,
        rect.center(),
        Align2::CENTER_CENTER,
        message,
        theme::regular(14.0),
        theme::TEXT_MUTED,
    );
}

fn active_lyric_line(lines: &[LyricLine], elapsed_ms: u64) -> Option<usize> {
    let mut active = None;
    for (index, line) in lines.iter().enumerate() {
        let Some(time) = line.time_ms else {
            continue;
        };
        if time <= elapsed_ms {
            active = Some(index);
        } else {
            break;
        }
    }
    active
}

fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for &byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn lrclib_get(agent: &ureq::Agent, url: &str) -> Result<serde_json::Value, String> {
    let mut response = agent
        .get(url)
        .header(
            "User-Agent",
            "Pianobox/0.3.0 (https://github.com/jennraeross/pianobox)",
        )
        .call()
        .map_err(|error| error.to_string())?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(LYRICS_MAX_BYTES)
        .read_to_vec()
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

fn lyrics_from_record(value: &serde_json::Value) -> Option<Vec<LyricLine>> {
    if value.get("instrumental").and_then(serde_json::Value::as_bool) == Some(true) {
        return Some(vec![LyricLine {
            time_ms: None,
            text: "(Instrumental)".to_owned(),
        }]);
    }
    if let Some(synced) = value
        .get("syncedLyrics")
        .and_then(serde_json::Value::as_str)
    {
        let lines = parse_lrc(synced);
        if !lines.is_empty() {
            return Some(lines);
        }
    }
    if let Some(plain) = value
        .get("plainLyrics")
        .and_then(serde_json::Value::as_str)
    {
        let lines = plain_lyric_lines(plain);
        if !lines.is_empty() {
            return Some(lines);
        }
    }
    None
}

/// Look up lyrics on LRCLIB. Try an exact match first, then search.
fn fetch_lyrics(key: &LyricsKey) -> Result<Vec<LyricLine>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(12)))
        .build()
        .into();
    let mut url = format!(
        "{LRCLIB_BASE}/get?artist_name={}&track_name={}",
        encode_query(&key.artist),
        encode_query(&key.title)
    );
    if !key.album.is_empty() {
        url.push_str(&format!("&album_name={}", encode_query(&key.album)));
    }
    if key.duration > 0 {
        url.push_str(&format!("&duration={}", key.duration));
    }
    if let Ok(value) = lrclib_get(&agent, &url) {
        if let Some(lines) = lyrics_from_record(&value) {
            return Ok(lines);
        }
    }

    let search_url = format!(
        "{LRCLIB_BASE}/search?track_name={}&artist_name={}",
        encode_query(&key.title),
        encode_query(&key.artist)
    );
    let value = lrclib_get(&agent, &search_url)
        .map_err(|_| "Could not reach LRCLIB.".to_owned())?;
    let Some(items) = value.as_array() else {
        return Err("No lyrics found.".to_owned());
    };
    let mut best: Option<(u8, i64, Vec<LyricLine>)> = None;
    for item in items {
        let Some(lines) = lyrics_from_record(item) else {
            continue;
        };
        let rank = if lines.iter().any(|line| line.time_ms.is_some()) {
            0
        } else {
            1
        };
        let duration = item
            .get("duration")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0) as i64;
        let diff = if key.duration > 0 && duration > 0 {
            (duration - key.duration).abs()
        } else {
            0
        };
        let better = match &best {
            None => true,
            Some((best_rank, best_diff, _)) => {
                (rank, diff) < (*best_rank, *best_diff)
            }
        };
        if better {
            best = Some((rank, diff, lines));
        }
    }
    best.map(|(_, _, lines)| lines)
        .ok_or_else(|| "No lyrics found.".to_owned())
}

fn plain_lyric_lines(text: &str) -> Vec<LyricLine> {
    let mut lines: Vec<LyricLine> = text
        .lines()
        .map(|line| LyricLine {
            time_ms: None,
            text: line.trim_end().to_owned(),
        })
        .collect();
    while lines.first().is_some_and(|line| line.text.is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.text.is_empty()) {
        lines.pop();
    }
    lines
}

fn parse_lrc_time(tag: &str) -> Option<u64> {
    let mut parts = tag.split(':');
    let minutes: u64 = parts.next()?.trim().parse().ok()?;
    let seconds_part = parts.next()?;
    let (seconds_text, fraction_text) = match seconds_part.split_once('.') {
        Some((seconds, fraction)) => (seconds, Some(fraction)),
        None => match seconds_part.split_once(':') {
            Some((seconds, fraction)) => (seconds, Some(fraction)),
            None => (seconds_part, None),
        },
    };
    let seconds: u64 = seconds_text.trim().parse().ok()?;
    let fraction_ms = match fraction_text {
        Some(fraction) => {
            let digits: String = fraction.chars().filter(|c| c.is_ascii_digit()).take(3).collect();
            if digits.is_empty() {
                0
            } else {
                let value: u64 = digits.parse().ok()?;
                match digits.len() {
                    1 => value * 100,
                    2 => value * 10,
                    _ => value,
                }
            }
        }
        None => 0,
    };
    Some(minutes * 60_000 + seconds * 1000 + fraction_ms)
}

fn is_lrc_metadata(tag: &str) -> bool {
    let Some((key, _)) = tag.split_once(':') else {
        return false;
    };
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "ar" | "al" | "ti" | "au" | "by" | "length" | "re" | "ve" | "tool" | "encoding"
    )
}

fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut offset_ms: i64 = 0;
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut times = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else {
                break;
            };
            let tag = &stripped[..end];
            if let Some(time) = parse_lrc_time(tag) {
                times.push(time);
                rest = &stripped[end + 1..];
            } else if let Some(value) = tag.strip_prefix("offset:") {
                if let Ok(value) = value.trim().parse::<i64>() {
                    offset_ms = value;
                }
                rest = &stripped[end + 1..];
            } else if is_lrc_metadata(tag) {
                rest = &stripped[end + 1..];
            } else {
                break;
            }
        }
        let lyric = rest.trim();
        if times.is_empty() || lyric.is_empty() {
            continue;
        }
        for time in times {
            let time_ms = (time as i64 + offset_ms).max(0) as u64;
            lines.push(LyricLine {
                time_ms: Some(time_ms),
                text: lyric.to_owned(),
            });
        }
    }
    lines.sort_by_key(|line| line.time_ms.unwrap_or(0));
    lines
}

const COVER_PIXELS: u32 = 320;
const COVER_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Download and decode one cover image. Runs on a background thread.
fn fetch_cover(url: &str) -> Result<egui::ColorImage, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(12)))
        .build()
        .into();
    let mut response = agent.get(url).call().map_err(|error| error.to_string())?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(COVER_MAX_BYTES)
        .read_to_vec()
        .map_err(|error| error.to_string())?;
    let image = image::load_from_memory(&bytes).map_err(|error| error.to_string())?;
    let image = image.thumbnail(COVER_PIXELS, COVER_PIXELS).to_rgba8();
    let (width, height) = image.dimensions();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [width as usize, height as usize],
        image.as_raw(),
    ))
}

fn format_time(seconds: i64) -> String {
    let seconds = seconds.max(0);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
