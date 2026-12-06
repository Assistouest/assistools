use std::{
    sync::mpsc::{self, Receiver},
    thread,
};

use crate::models::MaintenanceStage;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CleanupCategory {
    Cleanmgr,
}

impl CleanupCategory {
    pub const ALL: [Self; 1] = [Self::Cleanmgr];

    #[allow(dead_code)]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cleanmgr => "Nettoyage Windows (Cleanmgr)",
        }
    }

    pub const fn stage(self) -> MaintenanceStage {
        match self {
            Self::Cleanmgr => MaintenanceStage::Cleanmgr,
        }
    }
}

#[derive(Clone, Debug)]
pub enum CleanupAction {
    CleanmgrHandler { key_name: String },
}

#[derive(Clone, Debug)]
pub struct CleanupItem {
    pub id: String,
    pub category: CleanupCategory,
    pub action: CleanupAction,
    pub selected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CleanupAnalysis {
    pub items: Vec<CleanupItem>,
    pub warnings: Vec<String>,
}

pub enum CleanupAnalysisEvent {
    Completed(CleanupAnalysis),
    Failed(String),
}

pub struct CleanupAnalysisTask {
    pub events: Receiver<CleanupAnalysisEvent>,
}

impl CleanupAnalysisTask {
    pub fn spawn() -> Self {
        let (sender, events) = mpsc::channel();
        thread::Builder::new()
            .name("assistools-cleanup-analysis".to_owned())
            .spawn(move || {
                let analysis = discover_items();
                let event = match analysis {
                    Ok(analysis) => CleanupAnalysisEvent::Completed(analysis),
                    Err(error) => CleanupAnalysisEvent::Failed(error),
                };
                let _ = sender.send(event);
            })
            .expect("impossible de créer le worker d’analyse du nettoyage");
        Self { events }
    }
}

fn discover_items() -> Result<CleanupAnalysis, String> {
    let items = crate::maintenance::cleanmgr::registered_handler_keys()
        .into_iter()
        .map(|key_name| CleanupItem {
            id: format!("cleanmgr:{}", key_name.to_ascii_lowercase()),
            category: CleanupCategory::Cleanmgr,
            selected: crate::maintenance::cleanmgr::handler_spec(&key_name)
                .is_some_and(|handler| handler.selected_by_default),
            action: CleanupAction::CleanmgrHandler { key_name },
        })
        .collect::<Vec<_>>();

    let mut warnings = Vec::new();
    if items.is_empty() {
        warnings.push("Aucun gestionnaire Cleanmgr compatible n’est enregistré.".to_owned());
    }
    Ok(CleanupAnalysis { items, warnings })
}
