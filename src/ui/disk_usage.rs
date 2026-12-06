use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, Color32, RichText, Sense, Stroke, Ui};

use crate::{
    ui::{
        icons::{self, Icon},
        theme, widgets,
    },
    windows::disk_usage::{DiskUsage, FileKind, ScanProgress},
};

const MAX_DIRECTORY_TILES: usize = 56;

#[derive(Default)]
pub struct DiskUsageResponse {
    pub scan_requested: bool,
    pub stop_requested: bool,
    pub selected_root: Option<PathBuf>,
    pub navigate_to: Option<usize>,
    pub open_folder: Option<PathBuf>,
}

struct Tile {
    name: String,
    size_bytes: u64,
    kind: FileKind,
    tooltip: String,
    directory: Option<usize>,
    open_path: Option<PathBuf>,
    folder_path: Option<PathBuf>,
}

pub fn show(
    ui: &mut Ui,
    available_roots: &[PathBuf],
    selected_root: &Path,
    drive_space: Option<(u64, u64)>,
    usage: Option<&DiskUsage>,
    scanning: bool,
    progress: &ScanProgress,
    selected_directory: usize,
    error: Option<&str>,
    watch_status: &str,
    open_error: Option<&str>,
) -> DiskUsageResponse {
    let mut result = DiskUsageResponse::default();
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            widgets::contextual_label(
                ui,
                RichText::new("Stockage").size(26.0).strong().color(theme::TEXT),
            );
            widgets::contextual_label(
                ui,
                RichText::new(
                    "Retrouvez rapidement les fichiers et dossiers qui prennent de la place",
                )
                .size(14.0)
                .color(theme::TEXT_SECONDARY),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if available_roots.is_empty() {
                widgets::contextual_label(ui, selected_root.display().to_string());
            } else {
                let mut selected = selected_root.to_path_buf();
                egui::ComboBox::from_id_salt("storage-drive-selector")
                    .width(80.0)
                    .selected_text(selected_root.display().to_string())
                    .show_ui(ui, |ui| {
                        for root in available_roots {
                            ui.selectable_value(
                                &mut selected,
                                root.clone(),
                                root.display().to_string(),
                            );
                        }
                    });
                if selected.as_path() != selected_root {
                    result.selected_root = Some(selected);
                }
            }
            ui.add_space(8.0);
            if scanning {
                if ui.button("Arrêter l’analyse").clicked() {
                    result.stop_requested = true;
                }
            } else if ui.button("Analyser à nouveau").clicked() {
                result.scan_requested = true;
            }
        });
    });
    ui.add_space(12.0);

    if scanning {
        ui.horizontal(|ui| {
            ui.spinner();
            widgets::contextual_label(
                ui,
                format!(
                    "Analyse en cours : {} dossiers, {} fichiers, {} lus",
                    progress.scanned_directories,
                    progress.scanned_files,
                    format_bytes(progress.size_bytes)
                ),
            );
        });
        ui.add_space(5.0);
    } else if let Some(error) = error {
        ui.colored_label(theme::ALERT, error);
        ui.add_space(6.0);
    }

    if let Some(usage) = usage.filter(|_| !scanning) {
        let selected = selected_directory.min(usage.directories.len().saturating_sub(1));
        if selected != 0 {
            show_breadcrumb(ui, usage, selected, &mut result);
            ui.add_space(7.0);
        }
        ui.horizontal_wrapped(|ui| {
            widgets::contextual_label(
                ui,
                format!(
                    "{} parcourus · {} dossiers · {} fichiers",
                    format_bytes(usage.size_bytes),
                    usage.scanned_directories,
                    usage.scanned_files
                ),
            );
            if usage.skipped_entries > 0 {
                ui.colored_label(
                    theme::MUTED,
                    format!(
                        "{} éléments ignorés (accès refusé ou jonctions)",
                        usage.skipped_entries
                    ),
                );
            }
        });
        if !watch_status.is_empty() && watch_status != "Suivi des suppressions actif via NTFS" {
            let color = if watch_status.starts_with("Mise à jour automatique indisponible")
                || watch_status.starts_with("Nouvelle analyse nécessaire")
            {
                theme::ALERT
            } else {
                theme::MUTED
            };
            widgets::contextual_label(ui, RichText::new(watch_status).size(11.0).color(color));
        }
        ui.add_space(7.0);
        show_legend(ui);
        ui.add_space(6.0);
        let available_height = ui.available_height();
        let map_height = (available_height - 40.0).clamp(270.0, 440.0);
        show_treemap(ui, usage, selected, map_height, &mut result);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            widgets::contextual_label(
                ui,
                RichText::new(match drive_space {
                    Some((available, total)) => format!(
                        "Espace disponible : {} sur {}",
                        format_bytes(available),
                        format_bytes(total)
                    ),
                    None => "Espace disponible : indisponible".to_owned(),
                })
                .size(11.0)
                .color(theme::TEXT_SECONDARY),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Ouvrir ce dossier dans l’Explorateur").clicked() {
                    result.open_folder = Some(usage.directories[selected].path.clone());
                }
            });
        });
    } else if scanning {
        show_legend(ui);
        ui.add_space(6.0);
        let available_height = ui.available_height();
        let map_height = (available_height - 40.0).clamp(270.0, 440.0);
        show_progress_treemap(ui, progress, map_height, &mut result);
    } else {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 270.0),
            egui::Layout::centered_and_justified(egui::Direction::TopDown),
            |ui| {
                ui.vertical_centered(|ui| {
                    widgets::contextual_label(ui, "L’analyse n’a pas encore été lancée.");
                    if ui.button("Analyser le lecteur").clicked() {
                        result.scan_requested = true;
                    }
                });
            },
        );
    }

    if let Some(error) = open_error {
        ui.add_space(4.0);
        ui.colored_label(theme::ALERT, error);
    }
    result
}

fn show_progress_treemap(
    ui: &mut Ui,
    progress: &ScanProgress,
    height: f32,
    result: &mut DiskUsageResponse,
) {
    let mut folders = progress.top_folders.iter().collect::<Vec<_>>();
    folders.sort_by_key(|folder| std::cmp::Reverse(folder.size_bytes));
    folders.retain(|folder| folder.size_bytes > 0);

    let mut tiles = Vec::new();
    for folder in folders {
        if folder.is_root_files {
            for kind in FileKind::ALL {
                let size_bytes = folder.kind_bytes[kind as usize];
                if size_bytes == 0 {
                    continue;
                }
                tiles.push(Tile {
                    name: kind.label().to_owned(),
                    size_bytes,
                    kind,
                    tooltip: format!(
                        "{}\n{}\n{}",
                        folder.path.display(),
                        kind.label(),
                        format_bytes(size_bytes)
                    ),
                    directory: None,
                    open_path: Some(folder.path.clone()),
                    folder_path: None,
                });
            }
        } else {
            let kind = folder.dominant_kind();
            tiles.push(Tile {
                name: folder.name.clone(),
                size_bytes: folder.size_bytes,
                kind,
                tooltip: format!(
                    "{}\nTaille actuelle : {}\nType dominant : {}",
                    folder.path.display(),
                    format_bytes(folder.size_bytes),
                    kind.label()
                ),
                directory: None,
                open_path: Some(folder.path.clone()),
                folder_path: Some(folder.path.clone()),
            });
        }
    }
    tiles.sort_by_key(|tile| std::cmp::Reverse(tile.size_bytes));
    paint_treemap(ui, &tiles, usize::MAX, height, result, None, None, Some(progress));
}

fn show_breadcrumb(
    ui: &mut Ui,
    usage: &DiskUsage,
    directory_index: usize,
    result: &mut DiskUsageResponse,
) {
    let mut ancestors = Vec::new();
    let mut current = Some(directory_index);
    while let Some(index) = current {
        ancestors.push(index);
        current = usage.directories[index].parent;
    }
    ancestors.reverse();
    ui.horizontal_wrapped(|ui| {
        for (position, index) in ancestors.into_iter().enumerate() {
            if position > 0 {
                widgets::contextual_label(ui, RichText::new("›").color(theme::MUTED));
            }
            let directory = &usage.directories[index];
            let label = if position == 0 {
                usage.root_path.display().to_string()
            } else {
                directory.name.clone()
            };
            if index == directory_index {
                widgets::contextual_label(ui, RichText::new(label).strong().color(theme::TEXT));
            } else if ui.link(label).clicked() {
                result.navigate_to = Some(index);
            }
        }
    });
}

fn show_legend(ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        for (label, color) in [
            ("Windows", Color32::from_rgb(0, 103, 192)),
            ("Dossiers personnels", Color32::from_rgb(55, 104, 151)),
        ] {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, 9.0), Sense::hover());
                ui.painter().rect_filled(rect, 2.0, color);
                widgets::contextual_label(
                    ui,
                    RichText::new(label).size(10.5).color(theme::TEXT_SECONDARY),
                );
            });
        }
        for kind in FileKind::ALL {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, 9.0), Sense::hover());
                ui.painter().rect_filled(rect, 2.0, kind_color(kind));
                widgets::contextual_label(
                    ui,
                    RichText::new(kind.label()).size(10.5).color(theme::TEXT_SECONDARY),
                );
            });
        }
    });
}

fn show_treemap(
    ui: &mut Ui,
    usage: &DiskUsage,
    directory_index: usize,
    height: f32,
    result: &mut DiskUsageResponse,
) {
    let tiles = make_tiles(usage, directory_index);
    paint_treemap(
        ui,
        &tiles,
        directory_index,
        height,
        result,
        Some("Aucun fichier accessible dans ce dossier"),
        Some(usage),
        None,
    );
}

fn paint_treemap(
    ui: &mut Ui,
    tiles: &[Tile],
    treemap_id: usize,
    height: f32,
    result: &mut DiskUsageResponse,
    empty_message: Option<&str>,
    usage: Option<&DiskUsage>,
    progress: Option<&ScanProgress>,
) {
    let (map_rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect_filled(map_rect, 5.0, theme::BACKGROUND);
    ui.painter().rect_stroke(
        map_rect,
        5.0,
        Stroke::new(1.0, theme::BORDER),
        egui::StrokeKind::Inside,
    );

    if tiles.is_empty() {
        if let Some(message) = empty_message {
            ui.painter().text(
                map_rect.center(),
                Align2::CENTER_CENTER,
                message,
                egui::FontId::proportional(14.0),
                theme::TEXT_SECONDARY,
            );
        }
        return;
    }

    let inner = map_rect.shrink(2.0);
    let rectangles = squarified_layout(&tiles, inner);
    for (tile_index, (tile, rect)) in tiles.iter().zip(rectangles).enumerate() {
        let rect = rect.shrink(1.4);
        if rect.width() < 1.0 || rect.height() < 1.0 {
            continue;
        }
        let id = egui::Id::unique(("disk-usage-tile", treemap_id, tile_index));
        let response =
            ui.interact(rect, id, if progress.is_some() { Sense::hover() } else { Sense::click() });
        let (fill, icon) = tile
            .folder_path
            .as_deref()
            .map(|path| folder_visual(path, tile.kind))
            .unwrap_or((kind_color(tile.kind), icon_for_kind(tile.kind)));
        ui.painter().rect_filled(rect, 3.0, fill);
        ui.painter().rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0, Color32::from_white_alpha(110)),
            egui::StrokeKind::Inside,
        );
        if response.hovered() {
            ui.painter().rect_filled(rect, 3.0, Color32::from_white_alpha(32));
        }
        if rect.width() > 54.0 && rect.height() > 22.0 {
            let clip_painter = ui.painter().with_clip_rect(rect.shrink(5.0));
            if rect.width() >= 125.0 && rect.height() >= 95.0 {
                let center = if is_users_tile(tile)
                    && (usage.is_some() || progress.is_some())
                    && rect.width() >= 240.0
                    && rect.height() >= 200.0
                {
                    egui::pos2(rect.center().x, rect.top() + 42.0)
                } else {
                    rect.center()
                };
                let icon_rect = egui::Rect::from_center_size(center, egui::vec2(32.0, 32.0));
                icons::paint(&clip_painter, icon_rect, icon, Color32::from_white_alpha(150));
            }
            clip_painter.text(
                rect.left_top() + egui::vec2(6.0, 5.0),
                Align2::LEFT_TOP,
                &tile.name,
                egui::FontId::proportional(12.0),
                Color32::WHITE,
            );
            if rect.width() > 75.0 && rect.height() > 38.0 {
                clip_painter.text(
                    rect.left_bottom() - egui::vec2(-6.0, 5.0),
                    Align2::LEFT_BOTTOM,
                    format_bytes(tile.size_bytes),
                    egui::FontId::proportional(10.5),
                    Color32::from_white_alpha(225),
                );
            }
        }
        let nested_hovered = if let (Some(usage), Some(users_index)) = (usage, tile.directory)
            && is_users_tile(tile)
            && rect.width() >= 240.0
            && rect.height() >= 200.0
        {
            paint_users_children(ui, usage, users_index, rect, treemap_id, result)
        } else if let Some(progress) = progress
            && is_users_tile(tile)
            && rect.width() >= 240.0
            && rect.height() >= 200.0
        {
            let mut folders = progress
                .users_folders
                .iter()
                .filter(|folder| folder.size_bytes > 0)
                .collect::<Vec<_>>();
            folders.sort_by_key(|folder| std::cmp::Reverse(folder.size_bytes));
            folders.truncate(8);
            let children = folders
                .into_iter()
                .map(|folder| Tile {
                    name: folder.name.clone(),
                    size_bytes: folder.size_bytes,
                    kind: folder.dominant_kind(),
                    tooltip: format!(
                        "{}\nTaille actuelle : {}",
                        folder.path.display(),
                        format_bytes(folder.size_bytes)
                    ),
                    directory: None,
                    open_path: Some(folder.path.clone()),
                    folder_path: Some(folder.path.clone()),
                })
                .collect();
            paint_nested_tiles(
                ui,
                children,
                tile.size_bytes,
                rect,
                treemap_id,
                result,
                None,
                tile.open_path.as_ref(),
            )
        } else {
            false
        };
        response.clone().on_hover_text(&tile.tooltip);
        if response.clicked() && !nested_hovered {
            if let Some(child_index) = tile.directory {
                result.navigate_to = Some(child_index);
            } else if let Some(path) = &tile.open_path {
                result.open_folder = Some(path.clone());
            }
        }
    }
}

fn is_users_tile(tile: &Tile) -> bool {
    tile.folder_path.as_deref().is_some_and(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case("Users"))
            && path.parent().is_some_and(|parent| parent.parent().is_none())
    })
}

fn paint_users_children(
    ui: &mut Ui,
    usage: &DiskUsage,
    users_index: usize,
    rect: egui::Rect,
    treemap_id: usize,
    result: &mut DiskUsageResponse,
) -> bool {
    let users = &usage.directories[users_index];
    let mut indices = users
        .children
        .iter()
        .flat_map(|profile| usage.directories[*profile].children.iter().copied())
        .filter(|index| usage.directories[*index].size_bytes > 0)
        .collect::<Vec<_>>();
    indices.sort_by_key(|index| std::cmp::Reverse(usage.directories[*index].size_bytes));
    indices.truncate(8);
    if indices.is_empty() {
        return false;
    }
    let tiles = indices
        .iter()
        .map(|index| {
            let dir = &usage.directories[*index];
            Tile {
                name: dir.name.clone(),
                size_bytes: dir.size_bytes,
                kind: dir.dominant_kind(),
                tooltip: format!(
                    "{}\n{}\nCliquez pour explorer ce dossier",
                    dir.path.display(),
                    format_bytes(dir.size_bytes)
                ),
                directory: Some(*index),
                open_path: None,
                folder_path: Some(dir.path.clone()),
            }
        })
        .collect::<Vec<_>>();
    paint_nested_tiles(
        ui,
        tiles,
        users.size_bytes,
        rect,
        treemap_id,
        result,
        Some(users_index),
        None,
    )
}

fn paint_nested_tiles(
    ui: &mut Ui,
    mut tiles: Vec<Tile>,
    total_bytes: u64,
    rect: egui::Rect,
    treemap_id: usize,
    result: &mut DiskUsageResponse,
    users_index: Option<usize>,
    users_path: Option<&PathBuf>,
) -> bool {
    if tiles.is_empty() {
        return false;
    }
    let selected_bytes = tiles.iter().fold(0u64, |sum, tile| sum.saturating_add(tile.size_bytes));
    let remainder = total_bytes.saturating_sub(selected_bytes);
    if remainder > 0 {
        tiles.push(Tile {
            name: "Autres".to_owned(),
            size_bytes: remainder,
            kind: FileKind::Other,
            tooltip: format!("Autres éléments de Users\n{}", format_bytes(remainder)),
            directory: None,
            open_path: None,
            folder_path: None,
        });
    }
    let bounds = egui::Rect::from_min_max(
        rect.min + egui::vec2(7.0, 66.0),
        rect.max - egui::vec2(7.0, 24.0),
    );
    let mut hovered = false;
    for (number, (tile, child_rect)) in
        tiles.iter().zip(squarified_layout(&tiles, bounds)).enumerate()
    {
        let child_rect = child_rect.shrink(1.0);
        if child_rect.width() < 3.0 || child_rect.height() < 3.0 {
            continue;
        }
        let fill = tile
            .folder_path
            .as_deref()
            .map(|path| folder_visual(path, tile.kind).0)
            .unwrap_or(Color32::from_rgb(73, 91, 109));
        ui.painter().rect_filled(child_rect, 3.0, fill);
        ui.painter().rect_stroke(
            child_rect,
            3.0,
            Stroke::new(1.0, Color32::from_white_alpha(100)),
            egui::StrokeKind::Inside,
        );
        if child_rect.width() > 48.0 && child_rect.height() > 22.0 {
            let painter = ui.painter().with_clip_rect(child_rect.shrink(4.0));
            painter.text(
                child_rect.left_top() + egui::vec2(5.0, 4.0),
                Align2::LEFT_TOP,
                &tile.name,
                egui::FontId::proportional(11.0),
                Color32::WHITE,
            );
            if child_rect.width() > 72.0 && child_rect.height() > 38.0 {
                painter.text(
                    child_rect.left_bottom() + egui::vec2(5.0, -4.0),
                    Align2::LEFT_BOTTOM,
                    format_bytes(tile.size_bytes),
                    egui::FontId::proportional(10.0),
                    Color32::WHITE,
                );
            }
        }
        let response = ui.interact(
            child_rect,
            egui::Id::unique(("users-child", treemap_id, number)),
            if users_index.is_some() { Sense::click() } else { Sense::hover() },
        );
        hovered |= response.hovered() || response.clicked();
        if response.clicked() {
            if let Some(index) = users_index {
                result.navigate_to = Some(index);
            } else {
                result.open_folder = users_path.cloned();
            }
        }
        response.on_hover_text(&tile.tooltip);
    }
    hovered
}

fn make_tiles(usage: &DiskUsage, directory_index: usize) -> Vec<Tile> {
    let directory = &usage.directories[directory_index];
    let mut child_directories = directory
        .children
        .iter()
        .copied()
        .filter(|index| usage.directories[*index].size_bytes > 0)
        .collect::<Vec<_>>();
    child_directories.sort_by_key(|index| std::cmp::Reverse(usage.directories[*index].size_bytes));

    let mut tiles = Vec::new();
    let shown_directories = child_directories.len().min(MAX_DIRECTORY_TILES);
    let mut overflow_size = 0u64;
    let mut overflow_kinds = [0u64; FileKind::COUNT];
    for child_index in child_directories.iter().copied().skip(shown_directories) {
        let child = &usage.directories[child_index];
        overflow_size = overflow_size.saturating_add(child.size_bytes);
        for (total, bytes) in overflow_kinds.iter_mut().zip(child.kind_bytes) {
            *total = total.saturating_add(bytes);
        }
    }
    for child_index in child_directories.iter().copied().take(shown_directories) {
        let child = &usage.directories[child_index];
        let dominant = child.dominant_kind();
        tiles.push(Tile {
            name: child.name.clone(),
            size_bytes: child.size_bytes,
            kind: dominant,
            tooltip: format!(
                "Dossier\n{}\nTaille cumulée : {}\nType dominant : {}\nCliquez pour explorer ce dossier",
                child.path.display(),
                format_bytes(child.size_bytes),
                dominant.label()
            ),
            directory: Some(child_index),
            open_path: None,
            folder_path: Some(child.path.clone()),
        });
    }
    if overflow_size > 0 {
        let kind = dominant_kind(&overflow_kinds);
        tiles.push(Tile {
            name: format!("Autres dossiers ({})", child_directories.len() - shown_directories),
            size_bytes: overflow_size,
            kind,
            tooltip: format!(
                "{} dossiers regroupés\nTaille cumulée : {}\nType dominant : {}",
                child_directories.len() - shown_directories,
                format_bytes(overflow_size),
                kind.label()
            ),
            directory: None,
            open_path: None,
            folder_path: None,
        });
    }

    let mut shown_kind_bytes = [0u64; FileKind::COUNT];
    for file in &directory.largest_files {
        shown_kind_bytes[file.kind as usize] =
            shown_kind_bytes[file.kind as usize].saturating_add(file.size_bytes);
        if file.size_bytes == 0 {
            continue;
        }
        tiles.push(Tile {
            name: file.name.clone(),
            size_bytes: file.size_bytes,
            kind: file.kind,
            tooltip: format!(
                "Fichier · {}\n{}\n{} · {}",
                file.kind.label(),
                file.path.display(),
                file.kind.label(),
                format_bytes(file.size_bytes)
            ),
            directory: None,
            open_path: None,
            folder_path: None,
        });
    }
    for kind in FileKind::ALL {
        let index = kind as usize;
        let remaining = directory.direct_kind_bytes[index].saturating_sub(shown_kind_bytes[index]);
        if remaining == 0 {
            continue;
        }
        tiles.push(Tile {
            name: format!("Autres · {}", kind.label()),
            size_bytes: remaining,
            kind,
            tooltip: format!(
                "Fichiers regroupés · {}\n{}\n{}",
                kind.label(),
                directory.path.display(),
                format_bytes(remaining)
            ),
            directory: None,
            open_path: None,
            folder_path: None,
        });
    }
    tiles.sort_by_key(|tile| std::cmp::Reverse(tile.size_bytes));
    tiles
}

fn dominant_kind(bytes: &[u64; FileKind::COUNT]) -> FileKind {
    FileKind::ALL.into_iter().max_by_key(|kind| bytes[*kind as usize]).unwrap_or(FileKind::Other)
}

fn squarified_layout(tiles: &[Tile], bounds: egui::Rect) -> Vec<egui::Rect> {
    let mut result = vec![egui::Rect::NOTHING; tiles.len()];
    let total = tiles.iter().map(|tile| tile.size_bytes as f64).sum::<f64>();
    if total <= 0.0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return result;
    }

    let scale = bounds.area() as f64 / total;
    let mut remaining = tiles
        .iter()
        .enumerate()
        .map(|(index, tile)| (index, (tile.size_bytes as f64 * scale).max(0.0001)))
        .collect::<Vec<_>>();
    let mut row = Vec::new();
    let mut area = bounds;

    while !remaining.is_empty() {
        let side = area.width().min(area.height()) as f64;
        let next = remaining[0];
        if row.is_empty() || worst_aspect(&row, side) >= worst_aspect_with(&row, next.1, side) {
            row.push(remaining.remove(0));
        } else {
            layout_row(&mut result, &row, &mut area);
            row.clear();
        }
    }
    if !row.is_empty() {
        layout_row(&mut result, &row, &mut area);
    }
    result
}

fn worst_aspect(row: &[(usize, f64)], side: f64) -> f64 {
    let areas = row.iter().map(|(_, area)| *area).collect::<Vec<_>>();
    worst_aspect_values(&areas, side)
}

fn worst_aspect_with(row: &[(usize, f64)], next: f64, side: f64) -> f64 {
    let mut areas = row.iter().map(|(_, area)| *area).collect::<Vec<_>>();
    areas.push(next);
    worst_aspect_values(&areas, side)
}

fn worst_aspect_values(areas: &[f64], side: f64) -> f64 {
    if areas.is_empty() || side <= 0.0 {
        return f64::INFINITY;
    }
    let sum = areas.iter().sum::<f64>();
    let max = areas.iter().copied().fold(0.0, f64::max);
    let min = areas.iter().copied().fold(f64::INFINITY, f64::min);
    let side_squared = side * side;
    (side_squared * max / (sum * sum)).max((sum * sum) / (side_squared * min))
}

fn layout_row(result: &mut [egui::Rect], row: &[(usize, f64)], area: &mut egui::Rect) {
    let row_area = row.iter().map(|(_, value)| *value).sum::<f64>();
    if area.width() >= area.height() {
        let strip_width = (row_area / area.height() as f64) as f32;
        let mut y = area.top();
        for (position, (index, item_area)) in row.iter().enumerate() {
            let height = if position + 1 == row.len() {
                area.bottom() - y
            } else {
                (*item_area / strip_width as f64) as f32
            };
            result[*index] = egui::Rect::from_min_max(
                egui::pos2(area.left(), y),
                egui::pos2(area.left() + strip_width, y + height),
            );
            y += height;
        }
        area.min.x += strip_width;
    } else {
        let strip_height = (row_area / area.width() as f64) as f32;
        let mut x = area.left();
        for (position, (index, item_area)) in row.iter().enumerate() {
            let width = if position + 1 == row.len() {
                area.right() - x
            } else {
                (*item_area / strip_height as f64) as f32
            };
            result[*index] = egui::Rect::from_min_max(
                egui::pos2(x, area.top()),
                egui::pos2(x + width, area.top() + strip_height),
            );
            x += width;
        }
        area.min.y += strip_height;
    }
}

fn kind_color(kind: FileKind) -> Color32 {
    match kind {
        FileKind::Documents => Color32::from_rgb(27, 119, 90),
        FileKind::Images => Color32::from_rgb(39, 111, 176),
        FileKind::Videos => Color32::from_rgb(113, 79, 165),
        FileKind::Audio => Color32::from_rgb(160, 74, 128),
        FileKind::Archives => Color32::from_rgb(179, 105, 35),
        FileKind::Applications => Color32::from_rgb(179, 73, 62),
        FileKind::Development => Color32::from_rgb(35, 130, 143),
        FileKind::Other => Color32::from_rgb(105, 111, 119),
    }
}

fn icon_for_kind(kind: FileKind) -> Icon {
    match kind {
        FileKind::Documents => Icon::FileText,
        FileKind::Images => Icon::Image,
        FileKind::Videos => Icon::Film,
        FileKind::Audio => Icon::Music,
        FileKind::Archives => Icon::Archive,
        FileKind::Applications => Icon::AppWindow,
        FileKind::Development => Icon::CodeXml,
        FileKind::Other => Icon::FileText,
    }
}

fn folder_visual(path: &Path, kind: FileKind) -> (Color32, Icon) {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let parent_is_root = path.parent().is_some_and(|parent| parent.parent().is_none());
    let windows_directory = std::env::var_os("WINDIR").map(PathBuf::from);
    if windows_directory.as_deref().is_some_and(|windows| {
        windows
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .eq_ignore_ascii_case(path.to_string_lossy().trim_end_matches(['\\', '/']))
    }) {
        return (Color32::from_rgb(0, 103, 192), Icon::Microsoft);
    }
    if parent_is_root && name.eq_ignore_ascii_case("Users") {
        return (Color32::from_rgb(55, 104, 151), Icon::Users);
    }
    let recognized = match name.to_lowercase().as_str() {
        "documents" => Some(FileKind::Documents),
        "pictures" | "images" => Some(FileKind::Images),
        "videos" | "vidéos" => Some(FileKind::Videos),
        "music" | "musique" => Some(FileKind::Audio),
        "program files" | "program files (x86)" if parent_is_root => Some(FileKind::Applications),
        _ => None,
    };
    let kind = recognized.unwrap_or(kind);
    let icon = if kind == FileKind::Other { Icon::Folder } else { icon_for_kind(kind) };
    (kind_color(kind), icon)
}

fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1_073_741_824.0;
    const MIB: f64 = 1_048_576.0;
    if bytes as f64 >= GIB {
        format!("{:.1} Go", bytes as f64 / GIB).replace('.', ",")
    } else if bytes as f64 >= MIB {
        format!("{:.1} Mo", bytes as f64 / MIB).replace('.', ",")
    } else if bytes >= 1024 {
        format!("{:.0} Ko", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} o")
    }
}
