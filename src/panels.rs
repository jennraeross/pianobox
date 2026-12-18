//! Sidebar panels and the Manage station card: search results, station
//! options, genres, rename, add music, shared station, delete confirm and
//! account settings.

use eframe::egui::{self, Align2, Color32, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use pianobox::control::{
    Command, GenreCategory, MusicKind, MusicMatch, Rating, SeedKind, Station, StationInfo,
    StationMode,
};

use crate::theme::{self, Gradient};

pub struct SearchState {
    pub query: String,
    pub results: Option<Vec<MusicMatch>>,
    pub searching: bool,
    pub submitting: bool,
    pub error: Option<String>,
    pub focus: bool,
}

impl SearchState {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            results: None,
            searching: false,
            submitting: false,
            error: None,
            focus: true,
        }
    }
}

pub struct QuickMixEntry {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

pub struct GenreState {
    pub categories: Option<Vec<GenreCategory>>,
    pub submitting: Option<String>,
    pub error: Option<String>,
}

pub struct ManageOpen {
    pub station_id: String,
    pub name: String,
    pub is_quickmix: bool,
}

pub struct ManageState {
    pub station_id: String,
    pub name: String,
    pub is_quickmix: bool,
    pub info: Option<StationInfo>,
    pub modes: Option<Vec<StationMode>>,
    pub busy: bool,
    pub error: Option<String>,
    pub scroll: f32,
}

impl ManageState {
    pub fn new(open: ManageOpen) -> Self {
        Self {
            station_id: open.station_id,
            name: open.name,
            is_quickmix: open.is_quickmix,
            info: None,
            modes: if open.is_quickmix {
                Some(Vec::new())
            } else {
                None
            },
            busy: false,
            error: None,
            scroll: 0.0,
        }
    }

    pub fn apply_info(&mut self, info: StationInfo) {
        if info.station_id == self.station_id {
            self.info = Some(info);
            self.busy = false;
            self.error = None;
        }
    }

    pub fn apply_modes(&mut self, station_id: &str, modes: Vec<StationMode>) {
        if station_id == self.station_id {
            self.modes = Some(modes);
            self.busy = false;
            self.error = None;
        }
    }

    pub fn set_error(&mut self, message: String) {
        self.error = Some(message);
        self.busy = false;
    }
}

pub enum SidebarPanel {
    Add(SearchState),
    Genres(GenreState),
    AddMusic {
        station_id: String,
        station_name: String,
        search: SearchState,
    },
    Menu {
        station_id: String,
        name: String,
        is_quickmix: bool,
    },
    QuickMix {
        stations: Vec<QuickMixEntry>,
        submitting: bool,
        error: Option<String>,
    },
    Rename {
        station_id: String,
        input: String,
        error: Option<String>,
        submitting: bool,
        focus: bool,
    },
    Shared {
        input: String,
        error: Option<String>,
        submitting: bool,
        focus: bool,
    },
    Delete {
        station_id: String,
        name: String,
        error: Option<String>,
        submitting: bool,
    },
    Account {
        username: Option<String>,
        explicit: Option<bool>,
        saving: bool,
        error: Option<String>,
    },
}

enum ButtonStyle {
    Primary,
    Normal,
    Danger,
}

pub fn draw_sidebar_panel(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    panel_slot: &mut Option<SidebarPanel>,
    stations: &[Station],
    scroll: &mut f32,
    commands: &mut Vec<Command>,
) -> Option<ManageOpen> {
    let Some(panel) = panel_slot.as_mut() else {
        return None;
    };
    let mut close = false;
    let mut switch_to: Option<SidebarPanel> = None;
    let mut open_manage: Option<ManageOpen> = None;

    match panel {
        SidebarPanel::Add(search) => {
            let result = draw_search_panel(
                ui,
                painter,
                rect,
                scroll,
                search,
                "ADD STATION",
                None,
                "Artist or song",
                "Adding...",
                true,
            );
            if result.search {
                commands.push(Command::SearchMusic {
                    query: search.query.trim().to_owned(),
                });
            }
            if let Some(item) = result.pick {
                search.submitting = true;
                commands.push(Command::CreateStationFromMusic {
                    music_id: item.music_id,
                });
            }
            if result.open_shared {
                switch_to = Some(SidebarPanel::Shared {
                    input: String::new(),
                    error: None,
                    submitting: false,
                    focus: true,
                });
            }
            if result.open_genres {
                switch_to = Some(SidebarPanel::Genres(GenreState {
                    categories: None,
                    submitting: None,
                    error: None,
                }));
                commands.push(Command::GetGenreStations);
            }
            if result.close && !search.submitting {
                close = true;
            }
        }
        SidebarPanel::Genres(genre) => {
            panel_heading(painter, rect, "GENRE STATIONS");
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 128.0),
                "Pick a genre to add as a station.",
                theme::regular(11.5),
                theme::TEXT_MUTED,
                192.0,
                2,
                Some(16.0),
                0.0,
            );
            let list_rect = Rect::from_min_max(
                pos2(rect.left() + 12.0, rect.top() + 166.0),
                pos2(rect.right() - 12.0, rect.bottom() - 116.0),
            );
            match &mut genre.categories {
                None => {
                    let message = if genre.error.is_some() {
                        "Could not load genres."
                    } else {
                        "Loading genres..."
                    };
                    theme::wrapped(
                        painter,
                        pos2(rect.left() + 24.0, list_rect.top() + 8.0),
                        message,
                        theme::regular(11.5),
                        theme::TEXT_MUTED,
                        192.0,
                        3,
                        Some(16.0),
                        0.0,
                    );
                }
                Some(categories) if categories.is_empty() => {
                    theme::wrapped(
                        painter,
                        pos2(rect.left() + 24.0, list_rect.top() + 8.0),
                        "No genre stations found.",
                        theme::regular(11.5),
                        theme::TEXT_MUTED,
                        192.0,
                        3,
                        Some(16.0),
                        0.0,
                    );
                }
                Some(categories) => {
                    let content_h: f32 = categories
                        .iter()
                        .map(|category| 26.0 + category.stations.len() as f32 * 46.0)
                        .sum();
                    let max_scroll = (content_h - list_rect.height()).max(0.0);
                    *scroll = scroll_with_wheel(ui, list_rect, *scroll, max_scroll);
                    let clip = painter.with_clip_rect(list_rect);
                    let mut y = list_rect.top() - *scroll;
                    for (ci, category) in categories.iter().enumerate() {
                        if y + 26.0 > list_rect.top() && y < list_rect.bottom() {
                            theme::text(
                                &clip,
                                pos2(rect.left() + 24.0, y + 8.0),
                                Align2::LEFT_CENTER,
                                category.name.to_uppercase(),
                                theme::semi(10.0),
                                theme::TEXT_MUTED,
                            );
                        }
                        y += 26.0;
                        for (si, station) in category.stations.iter().enumerate() {
                            let row =
                                Rect::from_min_size(pos2(rect.left() + 16.0, y), vec2(204.0, 42.0));
                            if !row.intersects(list_rect) {
                                y += 46.0;
                                continue;
                            }
                            let visible = row.intersect(list_rect);
                            let response = ui.interact(
                                visible,
                                ui.scope_id().with(("genre-row", ci, si)),
                                Sense::click(),
                            );
                            let enabled = genre.submitting.is_none();
                            let hovered = enabled && response.hovered();
                            let adding =
                                genre.submitting.as_deref() == Some(station.music_id.as_str());
                            theme::card(
                                &clip,
                                row,
                                12.0,
                                if hovered {
                                    theme::ITEM_ACTIVE
                                } else {
                                    theme::ITEM
                                },
                                Some(if hovered || adding {
                                    theme::STROKE_ACTIVE
                                } else {
                                    theme::STROKE_SOFT
                                }),
                            );
                            theme::wrapped(
                                &clip,
                                pos2(row.left() + 12.0, row.center().y - 9.0),
                                &station.name,
                                theme::semi(13.0),
                                if hovered {
                                    theme::TEXT_STRONG
                                } else {
                                    theme::TEXT
                                },
                                138.0,
                                1,
                                Some(17.0),
                                0.0,
                            );
                            theme::text(
                                &clip,
                                pos2(row.right() - 12.0, row.center().y),
                                Align2::RIGHT_CENTER,
                                if adding { "Adding..." } else { "Add" },
                                theme::semi(11.0),
                                if adding {
                                    theme::ACCENT_BRIGHT
                                } else {
                                    theme::ACCENT_SOFT
                                },
                            );
                            if enabled {
                                let response =
                                    response.on_hover_cursor(egui::CursorIcon::PointingHand);
                                if response.clicked() {
                                    genre.error = None;
                                    genre.submitting = Some(station.music_id.clone());
                                    commands.push(Command::CreateStationFromMusic {
                                        music_id: station.music_id.clone(),
                                    });
                                }
                            }
                            y += 46.0;
                        }
                    }
                }
            }
            let close_rect = Rect::from_min_size(
                pos2(rect.left() + 16.0, rect.bottom() - 58.0),
                vec2(204.0, 38.0),
            );
            if panel_button(
                ui,
                painter,
                close_rect,
                "genre-close",
                "Close",
                ButtonStyle::Normal,
                genre.submitting.is_none(),
            ) || (genre.submitting.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape)))
            {
                close = true;
            }
            if let Some(message) = &genre.error {
                panel_error(painter, rect, rect.bottom() - 100.0, message);
            }
        }
        SidebarPanel::AddMusic {
            station_id,
            station_name,
            search,
        } => {
            let subtitle = format!("to \"{station_name}\"");
            let result = draw_search_panel(
                ui,
                painter,
                rect,
                scroll,
                search,
                "ADD MUSIC",
                Some(&subtitle),
                "Artist or song",
                "Adding...",
                false,
            );
            if result.search {
                commands.push(Command::SearchMusic {
                    query: search.query.trim().to_owned(),
                });
            }
            if let Some(item) = result.pick {
                search.submitting = true;
                commands.push(Command::AddSeed {
                    station: station_id.clone(),
                    music_id: item.music_id,
                });
            }
            if result.close && !search.submitting {
                close = true;
            }
        }
        SidebarPanel::Menu {
            station_id,
            name,
            is_quickmix,
        } => {
            panel_heading(painter, rect, "STATION");
            let name_rect = theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 134.0),
                name,
                theme::semi(16.0),
                theme::TEXT_STRONG,
                192.0,
                2,
                Some(21.0),
                0.0,
            );
            let start_y = (name_rect.bottom() + 16.0).max(rect.top() + 186.0);
            let mut y = start_y;
            let button_rect =
                |y: f32| Rect::from_min_size(pos2(rect.left() + 16.0, y), vec2(204.0, 40.0));
            if panel_button(
                ui,
                painter,
                button_rect(y),
                "menu-manage",
                "Manage station",
                ButtonStyle::Normal,
                true,
            ) {
                open_manage = Some(ManageOpen {
                    station_id: station_id.clone(),
                    name: name.clone(),
                    is_quickmix: *is_quickmix,
                });
            }
            y += 48.0;
            if panel_button(
                ui,
                painter,
                button_rect(y),
                "menu-rename",
                "Rename",
                ButtonStyle::Normal,
                true,
            ) {
                switch_to = Some(SidebarPanel::Rename {
                    station_id: station_id.clone(),
                    input: name.clone(),
                    error: None,
                    submitting: false,
                    focus: true,
                });
            }
            y += 48.0;
            if panel_button(
                ui,
                painter,
                button_rect(y),
                "menu-add-music",
                "Add music",
                ButtonStyle::Normal,
                true,
            ) {
                switch_to = Some(SidebarPanel::AddMusic {
                    station_id: station_id.clone(),
                    station_name: name.clone(),
                    search: SearchState::new(),
                });
            }
            y += 48.0;
            if *is_quickmix {
                if panel_button(
                    ui,
                    painter,
                    button_rect(y),
                    "menu-quickmix",
                    "Edit QuickMix",
                    ButtonStyle::Normal,
                    true,
                ) {
                    switch_to = Some(SidebarPanel::QuickMix {
                        stations: stations
                            .iter()
                            .filter(|station| !station.is_quickmix)
                            .map(|station| QuickMixEntry {
                                id: station.id.clone(),
                                name: station.name.clone(),
                                enabled: station.use_quickmix,
                            })
                            .collect(),
                        submitting: false,
                        error: None,
                    });
                }
                y += 48.0;
            }
            if panel_button(
                ui,
                painter,
                button_rect(y),
                "menu-delete",
                "Delete station",
                ButtonStyle::Danger,
                true,
            ) {
                switch_to = Some(SidebarPanel::Delete {
                    station_id: station_id.clone(),
                    name: name.clone(),
                    error: None,
                    submitting: false,
                });
            }
            y += 48.0;
            if panel_button(
                ui,
                painter,
                button_rect(y),
                "menu-close",
                "Close",
                ButtonStyle::Normal,
                true,
            ) {
                close = true;
            }
        }
        SidebarPanel::QuickMix {
            stations: entries,
            submitting,
            error,
        } => {
            panel_heading(painter, rect, "QUICKMIX STATIONS");
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 128.0),
                "Pick stations to mix into QuickMix.",
                theme::regular(11.5),
                theme::TEXT_MUTED,
                192.0,
                2,
                Some(16.0),
                0.0,
            );
            let list_rect = Rect::from_min_max(
                pos2(rect.left() + 12.0, rect.top() + 166.0),
                pos2(rect.right() - 12.0, rect.bottom() - 108.0),
            );
            if entries.is_empty() {
                theme::wrapped(
                    painter,
                    pos2(rect.left() + 24.0, list_rect.top() + 8.0),
                    "No stations to add to QuickMix yet.",
                    theme::regular(11.5),
                    theme::TEXT_MUTED,
                    192.0,
                    3,
                    Some(16.0),
                    0.0,
                );
            } else {
                let step = 46.0;
                let content_h = entries.len() as f32 * step;
                let max_scroll = (content_h - list_rect.height()).max(0.0);
                *scroll = scroll_with_wheel(ui, list_rect, *scroll, max_scroll);
                let clip = painter.with_clip_rect(list_rect);
                for (index, entry) in entries.iter_mut().enumerate() {
                    let row = Rect::from_min_size(
                        pos2(
                            rect.left() + 16.0,
                            list_rect.top() + index as f32 * step - *scroll,
                        ),
                        vec2(204.0, 42.0),
                    );
                    if !row.intersects(list_rect) {
                        continue;
                    }
                    let visible = row.intersect(list_rect);
                    let response = ui.interact(
                        visible,
                        ui.scope_id().with(("quickmix-row", index)),
                        Sense::click(),
                    );
                    let enabled = !*submitting;
                    let hovered = enabled && response.hovered();
                    theme::card(
                        &clip,
                        row,
                        12.0,
                        if entry.enabled {
                            Color32::from_rgb(29, 39, 66)
                        } else if hovered {
                            theme::ITEM_ACTIVE
                        } else {
                            theme::ITEM
                        },
                        Some(if entry.enabled || hovered {
                            theme::STROKE_ACTIVE
                        } else {
                            theme::STROKE_SOFT
                        }),
                    );
                    theme::wrapped(
                        &clip,
                        pos2(row.left() + 12.0, row.center().y - 9.0),
                        &entry.name,
                        theme::semi(13.0),
                        if entry.enabled {
                            theme::TEXT_STRONG
                        } else {
                            theme::TEXT
                        },
                        134.0,
                        1,
                        Some(17.0),
                        0.0,
                    );
                    let pill = Rect::from_min_size(
                        pos2(row.right() - 56.0, row.center().y - 12.0),
                        vec2(44.0, 24.0),
                    );
                    if entry.enabled {
                        theme::gradient_rect(
                            &clip,
                            pill,
                            12.0,
                            &theme::BUTTON_STOPS,
                            Gradient::Horizontal,
                        );
                        theme::text(
                            &clip,
                            pill.center(),
                            Align2::CENTER_CENTER,
                            "On",
                            theme::bold(11.0),
                            Color32::from_rgb(11, 16, 32),
                        );
                    } else {
                        theme::card(&clip, pill, 12.0, theme::BUTTON, Some(theme::STROKE_BUTTON));
                        theme::text(
                            &clip,
                            pill.center(),
                            Align2::CENTER_CENTER,
                            "Off",
                            theme::semi(11.0),
                            theme::TEXT_MUTED,
                        );
                    }
                    if enabled {
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            entry.enabled = !entry.enabled;
                        }
                    }
                }
            }
            let button_y = rect.bottom() - 96.0;
            let save_rect =
                Rect::from_min_size(pos2(rect.left() + 16.0, button_y), vec2(98.0, 38.0));
            let close_rect =
                Rect::from_min_size(pos2(rect.left() + 122.0, button_y), vec2(98.0, 38.0));
            let can_save = !*submitting;
            let save_clicked = panel_button(
                ui,
                painter,
                save_rect,
                "quickmix-save",
                if *submitting { "Saving..." } else { "Save" },
                ButtonStyle::Primary,
                can_save,
            );
            if can_save && save_clicked {
                *error = None;
                *submitting = true;
                commands.push(Command::SetQuickMix {
                    stations: entries
                        .iter()
                        .filter(|entry| entry.enabled)
                        .map(|entry| entry.id.clone())
                        .collect(),
                });
            }
            if panel_button(
                ui,
                painter,
                close_rect,
                "quickmix-close",
                "Close",
                ButtonStyle::Normal,
                !*submitting,
            ) || (!*submitting && ui.input(|i| i.key_pressed(egui::Key::Escape)))
            {
                close = true;
            }
            if let Some(message) = error {
                panel_error(painter, rect, button_y + 44.0, message);
            }
        }
        SidebarPanel::Rename {
            station_id,
            input,
            error,
            submitting,
            focus,
        } => {
            panel_heading(painter, rect, "RENAME STATION");
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 128.0),
                "Enter a new name for this station.",
                theme::regular(11.5),
                theme::TEXT_MUTED,
                192.0,
                2,
                Some(16.0),
                0.0,
            );
            let input_rect = Rect::from_min_size(
                pos2(rect.left() + 16.0, rect.top() + 168.0),
                vec2(204.0, 42.0),
            );
            let field = panel_input(
                ui,
                painter,
                input_rect,
                "rename-input",
                input,
                "Station name",
                focus,
                false,
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let button_y = input_rect.bottom() + 10.0;
            let submit_rect =
                Rect::from_min_size(pos2(rect.left() + 16.0, button_y), vec2(98.0, 38.0));
            let cancel_rect =
                Rect::from_min_size(pos2(rect.left() + 122.0, button_y), vec2(98.0, 38.0));
            let can_submit = !*submitting && !input.trim().is_empty();
            let submit_clicked = panel_button(
                ui,
                painter,
                submit_rect,
                "rename-submit",
                if *submitting { "Renaming..." } else { "Rename" },
                ButtonStyle::Primary,
                can_submit,
            );
            if can_submit && (submit_clicked || enter) {
                *error = None;
                *submitting = true;
                commands.push(Command::RenameStation {
                    station: station_id.clone(),
                    name: input.trim().to_owned(),
                });
            }
            if panel_button(
                ui,
                painter,
                cancel_rect,
                "rename-cancel",
                "Cancel",
                ButtonStyle::Normal,
                !*submitting,
            ) || (!*submitting && ui.input(|i| i.key_pressed(egui::Key::Escape)))
            {
                close = true;
            }
            if let Some(message) = error {
                panel_error(painter, rect, button_y + 50.0, message);
            }
        }
        SidebarPanel::Shared {
            input,
            error,
            submitting,
            focus,
        } => {
            panel_heading(painter, rect, "ADD BY STATION ID");
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 128.0),
                "Paste the digits of a shared Pandora station ID.",
                theme::regular(11.5),
                theme::TEXT_MUTED,
                192.0,
                2,
                Some(16.0),
                0.0,
            );
            let input_rect = Rect::from_min_size(
                pos2(rect.left() + 16.0, rect.top() + 174.0),
                vec2(204.0, 42.0),
            );
            let field = panel_input(
                ui,
                painter,
                input_rect,
                "shared-input",
                input,
                "Station ID",
                focus,
                true,
            );
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let button_y = input_rect.bottom() + 10.0;
            let submit_rect =
                Rect::from_min_size(pos2(rect.left() + 16.0, button_y), vec2(98.0, 38.0));
            let cancel_rect =
                Rect::from_min_size(pos2(rect.left() + 122.0, button_y), vec2(98.0, 38.0));
            let can_submit = !*submitting && !input.trim().is_empty();
            let submit_clicked = panel_button(
                ui,
                painter,
                submit_rect,
                "shared-submit",
                if *submitting { "Adding..." } else { "Add" },
                ButtonStyle::Primary,
                can_submit,
            );
            if can_submit && (submit_clicked || enter) {
                *error = None;
                *submitting = true;
                commands.push(Command::AddSharedStation {
                    station_id: input.trim().to_owned(),
                });
            }
            if panel_button(
                ui,
                painter,
                cancel_rect,
                "shared-cancel",
                "Cancel",
                ButtonStyle::Normal,
                !*submitting,
            ) || (!*submitting && ui.input(|i| i.key_pressed(egui::Key::Escape)))
            {
                close = true;
            }
            if let Some(message) = error {
                panel_error(painter, rect, button_y + 50.0, message);
            }
        }
        SidebarPanel::Delete {
            station_id,
            name,
            error,
            submitting,
        } => {
            panel_heading(painter, rect, "DELETE STATION");
            let title = format!("Delete \"{name}\"?");
            let title_rect = theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 136.0),
                &title,
                theme::semi(15.0),
                theme::TEXT_STRONG,
                192.0,
                2,
                Some(20.0),
                0.0,
            );
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, title_rect.bottom() + 8.0),
                "This removes the station from your Pandora account.",
                theme::regular(11.5),
                theme::TEXT_MUTED,
                192.0,
                3,
                Some(16.0),
                0.0,
            );
            let delete_rect = Rect::from_min_size(
                pos2(rect.left() + 16.0, rect.top() + 238.0),
                vec2(98.0, 38.0),
            );
            let cancel_rect = Rect::from_min_size(
                pos2(rect.left() + 122.0, rect.top() + 238.0),
                vec2(98.0, 38.0),
            );
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let delete_clicked = panel_button(
                ui,
                painter,
                delete_rect,
                "delete-station-confirm",
                if *submitting { "Deleting..." } else { "Delete" },
                ButtonStyle::Danger,
                !*submitting,
            );
            if !*submitting && (enter || delete_clicked) {
                *error = None;
                *submitting = true;
                commands.push(Command::DeleteStation {
                    station: station_id.clone(),
                });
            }
            if panel_button(
                ui,
                painter,
                cancel_rect,
                "delete-station-cancel",
                "Cancel",
                ButtonStyle::Normal,
                !*submitting,
            ) || (!*submitting && ui.input(|i| i.key_pressed(egui::Key::Escape)))
            {
                close = true;
            }
            if let Some(message) = error {
                panel_error(painter, rect, rect.top() + 290.0, message);
            }
        }
        SidebarPanel::Account {
            username,
            explicit,
            saving,
            error,
        } => {
            panel_heading(painter, rect, "ACCOUNT");
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 134.0),
                "SIGNED IN AS",
                theme::semi(10.0),
                theme::TEXT_MUTED,
                192.0,
                1,
                Some(13.0),
                1.0,
            );
            let email = username.as_deref().unwrap_or("Loading account...");
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 152.0),
                email,
                theme::medium(13.5),
                if username.is_some() {
                    theme::TEXT
                } else {
                    theme::TEXT_MUTED
                },
                192.0,
                2,
                Some(18.0),
                0.0,
            );
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 212.0),
                "EXPLICIT CONTENT FILTER",
                theme::semi(10.0),
                theme::TEXT_MUTED,
                192.0,
                1,
                Some(13.0),
                1.0,
            );
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, rect.top() + 230.0),
                "Hides explicit songs from stations.",
                theme::regular(11.5),
                theme::TEXT_MUTED,
                192.0,
                2,
                Some(16.0),
                0.0,
            );
            let toggle_rect = Rect::from_min_size(
                pos2(rect.left() + 16.0, rect.top() + 276.0),
                vec2(204.0, 40.0),
            );
            let label = if *saving {
                "Saving..."
            } else if *explicit == Some(true) {
                "Explicit filter: On"
            } else if *explicit == Some(false) {
                "Explicit filter: Off"
            } else {
                "Loading..."
            };
            let enabled = explicit.is_some() && !*saving;
            if panel_button(
                ui,
                painter,
                toggle_rect,
                "account-toggle",
                label,
                ButtonStyle::Normal,
                enabled,
            ) {
                if let Some(current) = *explicit {
                    *saving = true;
                    *error = None;
                    commands.push(Command::SetSettings {
                        explicit_content_filter: !current,
                    });
                }
            }
            if let Some(message) = error {
                panel_error(painter, rect, rect.top() + 328.0, message);
            }
            let close_rect = Rect::from_min_size(
                pos2(rect.left() + 16.0, rect.top() + 384.0),
                vec2(204.0, 40.0),
            );
            if panel_button(
                ui,
                painter,
                close_rect,
                "account-close",
                "Close",
                ButtonStyle::Normal,
                true,
            ) || ui.input(|i| i.key_pressed(egui::Key::Escape))
            {
                close = true;
            }
        }
    }

    if close {
        *panel_slot = None;
    }
    if let Some(next) = switch_to {
        *panel_slot = Some(next);
        *scroll = 0.0;
    }
    open_manage
}

pub fn draw_manage_overlay(
    ui: &egui::Ui,
    painter: &egui::Painter,
    screen: Rect,
    manage_slot: &mut Option<ManageState>,
    commands: &mut Vec<Command>,
) {
    let Some(manage) = manage_slot.as_mut() else {
        return;
    };
    painter.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(4, 6, 12, 180));
    ui.interact(
        screen,
        ui.scope_id().with("manage-backdrop"),
        Sense::click(),
    );

    let card = Rect::from_center_size(
        screen.center(),
        vec2(
            560.0_f32.min(screen.width() - 48.0),
            560.0_f32.min(screen.height() - 48.0),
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
        "MANAGE STATION",
        theme::semi(10.5),
        theme::TEXT_MUTED,
    );
    theme::wrapped(
        painter,
        pos2(card.left() + 28.0, card.top() + 46.0),
        &manage.name,
        theme::bold(22.0),
        theme::TEXT_STRONG,
        card.width() - 170.0,
        2,
        Some(26.0),
        0.0,
    );
    let close_rect = Rect::from_min_size(
        pos2(card.right() - 100.0, card.top() + 24.0),
        vec2(72.0, 32.0),
    );
    let close_clicked = panel_button(
        ui,
        painter,
        close_rect,
        "manage-close",
        "Close",
        ButtonStyle::Normal,
        true,
    );
    painter.line_segment(
        [
            pos2(card.left() + 24.0, card.top() + 102.0),
            pos2(card.right() - 24.0, card.top() + 102.0),
        ],
        Stroke::new(1.0, theme::DIVIDER),
    );

    let content = Rect::from_min_max(
        pos2(card.left() + 24.0, card.top() + 116.0),
        pos2(card.right() - 24.0, card.bottom() - 68.0),
    );
    let info = manage.info.clone();
    let modes = manage.modes.clone();
    let station_id = manage.station_id.clone();
    let is_quickmix = manage.is_quickmix;
    let busy = manage.busy;

    let mut content_h = 0.0_f32;
    if let Some(info) = &info {
        content_h += 28.0
            + 22.0
            + if info.artists.is_empty() {
                26.0
            } else {
                info.artists.len() as f32 * 46.0
            };
        content_h += 8.0
            + 22.0
            + if info.songs.is_empty() {
                26.0
            } else {
                info.songs.len() as f32 * 46.0
            };
        content_h += 16.0
            + 28.0
            + if info.feedback.is_empty() {
                26.0
            } else {
                info.feedback.len() as f32 * 46.0
            };
    } else {
        content_h = 32.0;
    }
    if !is_quickmix {
        content_h += 16.0 + 28.0;
        content_h += match &modes {
            None => 26.0,
            Some(list) if list.is_empty() => 26.0,
            Some(list) => list.len() as f32 * 58.0,
        };
    }
    let max_scroll = (content_h - content.height()).max(0.0);
    manage.scroll = scroll_with_wheel(ui, content, manage.scroll, max_scroll);
    let scroll = manage.scroll;
    let clip = painter.with_clip_rect(content);
    let mut y = content.top() - scroll;
    let mut action: Option<Command> = None;
    let text_x = content.left() + 4.0;
    let row_left = content.left() + 4.0;
    let row_w = content.width() - 8.0;

    match &info {
        None => {
            theme::wrapped(
                &clip,
                pos2(text_x, y + 2.0),
                "Loading station...",
                theme::regular(11.5),
                theme::TEXT_MUTED,
                row_w,
                2,
                Some(16.0),
                0.0,
            );
        }
        Some(info) => {
            manage_heading(&clip, text_x, y, "SEEDS");
            y += 28.0;
            manage_heading(&clip, text_x, y, "ARTIST SEEDS");
            y += 22.0;
            if info.artists.is_empty() {
                manage_empty(&clip, text_x, row_w, y, "No artist seeds.");
                y += 26.0;
            } else {
                for (index, seed) in info.artists.iter().enumerate() {
                    let row = Rect::from_min_size(pos2(row_left, y), vec2(row_w, 42.0));
                    if row.top() < content.top() || row.bottom() > content.bottom() {
                        y += 46.0;
                        continue;
                    }
                    theme::card(&clip, row, 12.0, theme::ITEM, Some(theme::STROKE_SOFT));
                    theme::wrapped(
                        &clip,
                        pos2(row.left() + 14.0, row.top() + 5.0),
                        &seed.name,
                        theme::semi(13.0),
                        theme::TEXT,
                        row.width() - 102.0,
                        1,
                        Some(17.0),
                        0.0,
                    );
                    theme::wrapped(
                        &clip,
                        pos2(row.left() + 14.0, row.top() + 24.0),
                        "Artist seed",
                        theme::regular(10.5),
                        theme::TEXT_MUTED,
                        row.width() - 102.0,
                        1,
                        Some(13.0),
                        0.0,
                    );
                    let remove_rect = Rect::from_min_size(
                        pos2(row.right() - 76.0, row.center().y - 14.0),
                        vec2(64.0, 28.0),
                    );
                    if panel_button(
                        ui,
                        &clip,
                        remove_rect,
                        &format!("manage-remove-artist-{index}"),
                        "Remove",
                        ButtonStyle::Normal,
                        !busy,
                    ) {
                        action = Some(Command::DeleteSeed {
                            station: station_id.clone(),
                            kind: SeedKind::Artist,
                            seed_id: seed.seed_id.clone(),
                        });
                    }
                    y += 46.0;
                }
            }
            y += 8.0;
            manage_heading(&clip, text_x, y, "SONG SEEDS");
            y += 22.0;
            if info.songs.is_empty() {
                manage_empty(&clip, text_x, row_w, y, "No song seeds.");
                y += 26.0;
            } else {
                for (index, seed) in info.songs.iter().enumerate() {
                    let row = Rect::from_min_size(pos2(row_left, y), vec2(row_w, 42.0));
                    if row.top() < content.top() || row.bottom() > content.bottom() {
                        y += 46.0;
                        continue;
                    }
                    theme::card(&clip, row, 12.0, theme::ITEM, Some(theme::STROKE_SOFT));
                    theme::wrapped(
                        &clip,
                        pos2(row.left() + 14.0, row.top() + 5.0),
                        &seed.title,
                        theme::semi(13.0),
                        theme::TEXT,
                        row.width() - 102.0,
                        1,
                        Some(17.0),
                        0.0,
                    );
                    let detail = if seed.artist.is_empty() {
                        "Song seed".to_owned()
                    } else {
                        format!("Song seed · {}", seed.artist)
                    };
                    theme::wrapped(
                        &clip,
                        pos2(row.left() + 14.0, row.top() + 24.0),
                        &detail,
                        theme::regular(10.5),
                        theme::TEXT_MUTED,
                        row.width() - 102.0,
                        1,
                        Some(13.0),
                        0.0,
                    );
                    let remove_rect = Rect::from_min_size(
                        pos2(row.right() - 76.0, row.center().y - 14.0),
                        vec2(64.0, 28.0),
                    );
                    if panel_button(
                        ui,
                        &clip,
                        remove_rect,
                        &format!("manage-remove-song-{index}"),
                        "Remove",
                        ButtonStyle::Normal,
                        !busy,
                    ) {
                        action = Some(Command::DeleteSeed {
                            station: station_id.clone(),
                            kind: SeedKind::Song,
                            seed_id: seed.seed_id.clone(),
                        });
                    }
                    y += 46.0;
                }
            }
            y += 16.0;
            manage_heading(&clip, text_x, y, "FEEDBACK");
            y += 28.0;
            if info.feedback.is_empty() {
                manage_empty(&clip, text_x, row_w, y, "No feedback yet.");
                y += 26.0;
            } else {
                for (index, item) in info.feedback.iter().enumerate() {
                    let row = Rect::from_min_size(pos2(row_left, y), vec2(row_w, 42.0));
                    if row.top() < content.top() || row.bottom() > content.bottom() {
                        y += 46.0;
                        continue;
                    }
                    theme::card(&clip, row, 12.0, theme::ITEM, Some(theme::STROKE_SOFT));
                    theme::wrapped(
                        &clip,
                        pos2(row.left() + 14.0, row.top() + 5.0),
                        &item.title,
                        theme::semi(13.0),
                        theme::TEXT,
                        row.width() - 102.0,
                        1,
                        Some(17.0),
                        0.0,
                    );
                    let (label, color) = match item.rating {
                        Rating::Love => ("Thumbs up", theme::LOVED_TEXT),
                        Rating::Ban => ("Thumbs down", theme::BANNED_TEXT),
                        Rating::Tired => ("Shelf", theme::TIRED_TEXT),
                    };
                    let detail = if item.artist.is_empty() {
                        label.to_owned()
                    } else {
                        format!("{} · {}", label, item.artist)
                    };
                    theme::wrapped(
                        &clip,
                        pos2(row.left() + 14.0, row.top() + 24.0),
                        &detail,
                        theme::regular(10.5),
                        color,
                        row.width() - 102.0,
                        1,
                        Some(13.0),
                        0.0,
                    );
                    let remove_rect = Rect::from_min_size(
                        pos2(row.right() - 76.0, row.center().y - 14.0),
                        vec2(64.0, 28.0),
                    );
                    if panel_button(
                        ui,
                        &clip,
                        remove_rect,
                        &format!("manage-remove-feedback-{index}"),
                        "Remove",
                        ButtonStyle::Normal,
                        !busy,
                    ) {
                        action = Some(Command::DeleteFeedback {
                            station: station_id.clone(),
                            feedback_id: item.feedback_id.clone(),
                        });
                    }
                    y += 46.0;
                }
            }
        }
    }

    if !is_quickmix {
        y += 16.0;
        manage_heading(&clip, text_x, y, "STATION MODE");
        y += 28.0;
        match &modes {
            None => {
                manage_empty(&clip, text_x, row_w, y, "Loading modes...");
            }
            Some(list) if list.is_empty() => {
                manage_empty(&clip, text_x, row_w, y, "No station modes available.");
            }
            Some(list) => {
                for mode in list {
                    let row = Rect::from_min_size(pos2(row_left, y), vec2(row_w, 52.0));
                    if row.top() < content.top() || row.bottom() > content.bottom() {
                        y += 58.0;
                        continue;
                    }
                    let response = ui.interact(
                        row,
                        ui.scope_id().with(("manage-mode", mode.id)),
                        Sense::click(),
                    );
                    let enabled = !busy && !mode.active;
                    let hovered = enabled && response.hovered();
                    theme::card(
                        &clip,
                        row,
                        12.0,
                        if mode.active {
                            Color32::from_rgb(29, 39, 66)
                        } else if hovered {
                            theme::ITEM_ACTIVE
                        } else {
                            theme::ITEM
                        },
                        Some(if mode.active || hovered {
                            theme::STROKE_ACTIVE
                        } else {
                            theme::STROKE_SOFT
                        }),
                    );
                    theme::wrapped(
                        &clip,
                        pos2(row.left() + 14.0, row.top() + 6.0),
                        &mode.name,
                        theme::semi(13.0),
                        if mode.active {
                            theme::TEXT_STRONG
                        } else {
                            theme::TEXT
                        },
                        row.width() - 112.0,
                        1,
                        Some(17.0),
                        0.0,
                    );
                    theme::wrapped(
                        &clip,
                        pos2(row.left() + 14.0, row.top() + 25.0),
                        &mode.description,
                        theme::regular(10.5),
                        theme::TEXT_MUTED,
                        row.width() - 110.0,
                        2,
                        Some(13.0),
                        0.0,
                    );
                    let pill = Rect::from_min_size(
                        pos2(row.right() - 90.0, row.center().y - 12.0),
                        vec2(76.0, 24.0),
                    );
                    if mode.active {
                        theme::card(
                            &clip,
                            pill,
                            12.0,
                            Color32::from_rgb(29, 39, 66),
                            Some(theme::STROKE_ACTIVE),
                        );
                        theme::text(
                            &clip,
                            pill.center(),
                            Align2::CENTER_CENTER,
                            "Active",
                            theme::semi(11.0),
                            theme::ACCENT_SOFT,
                        );
                    } else {
                        theme::card(&clip, pill, 12.0, theme::BUTTON, Some(theme::STROKE_BUTTON));
                        theme::text(
                            &clip,
                            pill.center(),
                            Align2::CENTER_CENTER,
                            if busy { "Wait" } else { "Use" },
                            theme::semi(11.0),
                            if enabled {
                                theme::TEXT_SOFT
                            } else {
                                theme::TEXT_MUTED
                            },
                        );
                    }
                    if enabled {
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            action = Some(Command::SetStationMode {
                                station: station_id.clone(),
                                mode_id: mode.id,
                            });
                        }
                    }
                    y += 58.0;
                }
            }
        }
    }

    if let Some(message) = &manage.error {
        theme::wrapped(
            painter,
            pos2(card.left() + 28.0, card.bottom() - 56.0),
            message,
            theme::regular(11.5),
            theme::ERROR_TEXT,
            card.width() - 56.0,
            2,
            Some(15.0),
            0.0,
        );
    }
    if let Some(command) = action {
        manage.busy = true;
        manage.error = None;
        commands.push(command);
    }
    if close_clicked || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        *manage_slot = None;
    }
}

fn manage_heading(painter: &egui::Painter, x: f32, y: f32, label: &str) {
    theme::text(
        painter,
        pos2(x, y + 8.0),
        Align2::LEFT_CENTER,
        label,
        theme::semi(10.5),
        theme::TEXT_MUTED,
    );
}

fn manage_empty(painter: &egui::Painter, x: f32, width: f32, y: f32, label: &str) {
    theme::wrapped(
        painter,
        pos2(x, y + 2.0),
        label,
        theme::regular(11.5),
        theme::TEXT_MUTED,
        width,
        1,
        Some(16.0),
        0.0,
    );
}

struct SearchPanelAction {
    search: bool,
    pick: Option<MusicMatch>,
    close: bool,
    open_shared: bool,
    open_genres: bool,
}

#[allow(clippy::too_many_arguments)]
fn draw_search_panel(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    scroll: &mut f32,
    state: &mut SearchState,
    title: &str,
    subtitle: Option<&str>,
    hint: &str,
    busy_label: &str,
    show_shared_link: bool,
) -> SearchPanelAction {
    let mut action = SearchPanelAction {
        search: false,
        pick: None,
        close: false,
        open_shared: false,
        open_genres: false,
    };
    panel_heading(painter, rect, title);
    let mut input_y = rect.top() + 128.0;
    if let Some(subtitle) = subtitle {
        theme::wrapped(
            painter,
            pos2(rect.left() + 24.0, rect.top() + 124.0),
            subtitle,
            theme::regular(11.5),
            theme::TEXT_DIM,
            192.0,
            1,
            Some(16.0),
            0.0,
        );
        input_y = rect.top() + 148.0;
    }
    let input_rect = Rect::from_min_size(pos2(rect.left() + 16.0, input_y), vec2(204.0, 42.0));
    let input = panel_input(
        ui,
        painter,
        input_rect,
        "search-query",
        &mut state.query,
        hint,
        &mut state.focus,
        false,
    );
    let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let buttons_y = input_rect.bottom() + 10.0;
    let search_rect = Rect::from_min_size(pos2(rect.left() + 16.0, buttons_y), vec2(98.0, 36.0));
    let close_rect = Rect::from_min_size(pos2(rect.left() + 122.0, buttons_y), vec2(98.0, 36.0));
    let busy = state.searching || state.submitting;
    let can_search = !busy && !state.query.trim().is_empty();
    let search_label = if state.searching {
        "Searching..."
    } else if state.submitting {
        busy_label
    } else {
        "Search"
    };
    let search_clicked = panel_button(
        ui,
        painter,
        search_rect,
        "search-submit",
        search_label,
        ButtonStyle::Primary,
        can_search,
    );
    if can_search && (search_clicked || enter) {
        state.searching = true;
        state.results = None;
        state.error = None;
        *scroll = 0.0;
        action.search = true;
    }
    if panel_button(
        ui,
        painter,
        close_rect,
        "search-close",
        "Close",
        ButtonStyle::Normal,
        !state.submitting,
    ) || (!state.submitting && ui.input(|i| i.key_pressed(egui::Key::Escape)))
    {
        action.close = true;
    }

    let mut content_y = buttons_y + 36.0 + 10.0;
    if show_shared_link {
        let link_rect =
            Rect::from_min_size(pos2(rect.left() + 24.0, content_y - 2.0), vec2(196.0, 20.0));
        let response = ui.interact(link_rect, ui.scope_id().with("open-shared"), Sense::click());
        let hovered = response.hovered();
        theme::text(
            painter,
            pos2(link_rect.left(), link_rect.center().y),
            Align2::LEFT_CENTER,
            "Have a station ID?",
            theme::semi(12.0),
            if hovered {
                theme::ACCENT_BRIGHT
            } else {
                theme::ACCENT_SOFT
            },
        );
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && !state.submitting
        {
            action.open_shared = true;
        }
        content_y += 22.0;
        let genre_rect =
            Rect::from_min_size(pos2(rect.left() + 24.0, content_y - 2.0), vec2(196.0, 20.0));
        let genre_response = ui.interact(
            genre_rect,
            ui.scope_id().with("open-genres"),
            Sense::click(),
        );
        let genre_hovered = genre_response.hovered();
        theme::text(
            painter,
            pos2(genre_rect.left(), genre_rect.center().y),
            Align2::LEFT_CENTER,
            "Browse genre stations",
            theme::semi(12.0),
            if genre_hovered {
                theme::ACCENT_BRIGHT
            } else {
                theme::ACCENT_SOFT
            },
        );
        if genre_response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
            && !state.submitting
        {
            action.open_genres = true;
        }
        content_y += 24.0;
    }

    let list_rect = Rect::from_min_max(
        pos2(rect.left() + 12.0, content_y),
        pos2(rect.right() - 12.0, rect.bottom() - 44.0),
    );
    match &state.results {
        None => {
            let message = if state.searching {
                "Searching..."
            } else if state.submitting {
                busy_label
            } else {
                "Search Pandora, then pick a match."
            };
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, content_y + 8.0),
                message,
                theme::regular(11.5),
                theme::TEXT_MUTED,
                192.0,
                3,
                Some(16.0),
                0.0,
            );
        }
        Some(results) if results.is_empty() => {
            theme::wrapped(
                painter,
                pos2(rect.left() + 24.0, content_y + 8.0),
                "No matches. Try another name.",
                theme::regular(11.5),
                theme::TEXT_MUTED,
                192.0,
                3,
                Some(16.0),
                0.0,
            );
        }
        Some(results) => {
            let step = 46.0;
            let content_h = results.len() as f32 * step;
            let max_scroll = (content_h - list_rect.height()).max(0.0);
            *scroll = scroll_with_wheel(ui, list_rect, *scroll, max_scroll);
            let clip = painter.with_clip_rect(list_rect);
            for (index, item) in results.iter().enumerate() {
                let row = Rect::from_min_size(
                    pos2(
                        rect.left() + 16.0,
                        content_y + index as f32 * step - *scroll,
                    ),
                    vec2(204.0, 42.0),
                );
                if !row.intersects(list_rect) {
                    continue;
                }
                let visible = row.intersect(list_rect);
                let response = ui.interact(
                    visible,
                    ui.scope_id().with(("search-result", index)),
                    Sense::click(),
                );
                let enabled = !state.submitting;
                let hovered = enabled && response.hovered();
                theme::card(
                    &clip,
                    row,
                    12.0,
                    if hovered {
                        theme::ITEM_ACTIVE
                    } else {
                        theme::ITEM
                    },
                    Some(if hovered {
                        theme::STROKE_ACTIVE
                    } else {
                        theme::STROKE_SOFT
                    }),
                );
                theme::wrapped(
                    &clip,
                    pos2(row.left() + 12.0, row.top() + 5.0),
                    &item.name,
                    theme::semi(13.0),
                    if hovered {
                        theme::TEXT_STRONG
                    } else {
                        theme::TEXT
                    },
                    180.0,
                    1,
                    Some(17.0),
                    0.0,
                );
                let detail = match item.kind {
                    MusicKind::Artist => "Artist".to_owned(),
                    MusicKind::Song if item.detail.is_empty() => "Song".to_owned(),
                    MusicKind::Song => format!("Song · {}", item.detail),
                };
                theme::wrapped(
                    &clip,
                    pos2(row.left() + 12.0, row.top() + 24.0),
                    &detail,
                    theme::regular(10.5),
                    theme::TEXT_MUTED,
                    180.0,
                    1,
                    Some(13.0),
                    0.0,
                );
                if enabled {
                    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if response.clicked() {
                        action.pick = Some(item.clone());
                    }
                }
            }
        }
    }
    if let Some(message) = &state.error {
        theme::wrapped(
            painter,
            pos2(rect.left() + 24.0, rect.bottom() - 40.0),
            message,
            theme::regular(11.5),
            theme::ERROR_TEXT,
            192.0,
            2,
            Some(15.0),
            0.0,
        );
    }
    action
}

fn panel_heading(painter: &egui::Painter, rect: Rect, title: &str) {
    theme::wrapped(
        painter,
        pos2(rect.left() + 24.0, rect.top() + 104.0),
        title,
        theme::semi(11.0),
        theme::TEXT_MUTED,
        190.0,
        1,
        Some(14.0),
        1.1,
    );
}

fn panel_error(painter: &egui::Painter, rect: Rect, y: f32, message: &str) {
    theme::wrapped(
        painter,
        pos2(rect.left() + 24.0, y),
        message,
        theme::regular(11.5),
        theme::ERROR_TEXT,
        192.0,
        4,
        Some(16.0),
        0.0,
    );
}

fn panel_button(
    ui: &egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    id: &str,
    label: &str,
    style: ButtonStyle,
    enabled: bool,
) -> bool {
    let response = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    let hovered = enabled && response.hovered();
    match style {
        ButtonStyle::Primary if enabled => {
            let stops: &[Color32] = if hovered {
                &theme::BUTTON_STOPS_HOVER
            } else {
                &theme::BUTTON_STOPS
            };
            theme::gradient_rect(painter, rect, 12.0, stops, Gradient::Horizontal);
            theme::text(
                painter,
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                theme::bold(14.0),
                Color32::from_rgb(11, 16, 32),
            );
        }
        ButtonStyle::Primary => {
            theme::card(
                painter,
                rect,
                12.0,
                theme::BUTTON,
                Some(theme::STROKE_BUTTON),
            );
            theme::text(
                painter,
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                theme::semi(13.0),
                theme::TEXT_MUTED,
            );
        }
        ButtonStyle::Normal => {
            theme::card(
                painter,
                rect,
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
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                theme::semi(13.5),
                if enabled {
                    theme::TEXT_SOFT
                } else {
                    theme::TEXT_MUTED
                },
            );
        }
        ButtonStyle::Danger => {
            theme::card(
                painter,
                rect,
                12.0,
                if hovered {
                    Color32::from_rgb(84, 36, 44)
                } else {
                    Color32::from_rgb(58, 27, 36)
                },
                Some(theme::ERROR_STROKE),
            );
            theme::text(
                painter,
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                theme::semi(13.5),
                if enabled {
                    theme::ERROR_TEXT
                } else {
                    theme::TEXT_MUTED
                },
            );
        }
    }
    if enabled {
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    } else {
        false
    }
}

fn panel_input(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    id: &str,
    value: &mut String,
    hint: &str,
    focus: &mut bool,
    digits_only: bool,
) -> egui::Response {
    theme::card(painter, rect, 12.0, theme::INPUT, Some(theme::STROKE_INPUT));
    let text_rect = Rect::from_min_size(
        pos2(rect.left() + 12.0, rect.center().y - 11.0),
        vec2(rect.width() - 24.0, 22.0),
    );
    let input = ui.put(
        text_rect,
        egui::TextEdit::singleline(value)
            .id(ui.scope_id().with(id))
            .font(theme::regular(14.0))
            .text_color(theme::TEXT)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .hint_text(hint),
    );
    if digits_only && input.changed() {
        value.retain(|c| c.is_ascii_digit());
    }
    if input.has_focus() {
        painter.rect_stroke(
            rect,
            12.0,
            Stroke::new(1.5, theme::ACCENT),
            StrokeKind::Inside,
        );
    }
    let bg = ui.interact(rect, ui.scope_id().with((id, "bg")), Sense::click());
    if bg.clicked() {
        input.request_focus();
    }
    if *focus {
        input.request_focus();
        *focus = false;
    }
    input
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
