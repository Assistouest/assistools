use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, SystemTime},
};

use crate::{
    maintenance::{cleanup, cleanup::CleanupTarget, cleanup_catalog::CleanupCategory},
    windows::paths,
};

const AGE_ARCHIVE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const MAX_RULE_CANDIDATES: usize = 20_000;
const MAX_TOTAL_CANDIDATES: usize = 80_000;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CleanupSection {
    WindowsNativeCleanup,
    Browsers,
}

impl CleanupSection {
    pub const ALL: [Self; 2] = [Self::WindowsNativeCleanup, Self::Browsers];

    pub const fn title(self) -> &'static str {
        match self {
            Self::WindowsNativeCleanup => "Nettoyage Windows (Cleanmgr)",
            Self::Browsers => "Navigateurs Internet",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CleanupRisk {
    Routine,
    Optional,
    Sensitive,
}

#[derive(Clone, Debug, Default)]
pub struct RuleAnalysis {
    pub bytes_recoverable: Option<u64>,
    pub candidates: Arc<Vec<cleanup::FileCandidate>>,
    pub candidates_truncated: bool,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum CleanupPageAction {
    Filesystem { targets: Vec<CleanupTarget>, minimum_age: Duration },
    CleanmgrHandler { key_name: String },
    FileHistoryVersions,
    Unavailable,
}

#[derive(Clone, Debug)]
pub struct CleanupRule {
    pub id: String,
    pub section: CleanupSection,
    pub group_id: Option<String>,
    pub name: String,
    #[allow(dead_code)]
    pub description: String,
    #[allow(dead_code)]
    pub consequence: String,
    #[allow(dead_code)]
    pub location: Vec<String>,
    pub selected_by_default: bool,
    pub selected: bool,
    pub risk: CleanupRisk,
    pub unavailable_reason: Option<String>,
    pub confirmation: Option<String>,
    pub dashboard_category: Option<CleanupCategory>,
    pub windows_compatibility: String,
    pub required_privileges: String,
    pub exclusions: Vec<String>,
    pub dependencies: Vec<String>,
    pub conflicts: Vec<String>,
    pub references: Vec<&'static str>,
    pub action: CleanupPageAction,
    pub analysis: RuleAnalysis,
}

impl CleanupRule {
    pub fn is_available(&self) -> bool {
        self.unavailable_reason.is_none()
    }

    fn analysis_priority(&self) -> u8 {
        match &self.action {
            CleanupPageAction::CleanmgrHandler { key_name }
                if key_name.eq_ignore_ascii_case("Previous Installations")
                    || key_name.eq_ignore_ascii_case("Update Cleanup") =>
            {
                if key_name.eq_ignore_ascii_case("Previous Installations") { 9 } else { 8 }
            }
            CleanupPageAction::CleanmgrHandler { .. } => 3,
            CleanupPageAction::FileHistoryVersions => 3,
            CleanupPageAction::Filesystem { .. } => 1,
            CleanupPageAction::Unavailable => u8::MAX,
        }
    }
}

#[derive(Clone, Debug)]
pub struct CleanupBrowserProfile {
    pub id: String,
    pub browser: String,
    pub profile_name: String,
    pub profile_path: PathBuf,
    pub user_data_path: PathBuf,
    pub cache_path: PathBuf,
    pub process_names: Vec<String>,
    pub selected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CleanupCatalog {
    pub rules: Vec<CleanupRule>,
    pub browser_profiles: Vec<CleanupBrowserProfile>,
    pub last_analyzed: Option<SystemTime>,
    pub analysis_progress: f32,
    pub analysis_message: String,
    pub analysis_complete: bool,
    pub warnings: Vec<String>,
    pub selection_dirty: bool,
    selection_confirmation: CleanupSelectionConfirmation,
}

#[derive(Clone, Debug, Default)]
struct CleanupSelectionConfirmation {
    pending: Option<PendingCleanupSelection>,
    confirmed_sensitive: HashSet<String>,
}

#[derive(Clone, Debug, Default)]
struct PendingCleanupSelection {
    rules: Vec<(String, bool)>,
    profiles: Vec<(String, bool)>,
}

#[derive(Debug)]
pub enum CleanupPageEvent {
    Progress { fraction: f32, message: String },
    AnalysisFinished(CleanupCatalog),
    RunProgress { fraction: f32, message: String },
    RunFinished(CleanupRunReport),
    Failed(String),
}

pub struct CleanupPageTask {
    pub events: Receiver<CleanupPageEvent>,
    cancel_requested: Arc<AtomicBool>,
}

impl CleanupPageTask {
    pub fn request_stop(&self) {
        self.cancel_requested.store(true, Ordering::Release);
    }
}

#[derive(Clone, Debug, Default)]
pub struct CleanupRunReport {
    pub browser_bytes: std::collections::BTreeMap<String, u64>,
    pub operations_ok: usize,
    pub operations_partial: usize,
    pub operations_skipped: usize,
    pub operations_failed: usize,
    pub bytes_logical_deleted: u64,
    pub unmeasured_operations: usize,
    #[allow(dead_code)]
    pub started_at: Option<SystemTime>,
    pub duration: Duration,
    pub cancelled: bool,
    pub messages: Vec<String>,
    pub notes: Vec<String>,
    pub issues: Vec<String>,
}

impl CleanupCatalog {
    pub fn discover() -> Self {
        let mut catalog = Self::default();
        catalog.discover_general_rules();
        catalog.discover_browser_profiles();
        catalog.rules.sort_by_key(CleanupRule::analysis_priority);
        catalog.apply_saved_selection();
        catalog
    }

    pub fn selected_rule_count(&self) -> usize {
        self.rules
            .iter()
            .filter(|rule| rule.selected && rule.is_available() && group_is_enabled(self, rule))
            .count()
    }

    pub fn selected_browser_rule_count(&self) -> usize {
        self.rules
            .iter()
            .filter(|rule| {
                rule.section == CleanupSection::Browsers
                    && rule.selected
                    && rule.is_available()
                    && group_is_enabled(self, rule)
            })
            .count()
    }

    pub fn available_browser_rule_count(&self) -> usize {
        self.rules
            .iter()
            .filter(|rule| rule.section == CleanupSection::Browsers && rule.is_available())
            .count()
    }

    pub fn browser_profile_available_rule_count(&self, profile_id: &str) -> usize {
        self.rules
            .iter()
            .filter(|rule| rule.group_id.as_deref() == Some(profile_id) && rule.is_available())
            .count()
    }

    pub fn invalidate_analysis(&mut self) {
        self.analysis_complete = false;
        self.last_analyzed = None;
        self.analysis_progress = 0.0;
        self.analysis_message = "Sélection modifiée; relancez l'analyse".to_owned();
        self.selection_dirty = true;
        for rule in &mut self.rules {
            rule.analysis = RuleAnalysis::default();
            if matches!(rule.action, CleanupPageAction::CleanmgrHandler { .. }) {
                rule.unavailable_reason = None;
            }
        }
    }

    #[allow(dead_code)]
    pub fn selected_bytes(&self) -> Option<u64> {
        let mut total = 0u64;
        let mut measurable = false;
        for rule in self
            .rules
            .iter()
            .filter(|rule| rule.selected && rule.is_available() && group_is_enabled(self, rule))
        {
            if let Some(bytes) = rule.analysis.bytes_recoverable {
                total = total.saturating_add(bytes);
                measurable = true;
            }
        }
        measurable.then_some(total)
    }

    pub fn selected_candidates_truncated(&self) -> bool {
        self.rules.iter().any(|rule| {
            rule.selected
                && rule.is_available()
                && group_is_enabled(self, rule)
                && rule.analysis.candidates_truncated
                && rule.group_id.is_none()
        })
    }

    pub fn selected_browser_candidates_truncated(&self) -> bool {
        self.rules.iter().any(|rule| {
            rule.selected
                && rule.is_available()
                && group_is_enabled(self, rule)
                && rule.group_id.is_some()
                && rule.analysis.candidates_truncated
        })
    }

    pub fn request_rule_selection(&mut self, rule_id: &str, selected: bool) -> bool {
        self.request_selection(vec![(rule_id.to_owned(), selected)], Vec::new())
    }

    pub fn request_dashboard_browser_rule(&mut self, rule_id: &str, selected: bool) -> bool {
        let Some(rule) = self.rules.iter().find(|rule| {
            rule.id == rule_id && rule.section == CleanupSection::Browsers && rule.is_available()
        }) else {
            return false;
        };
        let Some(profile_id) = rule.group_id.clone() else { return false };
        let profile_selected = selected
            || self.rules.iter().any(|other| {
                other.id != rule_id
                    && other.group_id.as_deref() == Some(profile_id.as_str())
                    && other.selected
                    && other.is_available()
            });
        self.request_selection(
            vec![(rule_id.to_owned(), selected)],
            vec![(profile_id, profile_selected)],
        )
    }

    pub fn set_section(&mut self, section: CleanupSection, selected: bool) -> bool {
        let rules = self
            .rules
            .iter()
            .filter(|rule| rule.section == section && rule.is_available())
            .map(|rule| (rule.id.clone(), selected))
            .collect();
        let profiles = if section == CleanupSection::Browsers {
            self.browser_profiles.iter().map(|profile| (profile.id.clone(), selected)).collect()
        } else {
            Vec::new()
        };
        self.request_selection(rules, profiles)
    }

    pub fn set_profile_selected(&mut self, profile_id: &str, selected: bool) -> bool {
        let profiles = vec![(profile_id.to_owned(), selected)];
        let rules = self
            .rules
            .iter()
            .filter(|rule| rule.group_id.as_deref() == Some(profile_id))
            .map(|rule| {
                let recommended = selected
                    && rule.is_available()
                    && rule.selected_by_default
                    && rule.risk != CleanupRisk::Sensitive;
                (rule.id.clone(), recommended)
            })
            .collect();
        self.request_selection(rules, profiles)
    }

    fn request_selection(
        &mut self,
        rules: Vec<(String, bool)>,
        profiles: Vec<(String, bool)>,
    ) -> bool {
        if self.selection_confirmation.pending.is_some() {
            return false;
        }
        let needs_confirmation = rules.iter().any(|(id, selected)| {
            *selected
                && !self.selection_confirmation.confirmed_sensitive.contains(id)
                && self.rules.iter().any(|rule| {
                    rule.id == *id && rule.is_available() && rule.confirmation.is_some()
                })
        });
        if needs_confirmation {
            self.selection_confirmation.pending = Some(PendingCleanupSelection { rules, profiles });
            return false;
        }
        self.apply_selection(rules, profiles, &[])
    }

    pub fn pending_selection_warning(&self) -> Option<(String, String)> {
        let Some(pending) = &self.selection_confirmation.pending else { return None };
        let is_grouped = pending.rules.iter().filter(|(_, selected)| *selected).count()
            + pending.profiles.len()
            > 1;
        let mut warnings = pending
            .rules
            .iter()
            .filter(|(id, selected)| {
                *selected && !self.selection_confirmation.confirmed_sensitive.contains(id)
            })
            .filter_map(|(id, _)| {
                self.rules.iter().find(|rule| rule.id == *id && rule.confirmation.is_some()).map(
                    |rule| {
                        (
                            rule.name.clone(),
                            rule.confirmation
                                .clone()
                                .unwrap_or_else(|| "Confirmer cette suppression.".to_owned()),
                        )
                    },
                )
            })
            .collect::<Vec<_>>();
        match (is_grouped, warnings.len()) {
            (_, 0) => None,
            (false, 1) => warnings.pop(),
            _ => Some((
                "Opérations sensibles incluses".to_owned(),
                warnings
                    .into_iter()
                    .map(|(name, warning)| format!("• {name} : {warning}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )),
        }
    }

    pub fn has_pending_selection_confirmation(&self) -> bool {
        self.selection_confirmation.pending.is_some()
    }

    pub fn confirm_pending_selection(&mut self, accept: bool) -> bool {
        let Some(pending) = self.selection_confirmation.pending.take() else { return false };
        if !accept {
            return false;
        }
        let confirmed = pending
            .rules
            .iter()
            .filter(|(id, selected)| {
                *selected
                    && self.rules.iter().any(|rule| {
                        rule.id == *id && rule.is_available() && rule.confirmation.is_some()
                    })
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        self.apply_selection(pending.rules, pending.profiles, &confirmed)
    }

    pub fn has_unconfirmed_sensitive_selection(&self) -> bool {
        self.rules.iter().any(|rule| {
            rule.selected
                && rule.is_available()
                && rule.confirmation.is_some()
                && !self.selection_confirmation.confirmed_sensitive.contains(&rule.id)
                && rule.group_id.as_ref().is_none_or(|id| {
                    self.browser_profiles
                        .iter()
                        .any(|profile| profile.id == *id && profile.selected)
                })
        })
    }

    fn apply_selection(
        &mut self,
        rules: Vec<(String, bool)>,
        profiles: Vec<(String, bool)>,
        confirmed_sensitive: &[String],
    ) -> bool {
        let mut changed = false;
        for (id, selected) in rules {
            if let Some(rule) = self.rules.iter_mut().find(|rule| rule.id == id) {
                changed |= rule.selected != selected;
                rule.selected = selected;
                if selected && confirmed_sensitive.iter().any(|confirmed| confirmed == &id) {
                    self.selection_confirmation.confirmed_sensitive.insert(id.clone());
                } else if !selected {
                    self.selection_confirmation.confirmed_sensitive.remove(&id);
                }
            }
        }
        for (id, selected) in profiles {
            if let Some(profile) = self.browser_profiles.iter_mut().find(|profile| profile.id == id)
            {
                changed |= profile.selected != selected;
                profile.selected = selected;
            }
        }
        if changed {
            self.invalidate_analysis();
        }
        changed
    }

    pub fn select_recommended(&mut self) {
        for rule in &mut self.rules {
            rule.selected = rule.is_available()
                && rule.risk != CleanupRisk::Sensitive
                && rule.selected_by_default;
        }
        let recommended_profiles = self
            .rules
            .iter()
            .filter(|rule| {
                rule.section == CleanupSection::Browsers && rule.selected && rule.group_id.is_some()
            })
            .filter_map(|rule| rule.group_id.clone())
            .collect::<HashSet<_>>();
        for profile in &mut self.browser_profiles {
            profile.selected = recommended_profiles.contains(&profile.id);
        }
        self.selection_confirmation.pending = None;
        self.selection_confirmation.confirmed_sensitive.clear();
        self.invalidate_analysis();
    }

    pub fn deselect_all(&mut self) {
        for rule in &mut self.rules {
            rule.selected = false;
        }
        for profile in &mut self.browser_profiles {
            profile.selected = false;
        }
        self.selection_confirmation.pending = None;
        self.selection_confirmation.confirmed_sensitive.clear();
        self.invalidate_analysis();
    }

    pub fn set_dashboard_item(
        &mut self,
        category: CleanupCategory,
        key_name: &str,
        selected: bool,
    ) {
        let mut changed = false;
        for rule in self.rules.iter_mut().filter(|rule| {
            rule.dashboard_category == Some(category)
                && rule.is_available()
                && matches!(
                    &rule.action,
                    CleanupPageAction::CleanmgrHandler { key_name: value }
                        if value.eq_ignore_ascii_case(key_name)
                            && crate::maintenance::cleanmgr::handler_is_automatic(value)
                )
        }) {
            changed |= rule.selected != selected;
            rule.selected = selected;
        }
        if changed {
            self.invalidate_analysis();
        }
    }

    pub fn sync_dashboard_category(&self, category: CleanupCategory) -> Option<bool> {
        let matching = self
            .rules
            .iter()
            .filter(|rule| {
                rule.dashboard_category == Some(category)
                    && rule.is_available()
                    && matches!(
                        &rule.action,
                        CleanupPageAction::CleanmgrHandler { key_name }
                            if crate::maintenance::cleanmgr::handler_is_automatic(key_name)
                    )
            })
            .collect::<Vec<_>>();
        if matching.is_empty() { None } else { Some(matching.iter().any(|rule| rule.selected)) }
    }

    pub fn resolve_rule_conflicts(&mut self, preferred_id: &str) {
        let conflicts = self
            .rules
            .iter()
            .find(|rule| rule.id == preferred_id && rule.selected && rule.is_available())
            .map(|rule| rule.conflicts.clone())
            .unwrap_or_default();
        for conflict in conflicts {
            if let Some(rule) = self.rules.iter_mut().find(|rule| rule.id == conflict) {
                rule.selected = false;
                self.selection_confirmation.confirmed_sensitive.remove(&rule.id);
            }
        }
        self.selection_dirty = true;
    }

    pub fn save_selection(&mut self) -> Result<(), String> {
        let path = selection_file_path()?;
        let parent = path.parent().ok_or_else(|| "dossier de préférences invalide".to_owned())?;
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let mut lines = Vec::with_capacity(self.rules.len() + self.browser_profiles.len());
        lines.push("version=1".to_owned());
        lines.extend(
            self.rules
                .iter()
                .map(|rule| format!("rule.{}={}", rule.id, if rule.selected { 1 } else { 0 })),
        );
        lines.extend(self.browser_profiles.iter().map(|profile| {
            format!("profile.{}={}", profile.id, if profile.selected { 1 } else { 0 })
        }));
        fs::write(path, lines.join("\n")).map_err(|error| error.to_string())?;
        self.selection_dirty = false;
        Ok(())
    }

    fn apply_saved_selection(&mut self) {
        self.selection_confirmation = CleanupSelectionConfirmation::default();
        let Ok(path) = selection_file_path() else { return };
        let Ok(contents) = fs::read_to_string(path) else { return };
        let mut rules = HashMap::new();
        let mut profiles = HashMap::new();
        for line in contents.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let selected = matches!(value.trim(), "1" | "true");
            if let Some(id) = key.strip_prefix("rule.") {
                rules.insert(id.to_owned(), selected);
            } else if let Some(id) = key.strip_prefix("profile.") {
                profiles.insert(id.to_owned(), selected);
            }
        }
        for rule in &mut self.rules {
            if let Some(selected) = rules.get(&rule.id) {
                rule.selected = *selected && rule.is_available();
            }
        }
        for profile in &mut self.browser_profiles {
            if let Some(selected) = profiles.get(&profile.id) {
                profile.selected = *selected;
            }
        }
        let selected_profiles_without_rules = self
            .browser_profiles
            .iter()
            .filter(|profile| {
                profile.selected
                    && !self.rules.iter().any(|rule| {
                        rule.group_id.as_deref() == Some(profile.id.as_str())
                            && rule.selected
                            && rule.is_available()
                    })
            })
            .map(|profile| profile.id.clone())
            .collect::<Vec<_>>();
        for profile_id in selected_profiles_without_rules {
            for rule in self
                .rules
                .iter_mut()
                .filter(|rule| rule.group_id.as_deref() == Some(profile_id.as_str()))
            {
                rule.selected = rule.is_available()
                    && rule.selected_by_default
                    && rule.risk != CleanupRisk::Sensitive;
            }
        }
    }

    pub fn spawn_analysis(&self) -> CleanupPageTask {
        Self::spawn_analysis_for(self.clone())
    }

    pub fn spawn_discovery() -> CleanupPageTask {
        let (sender, events) = mpsc::channel();
        let cancel_requested = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel_requested);
        thread::Builder::new()
            .name("assistools-cleanup-page-discovery".to_owned())
            .spawn(move || {
                if worker_cancel.load(Ordering::Acquire) {
                    return;
                }
                let catalog = CleanupCatalog::discover();
                if !worker_cancel.load(Ordering::Acquire) {
                    let _ = sender.send(CleanupPageEvent::AnalysisFinished(catalog));
                }
            })
            .expect("impossible de créer le worker de découverte du nettoyage");
        CleanupPageTask { events, cancel_requested }
    }

    fn spawn_analysis_for(mut catalog: Self) -> CleanupPageTask {
        let (sender, events) = mpsc::channel();
        let cancel_requested = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel_requested);
        thread::Builder::new()
            .name("assistools-cleanup-page-analysis".to_owned())
            .spawn(move || {
                let analysis = catalog.analyze(&worker_cancel, |fraction, message| {
                    let _ = sender.send(CleanupPageEvent::Progress { fraction, message });
                });
                match analysis {
                    Ok(()) => {
                        if !worker_cancel.load(Ordering::Acquire) {
                            catalog.last_analyzed = Some(SystemTime::now());
                            catalog.analysis_complete = true;
                            catalog.analysis_progress = 1.0;
                            let _ = sender.send(CleanupPageEvent::AnalysisFinished(catalog));
                        }
                    }
                    Err(error) => {
                        let _ = sender.send(CleanupPageEvent::Failed(error));
                    }
                }
            })
            .expect("impossible de créer le worker d'analyse du nettoyage");
        CleanupPageTask { events, cancel_requested }
    }

    pub fn spawn_run(&self, confirmed_sensitive: bool) -> CleanupPageTask {
        let catalog = self.clone();
        self.spawn_run_for_catalog(catalog, confirmed_sensitive)
    }

    pub fn spawn_browser_run(&self, confirmed_sensitive: bool) -> CleanupPageTask {
        let mut catalog = self.clone();
        for rule in &mut catalog.rules {
            if rule.section != CleanupSection::Browsers {
                rule.selected = false;
            }
        }
        self.spawn_run_for_catalog(catalog, confirmed_sensitive)
    }

    fn spawn_run_for_catalog(
        &self,
        catalog: CleanupCatalog,
        confirmed_sensitive: bool,
    ) -> CleanupPageTask {
        let (sender, events) = mpsc::channel();
        let cancel_requested = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel_requested);
        thread::Builder::new()
            .name("assistools-cleanup-page-run".to_owned())
            .spawn(move || {
                let report = run_selected(
                    catalog,
                    confirmed_sensitive,
                    &worker_cancel,
                    |fraction, message| {
                        let _ = sender.send(CleanupPageEvent::RunProgress { fraction, message });
                    },
                );
                let _ = sender.send(CleanupPageEvent::RunFinished(report));
            })
            .expect("impossible de créer le worker de nettoyage");
        CleanupPageTask { events, cancel_requested }
    }

    fn analyze<F>(&mut self, cancel: &AtomicBool, mut progress: F) -> Result<(), String>
    where
        F: FnMut(f32, String),
    {
        for rule in &mut self.rules {
            rule.analysis = RuleAnalysis::default();
            if matches!(rule.action, CleanupPageAction::CleanmgrHandler { .. }) {
                rule.unavailable_reason = None;
            }
        }
        let selected = self
            .rules
            .iter()
            .enumerate()
            .filter_map(|(index, rule)| {
                (rule.selected && rule.is_available() && group_is_enabled(self, rule))
                    .then_some((rule.analysis_priority(), index))
            })
            .collect::<Vec<_>>();
        let total = selected.len().max(1);
        let mut total_candidates = 0usize;
        let mut captured_paths = HashSet::new();
        for (step, (_, index)) in selected.into_iter().enumerate() {
            if cancel.load(Ordering::Acquire) {
                break;
            }
            let process_names = self.rules[index]
                .group_id
                .as_deref()
                .and_then(|id| self.browser_profiles.iter().find(|profile| profile.id == id))
                .map(|profile| profile.process_names.clone());
            let rule = &mut self.rules[index];
            progress(step as f32 / total as f32, format!("Analyse : {}", rule.name));
            match &rule.action {
                CleanupPageAction::CleanmgrHandler { key_name } => {
                    match crate::maintenance::cleanmgr::measure_handler(key_name, cancel) {
                        Ok(bytes) => {
                            rule.analysis = RuleAnalysis {
                                bytes_recoverable: bytes,
                                ..RuleAnalysis::default()
                            };
                        }
                        Err(error) => {
                            rule.analysis =
                                RuleAnalysis { warnings: vec![error], ..RuleAnalysis::default() };
                        }
                    }
                }
                CleanupPageAction::FileHistoryVersions => {
                    rule.analysis.warnings.push(
                        "La taille n’est pas estimée; Windows conserve la dernière version de chaque fichier protégé."
                            .to_owned(),
                    );
                    if crate::maintenance::cleanmgr::file_history_status()
                        == crate::maintenance::cleanmgr::FileHistoryStatus::NoTarget
                    {
                        rule.analysis.warnings.push(
                            "Aucune destination de l’Historique des fichiers n’est configurée pour ce compte.".to_owned(),
                        );
                    }
                }
                CleanupPageAction::Filesystem { targets, minimum_age } => {
                    let roots =
                        targets.iter().map(|target| target.root.clone()).collect::<Vec<_>>();
                    let mut analysis =
                        RuleAnalysis { bytes_recoverable: Some(0), ..RuleAnalysis::default() };
                    let mut candidates = Vec::new();
                    for target in targets {
                        if cancel.load(Ordering::Acquire) {
                            break;
                        }
                        let result = cleanup::analyze_targets_detailed_with_age(
                            std::slice::from_ref(target),
                            &roots,
                            cancel,
                            *minimum_age,
                        );
                        let Some(result) = result.into_iter().next() else { continue };
                        analysis.candidates_truncated |= result.candidates_truncated;
                        let remaining = MAX_RULE_CANDIDATES.saturating_sub(candidates.len()).min(
                            MAX_TOTAL_CANDIDATES
                                .saturating_sub(total_candidates.saturating_add(candidates.len())),
                        );
                        let mut accepted = 0usize;
                        for candidate in result.candidates {
                            if !captured_paths.insert(normalized(&candidate.path)) {
                                continue;
                            }
                            if accepted >= remaining {
                                analysis.candidates_truncated = true;
                                break;
                            }
                            analysis.bytes_recoverable = Some(
                                analysis
                                    .bytes_recoverable
                                    .unwrap_or(0)
                                    .saturating_add(candidate.size),
                            );
                            candidates.push(candidate);
                            accepted += 1;
                        }
                        analysis.warnings.extend(
                            result
                                .warnings
                                .into_iter()
                                .take(32usize.saturating_sub(analysis.warnings.len())),
                        );
                    }
                    if let Some(process_names) = process_names {
                        if let Some(reason) = browser_process_running(&process_names) {
                            analysis.warnings.push(format!(
                                "Le navigateur sera fermé avant le nettoyage : {reason}"
                            ));
                        }
                    }
                    total_candidates = total_candidates.saturating_add(candidates.len());
                    analysis.candidates = Arc::new(candidates);
                    rule.analysis = analysis;
                }
                _ => {}
            }
        }
        self.analysis_message = if cancel.load(Ordering::Acquire) {
            "Analyse annulée".to_owned()
        } else {
            "Analyse terminée".to_owned()
        };
        progress(1.0, self.analysis_message.clone());
        Ok(())
    }
    fn discover_general_rules(&mut self) {
        self.add_cleanmgr_rules();
    }
    fn add_cleanmgr_rules(&mut self) {
        for key_name in crate::maintenance::cleanmgr::registered_handler_keys() {
            let Some(handler) = crate::maintenance::cleanmgr::handler_spec(&key_name) else {
                self.push_cleanmgr_rule(
                    format!("cleanmgr.{}", normalize_rule_id(&key_name)),
                    &key_name,
                    &key_name,
                    "Option Cleanmgr enregistrée par Windows mais absente du catalogue Assistools.",
                    "Son comportement dépend du gestionnaire indiqué par Windows; vérifiez cette option avant de confirmer.",
                    CleanupRisk::Sensitive,
                    false,
                    Some("Confirmer l’exécution de cette option Cleanmgr non documentée.".to_owned()),
                    cleanmgr_locations(&key_name),
                );
                continue;
            };
            let risk = match handler.risk {
                crate::maintenance::cleanmgr::HandlerRisk::Routine => CleanupRisk::Routine,
                crate::maintenance::cleanmgr::HandlerRisk::Optional => CleanupRisk::Optional,
                crate::maintenance::cleanmgr::HandlerRisk::Sensitive => CleanupRisk::Sensitive,
            };
            self.push_cleanmgr_rule(
                format!("cleanmgr.{}", normalize_rule_id(handler.key_name)),
                handler.key_name,
                handler.name,
                handler.description,
                handler.consequence,
                risk,
                handler.selected_by_default,
                handler.confirmation.map(str::to_owned),
                cleanmgr_locations(handler.key_name),
            );
        }
    }
    fn push_cleanmgr_rule(
        &mut self,
        id: String,
        key_name: &str,
        name: &str,
        description: &str,
        consequence: &str,
        risk: CleanupRisk,
        default: bool,
        confirmation: Option<String>,
        location: Vec<String>,
    ) {
        let is_file_history_versions = key_name.eq_ignore_ascii_case("User file versions");
        let action = if is_file_history_versions {
            CleanupPageAction::FileHistoryVersions
        } else {
            CleanupPageAction::CleanmgrHandler { key_name: key_name.to_owned() }
        };
        let unavailable_reason = is_file_history_versions
            .then(crate::maintenance::cleanmgr::file_history_manager_availability)
            .and_then(Result::err);
        self.push_rule(CleanupRule {
            id,
            section: CleanupSection::WindowsNativeCleanup,
            group_id: None,
            name: name.to_owned(),
            description: description.to_owned(),
            consequence: consequence.to_owned(),
            location,
            selected_by_default: default,
            selected: default,
            risk,
            unavailable_reason,
            confirmation,
            dashboard_category: Some(CleanupCategory::Cleanmgr),
            windows_compatibility: String::new(),
            required_privileges: String::new(),
            exclusions: Vec::new(),
            dependencies: Vec::new(),
            conflicts: Vec::new(),
            references: Vec::new(),
            action,
            analysis: RuleAnalysis::default(),
        });
    }
    fn discover_browser_profiles(&mut self) {
        let Ok(local) = paths::local_app_data_directory() else { return };
        let Ok(roaming) = paths::roaming_app_data_directory() else { return };
        let mut candidates = Vec::new();
        let mut chromium_candidates = vec![
            (
                "brave".to_owned(),
                "Brave".to_owned(),
                local.join("BraveSoftware\\Brave-Browser\\User Data"),
                None,
                vec!["brave.exe".to_owned()],
            ),
            (
                "opera".to_owned(),
                "Opera".to_owned(),
                roaming.join("Opera Software\\Opera Stable"),
                Some(local.join("Opera Software\\Opera Stable")),
                vec!["opera.exe".to_owned()],
            ),
            (
                "opera-gx".to_owned(),
                "Opera GX".to_owned(),
                roaming.join("Opera Software\\Opera GX Stable"),
                Some(local.join("Opera Software\\Opera GX Stable")),
                vec!["opera.exe".to_owned()],
            ),
        ];
        chromium_candidates.extend(
            chrome_user_data_roots(&local).into_iter().map(|(id, browser, root)| {
                (id, browser, root, None, vec!["chrome.exe".to_owned()])
            }),
        );
        for (id, browser, root, cache_root, process_names) in chromium_candidates {
            candidates.extend(chromium_profiles(
                &id,
                &browser,
                &root,
                cache_root.as_deref(),
                process_names,
            ));
        }
        for (id, browser, root) in edge_user_data_roots(&local) {
            candidates.extend(chromium_profiles(
                &id,
                &browser,
                &root,
                None,
                vec!["msedge.exe".to_owned()],
            ));
        }
        let mut firefox_roots = vec![FirefoxProfileRoots {
            roaming_root: roaming.join("Mozilla\\Firefox"),
            local_root: local.join("Mozilla\\Firefox"),
            package_version: None,
        }];
        if let (Some(environment_roaming), Some(environment_local)) = (
            std::env::var_os("APPDATA").map(PathBuf::from).filter(|path| path.is_absolute()),
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|path| path.is_absolute()),
        ) {
            let environment_roaming = environment_roaming.join("Mozilla\\Firefox");
            let environment_local = environment_local.join("Mozilla\\Firefox");
            if normalized(&environment_roaming) != normalized(&firefox_roots[0].roaming_root)
                || normalized(&environment_local) != normalized(&firefox_roots[0].local_root)
            {
                firefox_roots.push(FirefoxProfileRoots {
                    roaming_root: environment_roaming,
                    local_root: environment_local,
                    package_version: None,
                });
            }
            if let Some(environment_local) = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .filter(|path| normalized(path) != normalized(&local))
            {
                firefox_roots.extend(firefox_msix_profile_roots(&environment_local));
            }
        }
        let mut firefox_seen = HashSet::new();
        firefox_roots.extend(firefox_msix_profile_roots(&local));
        for roots in firefox_roots {
            for mut profile in firefox_profiles(&roots.roaming_root, &roots.local_root) {
                if let Some(version) = &roots.package_version {
                    profile.profile_name = format!("{version} · {}", profile.profile_name);
                }
                if firefox_seen.insert(normalized(&profile.profile_path)) {
                    candidates.push(profile);
                }
            }
        }
        self.browser_profiles = candidates;

        for profile in self.browser_profiles.clone() {
            let group = profile.id.clone();
            let cache_root = profile.cache_path.clone();
            if profile.browser == "Mozilla Firefox" {
                self.add_browser_rule(&profile, &group, "cache-pages", "Cache réseau", 
                    "Fichiers réseau conservés dans le cache2 local de ce profil Firefox.",
                    "Les pages et ressources seront téléchargées de nouveau à leur prochaine visite.",
                    vec![cache_root.join("cache2")], true, CleanupRisk::Routine);
                self.push_unavailable(format!("browser.{}.cache-code", group), CleanupSection::Browsers,
                    "Cache JavaScript", "Cache JavaScript ou WebAssembly propre à Firefox.",
                    "Désactivé : Firefox ne fournit pas un cache JavaScript indépendant que cette règle pourrait distinguer de manière fiable.",
                    true, CleanupRisk::Routine, vec![cache_root.join("startupCache").display().to_string()], Some(group.clone()));
                self.add_browser_cookie_rule(&profile, &group);
            } else {
                self.add_browser_rule(
                    &profile,
                    &group,
                    "cache-pages",
                    "Cache des pages Internet",
                    "Ressources de pages mises en cache pour accélérer les visites suivantes.",
                    "Les pages seront rechargées depuis Internet à leur prochaine visite.",
                    chromium_cache_paths(&profile, &["Cache", "Media Cache"]),
                    true,
                    CleanupRisk::Routine,
                );
                self.add_browser_rule(&profile, &group, "cache-code", "Cache du code JavaScript",
                    "Code JavaScript et WebAssembly compilé ou mis en cache par le navigateur.",
                    "Le code sera recompilé ou retéléchargé; le premier chargement peut être plus lent.",
                    chromium_cache_paths(&profile, &["Code Cache"]), true, CleanupRisk::Routine);
            }
            let crash_paths = browser_crash_paths(&profile);
            self.add_browser_rule(&profile, &group, "crash-reports", "Anciens rapports de plantage", 
                "Rapports déjà écrits après un plantage du navigateur.",
                "Seuls les rapports de plus de 30 jours sont supprimés; les fichiers encore utilisés restent protégés.",
                crash_paths, true, CleanupRisk::Routine);
            if profile.browser != "Mozilla Firefox" {
                let graphics = chromium_cache_paths(
                    &profile,
                    &[
                        "GPUCache",
                        "ShaderCache",
                        "GrShaderCache",
                        "GraphiteDawnCache",
                        "DawnGraphiteCache",
                        "DawnWebGPUCache",
                    ],
                );
                self.add_browser_rule(
                    &profile,
                    &group,
                    "cache-graphics",
                    "Cache graphique",
                    "Caches de shaders et de rendu conservés par Chromium et le pilote graphique.",
                    "Le navigateur ou le pilote reconstruira ces fichiers; le premier affichage peut être temporairement plus lent.",
                    graphics,
                    false,
                    CleanupRisk::Optional,
                );
                self.add_browser_cookie_rule(&profile, &group);
                let history = chromium_database_files(&profile.profile_path, &["History"]);
                self.add_browser_file_rule(
                    &profile,
                    &group,
                    "history-downloads",
                    "Historique et liste des téléchargements",
                    "Historique local des pages visitées et liste des téléchargements de ce profil.",
                    "Les entrées d'historique seront effacées; les fichiers téléchargés sur le disque ne sont pas supprimés.",
                    history,
                    Some("Confirmer l'effacement de l'historique et de la liste des téléchargements.".to_owned()),
                );
                let site_data = ["Local Storage", "IndexedDB", "Service Worker", "WebStorage"]
                    .into_iter()
                    .map(|name| profile.profile_path.join(name))
                    .collect();
                self.add_browser_rule(
                    &profile,
                    &group,
                    "site-data",
                    "Données locales des sites",
                    "Stockage hors ligne, IndexedDB et données de service workers de ce profil.",
                    "Les sites peuvent vous déconnecter, perdre leurs préférences ou leurs brouillons hors ligne; les données synchronisées à distance ne sont pas effacées.",
                    site_data,
                    false,
                    CleanupRisk::Sensitive,
                );
                self.add_browser_session_rule(&profile, &group);
                let passwords = chromium_database_files(
                    &profile.profile_path,
                    &["Login Data", "Login Data For Account", "Web Data"],
                );
                self.add_browser_file_rule(
                    &profile,
                    &group,
                    "saved-credentials",
                    "Mots de passe et formulaires enregistrés",
                    "Bases locales de mots de passe, adresses et formulaires de ce profil.",
                    "Les mots de passe, adresses et formulaires enregistrés dans ce profil seront supprimés de cet appareil.",
                    passwords,
                    Some("Confirmer la suppression des mots de passe et formulaires enregistrés de ce profil.".to_owned()),
                );
            }
            if profile.browser == "Mozilla Firefox" {
                self.push_unavailable(format!("browser.{}.cache-startup", group), CleanupSection::Browsers,
                    "Cache de démarrage Firefox", "Cache de démarrage du profil Firefox.",
                    "Désactivé : ce cache ne correspond pas à un cache JavaScript indépendant; son chemin local est séparé du profil persistant.", false,
                    CleanupRisk::Optional, vec![profile.cache_path.join("startupCache").display().to_string()], Some(group));
            }
        }
    }

    fn add_browser_cookie_rule(&mut self, profile: &CleanupBrowserProfile, group: &str) {
        let names: &[&str] = if profile.browser == "Mozilla Firefox" {
            &["cookies.sqlite"]
        } else {
            &["Network\\Cookies", "Cookies"]
        };
        self.add_browser_file_rule(
            profile,
            group,
            "cookies",
            "Cookies et sessions de sites",
            "Cookies locaux du profil navigateur sélectionné.",
            "Les sites pourront vous déconnecter et leurs préférences locales seront effacées; les mots de passe et favoris restent intacts.",
            chromium_database_files(&profile.profile_path, names),
            Some("Confirmer l'effacement des cookies et sessions de sites de ce profil.".to_owned()),
        );
    }

    fn add_browser_rule(
        &mut self,
        profile: &CleanupBrowserProfile,
        group: &str,
        slug: &str,
        name: &str,
        description: &str,
        consequence: &str,
        roots: Vec<PathBuf>,
        default: bool,
        risk: CleanupRisk,
    ) {
        let targets = existing_directory_targets(&roots, "Cache navigateur");
        // Browser data is guarded by a live-process check before deletion, so
        // cache files do not need an arbitrary 48-hour age threshold here.
        let minimum_age = if slug == "crash-reports" { AGE_ARCHIVE } else { Duration::ZERO };
        let confirmation = (risk == CleanupRisk::Sensitive).then(|| {
            "Confirmer la suppression de ces données personnelles du profil navigateur.".to_owned()
        });
        self.push_rule(CleanupRule {
            id: format!("browser.{}.{}", profile.id, slug),
            section: CleanupSection::Browsers,
            group_id: Some(group.to_owned()),
            name: name.to_owned(),
            description: description.to_owned(),
            consequence: consequence.to_owned(),
            location: roots.iter().map(|path| path.display().to_string()).collect(),
            selected_by_default: default,
            selected: false,
            risk,
            unavailable_reason: None,
            confirmation,
            dashboard_category: None,
            windows_compatibility: String::new(),
            required_privileges: String::new(),
            exclusions: Vec::new(),
            dependencies: Vec::new(),
            conflicts: Vec::new(),
            references: Vec::new(),
            action: CleanupPageAction::Filesystem { targets, minimum_age },
            analysis: RuleAnalysis { bytes_recoverable: Some(0), ..RuleAnalysis::default() },
        });
    }

    fn add_browser_session_rule(&mut self, profile: &CleanupBrowserProfile, group: &str) {
        let session_directory = profile.profile_path.join("Sessions");
        let legacy_files = ["Current Session", "Current Tabs", "Last Session", "Last Tabs"]
            .into_iter()
            .map(|name| profile.profile_path.join(name))
            .collect::<Vec<_>>();
        let mut targets = existing_directory_targets(
            std::slice::from_ref(&session_directory),
            "Session navigateur",
        );
        targets.extend(
            legacy_files
                .iter()
                .flat_map(|path| existing_file_targets(path, "Fichier de session navigateur")),
        );
        let location = std::iter::once(session_directory)
            .chain(legacy_files)
            .map(|path| path.display().to_string())
            .collect();
        self.push_rule(CleanupRule {
            id: format!("browser.{}.sessions", profile.id),
            section: CleanupSection::Browsers,
            group_id: Some(group.to_owned()),
            name: "Fichiers de session du profil".to_owned(),
            description: "Sessions Chromium contenant les onglets et fenêtres récemment ouverts."
                .to_owned(),
            consequence:
                "La restauration des onglets et fenêtres précédemment ouverts sera effacée."
                    .to_owned(),
            location,
            selected_by_default: false,
            selected: false,
            risk: CleanupRisk::Sensitive,
            unavailable_reason: None,
            confirmation: Some(
                "Confirmer l'effacement des fichiers de session de ce profil.".to_owned(),
            ),
            dashboard_category: None,
            windows_compatibility: String::new(),
            required_privileges: String::new(),
            exclusions: Vec::new(),
            dependencies: Vec::new(),
            conflicts: Vec::new(),
            references: Vec::new(),
            action: CleanupPageAction::Filesystem { targets, minimum_age: Duration::ZERO },
            analysis: RuleAnalysis { bytes_recoverable: Some(0), ..RuleAnalysis::default() },
        });
    }

    fn add_browser_file_rule(
        &mut self,
        profile: &CleanupBrowserProfile,
        group: &str,
        slug: &str,
        name: &str,
        description: &str,
        consequence: &str,
        files: Vec<PathBuf>,
        confirmation: Option<String>,
    ) {
        let targets = files
            .iter()
            .flat_map(|path| existing_file_targets(path, "Donnée du profil navigateur"))
            .collect::<Vec<_>>();
        let location = files.iter().map(|path| path.display().to_string()).collect();
        self.push_rule(CleanupRule {
            id: format!("browser.{}.{}", profile.id, slug),
            section: CleanupSection::Browsers,
            group_id: Some(group.to_owned()),
            name: name.to_owned(),
            description: description.to_owned(),
            consequence: consequence.to_owned(),
            location,
            selected_by_default: false,
            selected: false,
            risk: CleanupRisk::Sensitive,
            unavailable_reason: None,
            confirmation,
            dashboard_category: None,
            windows_compatibility: String::new(),
            required_privileges: String::new(),
            exclusions: Vec::new(),
            dependencies: Vec::new(),
            conflicts: Vec::new(),
            references: Vec::new(),
            action: CleanupPageAction::Filesystem { targets, minimum_age: Duration::ZERO },
            analysis: RuleAnalysis { bytes_recoverable: Some(0), ..RuleAnalysis::default() },
        });
    }

    fn push_unavailable(
        &mut self,
        id: impl Into<String>,
        section: CleanupSection,
        name: &str,
        description: &str,
        consequence: &str,
        default: bool,
        risk: CleanupRisk,
        location: Vec<String>,
        group_id: Option<String>,
    ) {
        self.push_rule(CleanupRule {
            id: id.into(),
            section,
            group_id,
            name: name.to_owned(),
            description: description.to_owned(),
            consequence: consequence.to_owned(),
            location,
            selected_by_default: default,
            selected: false,
            risk,
            unavailable_reason: Some(consequence.to_owned()),
            confirmation: None,
            dashboard_category: None,
            windows_compatibility: String::new(),
            required_privileges: String::new(),
            exclusions: Vec::new(),
            dependencies: Vec::new(),
            conflicts: Vec::new(),
            references: Vec::new(),
            action: CleanupPageAction::Unavailable,
            analysis: RuleAnalysis::default(),
        });
    }

    fn push_rule(&mut self, mut rule: CleanupRule) {
        rule.windows_compatibility =
            "Windows 10 et 11; seuls les chemins et opérations indiqués sont considérés".to_owned();
        rule.required_privileges = if rule.section == CleanupSection::Browsers {
            "Compte Windows du profil détecté; aucun autre profil n'est parcouru".to_owned()
        } else {
            "Assistools s'exécute avec le manifeste administrateur; seuls les chemins autorisés par cette règle sont traités".to_owned()
        };
        if matches!(rule.action, CleanupPageAction::Filesystem { .. }) {
            rule.exclusions = vec![
                "Racines de volume et chemins hors de la liste de la règle".to_owned(),
                "Points de réanalyse, chemins réseau et supports amovibles".to_owned(),
                "Fichiers trop récents, liés physiquement ou modifiés depuis l'analyse".to_owned(),
                "Fichiers verrouillés ou refusés par Windows".to_owned(),
            ];
        }
        if let Some(group) = &rule.group_id {
            rule.dependencies.push(group.clone());
        }
        if rule.risk == CleanupRisk::Sensitive {
            rule.selected_by_default = false;
            rule.selected = false;
        }
        rule.references = references_for_rule(&rule.id);
        if matches!(&rule.action, CleanupPageAction::Filesystem { .. }) {
            rule.references.insert(
                0,
                "https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-findfirstfileexw",
            );
        }
        self.rules.push(rule);
    }
}

fn references_for_rule(id: &str) -> Vec<&'static str> {
    if id.starts_with("cleanmgr.") {
        vec![
            "https://learn.microsoft.com/en-us/windows/win32/api/emptyvc/nf-emptyvc-iemptyvolumecache-getspaceused",
            "https://learn.microsoft.com/en-us/windows/win32/api/emptyvc/nf-emptyvc-iemptyvolumecache-purge",
            "https://learn.microsoft.com/en-us/windows/win32/lwef/disk-cleanup",
        ]
    } else if id.starts_with("browser.firefox") {
        vec![
            "https://firefox-source-docs.mozilla.org/toolkit/profile/index.html",
            "https://github.com/bleachbit/bleachbit/blob/master/cleaners/firefox.xml",
        ]
    } else if id.starts_with("browser.") {
        vec![
            "https://chromium.googlesource.com/chromium/src/+/HEAD/docs/user_data_dir.md",
            "https://github.com/bleachbit/bleachbit/blob/master/cleaners/google_chrome.xml",
            "https://github.com/bleachbit/bleachbit/tree/master/cleaners",
        ]
    } else {
        Vec::new()
    }
}
fn normalize_rule_id(value: &str) -> String {
    value
        .chars()
        .map(
            |character| {
                if character.is_ascii_alphanumeric() { character.to_ascii_lowercase() } else { '-' }
            },
        )
        .collect()
}

fn cleanmgr_locations(key_name: &str) -> Vec<String> {
    let location = match key_name {
        "Active Setup Temp Folders" => {
            "%WINDIR%\\msdownld.tmp et dossiers temporaires de configuration reconnus par Windows"
        }
        "Temporary Setup Files" => {
            "Lecteur système : $Windows.~BT et fichiers Setup validés par Cleanmgr"
        }
        "Setup Log Files" => {
            "%WINDIR%\\setup*.log, %WINDIR%\\setup*.old, %WINDIR%\\setuplog.txt et %WINDIR%\\winnt32.log"
        }
        "Windows Upgrade Log Files" => "%WINDIR%\\Panther : journaux de mise à niveau Windows",
        "Upgrade Discarded Files" => "Lecteur système : $WINDOWS.~Q, $INPLACE.~TR et $Windows.~LS",
        _ => "Emplacement déterminé et parcouru par le gestionnaire natif Cleanmgr",
    };
    vec![location.to_owned()]
}

fn group_is_enabled(catalog: &CleanupCatalog, rule: &CleanupRule) -> bool {
    rule.group_id.as_ref().is_none_or(|id| {
        catalog.browser_profiles.iter().any(|profile| profile.id == *id && profile.selected)
    })
}

fn existing_directory_targets(roots: &[PathBuf], label: &'static str) -> Vec<CleanupTarget> {
    roots
        .iter()
        .filter(|root| valid_existing_directory(root))
        .map(|root| CleanupTarget { label, root: root.clone() })
        .collect()
}

fn existing_file_targets(path: &Path, label: &'static str) -> Vec<CleanupTarget> {
    if !path.is_absolute() || cleanup::is_reparse_point(path) {
        return Vec::new();
    }
    let Ok(metadata) = fs::symlink_metadata(path) else { return Vec::new() };
    if !metadata.is_file() || is_network_or_removable(path) {
        return Vec::new();
    }
    let Ok(canonical) = path.canonicalize() else { return Vec::new() };
    if normalized(path) != normalized(&canonical) {
        return Vec::new();
    }
    vec![CleanupTarget { label, root: path.to_path_buf() }]
}

#[cfg(windows)]
fn read_machine_registry_expanded_string(
    subkey: &str,
    value_name: &str,
) -> Result<Option<PathBuf>, String> {
    use std::{mem::size_of, os::windows::ffi::OsStrExt};

    use windows_sys::Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW},
    };

    let subkey = std::ffi::OsStr::new(subkey).encode_wide().chain([0]).collect::<Vec<_>>();
    let value_name = std::ffi::OsStr::new(value_name).encode_wide().chain([0]).collect::<Vec<_>>();
    let mut buffer = vec![0u16; 32_768];
    let mut byte_length = (buffer.len() * size_of::<u16>()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_EXPAND_SZ | RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut byte_length,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != 0 {
        return Err(format!("RegGetValueW a renvoyé le code {status}"));
    }
    let units = (byte_length as usize / size_of::<u16>()).min(buffer.len());
    let length = buffer[..units].iter().position(|unit| *unit == 0).unwrap_or(units);
    if length == 0 {
        return Ok(None);
    }
    let value = String::from_utf16(&buffer[..length])
        .map_err(|error| format!("valeur de registre illisible : {error}"))?;
    Ok(Some(PathBuf::from(value)))
}

#[cfg(not(windows))]
fn read_machine_registry_expanded_string(
    _subkey: &str,
    _value_name: &str,
) -> Result<Option<PathBuf>, String> {
    Err("la lecture du registre est disponible uniquement sous Windows".to_owned())
}

#[cfg(windows)]
fn read_user_registry_expanded_string(
    subkey: &str,
    value_name: &str,
) -> Result<Option<PathBuf>, String> {
    use std::{mem::size_of, os::windows::ffi::OsStrExt};

    use windows_sys::Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW},
    };

    let subkey = std::ffi::OsStr::new(subkey).encode_wide().chain([0]).collect::<Vec<_>>();
    let value_name = std::ffi::OsStr::new(value_name).encode_wide().chain([0]).collect::<Vec<_>>();
    let mut buffer = vec![0u16; 32_768];
    let mut byte_length = (buffer.len() * size_of::<u16>()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value_name.as_ptr(),
            RRF_RT_REG_EXPAND_SZ | RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut byte_length,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != 0 {
        return Err(format!("RegGetValueW a renvoyé le code {status}"));
    }
    let units = (byte_length as usize / size_of::<u16>()).min(buffer.len());
    let length = buffer[..units].iter().position(|unit| *unit == 0).unwrap_or(units);
    if length == 0 {
        return Ok(None);
    }
    let value = String::from_utf16(&buffer[..length])
        .map_err(|error| format!("valeur de registre illisible : {error}"))?;
    Ok(Some(PathBuf::from(value)))
}

#[cfg(not(windows))]
fn read_user_registry_expanded_string(
    _subkey: &str,
    _value_name: &str,
) -> Result<Option<PathBuf>, String> {
    Err("la lecture du registre est disponible uniquement sous Windows".to_owned())
}

fn valid_existing_directory(path: &Path) -> bool {
    if !path.is_absolute() || cleanup::is_reparse_point(path) {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(path) else { return false };
    if !meta.is_dir() {
        return false;
    }
    let Ok(canonical) = path.canonicalize() else { return false };
    normalized(path) == normalized(&canonical) && !is_network_or_removable(path)
}

fn is_network_or_removable(_path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{
            Storage::FileSystem::GetDriveTypeW, System::WindowsProgramming::DRIVE_FIXED,
        };
        let raw = _path.to_string_lossy();
        let value = if let Some(path) = raw.strip_prefix(r"\\?\") {
            if path.get(..4).is_some_and(|prefix| prefix.eq_ignore_ascii_case("UNC\\")) {
                return true;
            }
            path
        } else {
            if raw.starts_with("\\\\") {
                return true;
            }
            raw.as_ref()
        };
        let Some(drive) = value.as_bytes().get(0..2).filter(|prefix| prefix[1] == b':') else {
            return true;
        };
        let root = format!("{}:\\", drive[0] as char);
        let mut wide = std::ffi::OsStr::new(&root).encode_wide().collect::<Vec<_>>();
        wide.push(0);
        let drive = unsafe { GetDriveTypeW(wide.as_ptr()) };
        drive != DRIVE_FIXED
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn normalized(path: &Path) -> String {
    let mut value =
        path.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_ascii_lowercase();
    if let Some(stripped) = value.strip_prefix("//?/") {
        value = stripped.to_owned();
    }
    value
}
fn safe_id_segment(value: &str) -> String {
    value
        .chars()
        .map(
            |character| {
                if character.is_ascii_alphanumeric() { character.to_ascii_lowercase() } else { '-' }
            },
        )
        .collect()
}

fn selection_file_path() -> Result<PathBuf, String> {
    let root = paths::local_app_data_directory()?;
    let profile = paths::profile_directory()?;
    if !is_path_child(&root, &profile) || !valid_existing_directory(&root) {
        return Err(
            "LocalAppData n'appartient pas au profil Windows courant ou n'est pas sûr".to_owned()
        );
    }
    let directory = root.join("Assistools");
    if directory.exists() && !valid_existing_directory(&directory) {
        return Err("le dossier de préférences Assistools est redirigé ou invalide".to_owned());
    }
    Ok(directory.join("cleanup-selection-v1.ini"))
}

fn is_path_child(path: &Path, root: &Path) -> bool {
    let path = normalized(path);
    let root = normalized(root);
    path == root || path.strip_prefix(&root).is_some_and(|tail| tail.starts_with('/'))
}

fn browser_crash_paths(profile: &CleanupBrowserProfile) -> Vec<PathBuf> {
    if profile.browser == "Mozilla Firefox" {
        vec![profile.profile_path.join("minidumps")]
    } else {
        let mut paths = Vec::<PathBuf>::new();
        for root in [&profile.user_data_path, &profile.profile_path, &profile.cache_path] {
            for relative in ["Crashpad\\reports", "Crash Reports"] {
                let path = root.join(relative);
                if !paths.iter().any(|existing| normalized(existing) == normalized(&path)) {
                    paths.push(path);
                }
            }
        }
        paths
    }
}

fn chromium_database_files(profile: &Path, database_names: &[&str]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for database in database_names {
        for suffix in ["", "-journal", "-wal", "-shm"] {
            files.push(profile.join(format!("{database}{suffix}")));
        }
    }
    files
}

fn chromium_cache_paths(profile: &CleanupBrowserProfile, cache_names: &[&str]) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    for root in [&profile.cache_path, &profile.profile_path, &profile.user_data_path] {
        for name in cache_names {
            let path = root.join(name);
            if seen.insert(normalized(&path)) {
                paths.push(path);
            }
        }
    }
    paths
}

fn chromium_profile_label(profile: &Path, folder_name: &str) -> String {
    #[cfg(windows)]
    {
        let preferences = profile.join("Preferences");
        let display_name =
            crate::windows::shell::read_json_string(&preferences, &["profile", "name"])
                .filter(|value| !value.trim().is_empty())
                .unwrap_or_else(|| folder_name.to_owned());
        let account =
            crate::windows::shell::read_json_string(&preferences, &["profile", "user_name"])
                .filter(|value| !value.trim().is_empty());
        if let Some(account) =
            account.filter(|account| !account.eq_ignore_ascii_case(&display_name))
        {
            format!("{display_name} · {account}")
        } else {
            display_name
        }
    }
    #[cfg(not(windows))]
    {
        let _ = profile;
        folder_name.to_owned()
    }
}

fn chrome_user_data_roots(local: &Path) -> Vec<(String, String, PathBuf)> {
    let mut configured = vec![(
        "chrome".to_owned(),
        "Google Chrome".to_owned(),
        local.join("Google\\Chrome\\User Data"),
    )];
    for path in [
        read_user_registry_expanded_string("SOFTWARE\\Policies\\Google\\Chrome", "UserDataDir"),
        read_machine_registry_expanded_string("SOFTWARE\\Policies\\Google\\Chrome", "UserDataDir"),
    ] {
        if let Ok(Some(path)) = path {
            configured.push((
                String::new(),
                "Google Chrome (emplacement configuré)".to_owned(),
                resolve_browser_user_data_path(&path, local),
            ));
        }
    }
    let mut seen = HashSet::new();
    let mut custom_index = 0usize;
    configured
        .into_iter()
        .filter_map(|(mut id, browser, root)| {
            if !seen.insert(normalized(&root))
                || !valid_existing_directory(&root)
                || !root.join("Local State").is_file()
            {
                return None;
            }
            if id.is_empty() {
                id = format!("chrome-custom-{custom_index}");
                custom_index += 1;
            }
            Some((id, browser, root))
        })
        .collect()
}

fn edge_user_data_roots(local: &Path) -> Vec<(String, String, PathBuf)> {
    let mut configured = vec![
        ("edge".to_owned(), "Microsoft Edge".to_owned(), local.join("Microsoft\\Edge\\User Data")),
        (
            "edge-beta".to_owned(),
            "Microsoft Edge Beta".to_owned(),
            local.join("Microsoft\\Edge Beta\\User Data"),
        ),
        (
            "edge-dev".to_owned(),
            "Microsoft Edge Dev".to_owned(),
            local.join("Microsoft\\Edge Dev\\User Data"),
        ),
        (
            "edge-canary".to_owned(),
            "Microsoft Edge Canary".to_owned(),
            local.join("Microsoft\\Edge SxS\\User Data"),
        ),
    ];
    for path in [
        read_user_registry_expanded_string("SOFTWARE\\Policies\\Microsoft\\Edge", "UserDataDir"),
        read_machine_registry_expanded_string("SOFTWARE\\Policies\\Microsoft\\Edge", "UserDataDir"),
    ] {
        if let Ok(Some(path)) = path {
            configured.push((
                String::new(),
                "Microsoft Edge (emplacement configuré)".to_owned(),
                resolve_browser_user_data_path(&path, local),
            ));
        }
    }
    let mut seen = HashSet::new();
    let mut custom_index = 0usize;
    configured
        .into_iter()
        .filter_map(|(mut id, browser, root)| {
            if !seen.insert(normalized(&root))
                || !valid_existing_directory(&root)
                || !root.join("Local State").is_file()
            {
                return None;
            }
            if id.is_empty() {
                id = format!("edge-custom-{custom_index}");
                custom_index += 1;
            }
            Some((id, browser, root))
        })
        .collect()
}

fn resolve_browser_user_data_path(path: &Path, local: &Path) -> PathBuf {
    let profile = paths::profile_directory().unwrap_or_default();
    let roaming = paths::roaming_app_data_directory().unwrap_or_default();
    let mut value = path.to_string_lossy().into_owned();
    value = value.replace("${local_app_data}", &local.to_string_lossy());
    value = value.replace("${roaming_app_data}", &roaming.to_string_lossy());
    value = value.replace("${profile}", &profile.to_string_lossy());
    if let Some(user_name) = profile.file_name() {
        value = value.replace("${user_name}", &user_name.to_string_lossy());
    }
    value = value.replace("%LOCALAPPDATA%", &local.to_string_lossy());
    value = value.replace("%APPDATA%", &roaming.to_string_lossy());
    value = value.replace("%USERPROFILE%", &profile.to_string_lossy());
    PathBuf::from(value)
}

fn chromium_profiles(
    browser_id: &str,
    browser: &str,
    root: &Path,
    local_cache_root: Option<&Path>,
    process_names: Vec<String>,
) -> Vec<CleanupBrowserProfile> {
    if !valid_existing_directory(root) {
        return Vec::new();
    }
    if browser_id.starts_with("opera") && root.join("Preferences").is_file() {
        return vec![CleanupBrowserProfile {
            id: format!("browser.{browser_id}.stable"),
            browser: browser.to_owned(),
            profile_name: "Stable".to_owned(),
            profile_path: root.to_path_buf(),
            user_data_path: root.to_path_buf(),
            cache_path: local_cache_root
                .map(Path::to_path_buf)
                .unwrap_or_else(|| root.to_path_buf()),
            process_names,
            selected: false,
        }];
    }
    let Ok(entries) = fs::read_dir(root) else { return Vec::new() };
    let mut profiles = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let profile = entry.path();
        let Some(name) = profile.file_name().and_then(|name| name.to_str()) else { continue };
        if matches!(name, "System Profile" | "Guest Profile") {
            continue;
        }
        if !valid_existing_directory(&profile) || !profile.join("Preferences").is_file() {
            continue;
        }
        let cache = local_cache_root.map(|base| base.join(name)).unwrap_or_else(|| profile.clone());
        let id = format!("browser.{browser_id}.{}", safe_id_segment(name));
        profiles.push(CleanupBrowserProfile {
            id,
            browser: browser.to_owned(),
            profile_name: chromium_profile_label(&profile, name),
            profile_path: profile,
            user_data_path: root.to_path_buf(),
            cache_path: cache,
            process_names: process_names.clone(),
            selected: false,
        });
    }
    profiles
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FirefoxProfileRoots {
    roaming_root: PathBuf,
    local_root: PathBuf,
    package_version: Option<String>,
}

fn firefox_msix_profile_roots(local_app_data: &Path) -> Vec<FirefoxProfileRoots> {
    firefox_msix_profile_roots_with(local_app_data, registered_msix_package_full_names)
}

fn firefox_msix_profile_roots_with(
    local_app_data: &Path,
    mut installed_packages: impl FnMut(&str) -> Result<Vec<String>, u32>,
) -> Vec<FirefoxProfileRoots> {
    let packages = local_app_data.join("Packages");
    let Ok(entries) = fs::read_dir(packages) else { return Vec::new() };
    let mut roots = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        let package_family = entry.file_name().to_string_lossy().into_owned();
        let package_name = package_family.split('_').next().unwrap_or_default();
        if !package_name.to_ascii_lowercase().contains("firefox") {
            continue;
        }

        let package = entry.path().join("LocalCache");
        let roaming_root = package.join("Roaming\\Mozilla\\Firefox");
        let local_root = package.join("Local\\Mozilla\\Firefox");
        let has_firefox_data = [&roaming_root, &local_root].into_iter().any(|root| {
            root.join("profiles.ini").is_file()
                || root.join("installs.ini").is_file()
                || root.join("Profiles").is_dir()
        });
        if !has_firefox_data {
            continue;
        }

        // A directory under LocalAppData\Packages can remain after an MSIX
        // package is removed. Keep it only when Windows reports an installed
        // package for this family; on query failure, retain filesystem fallback.
        let package_names = match installed_packages(&package_family) {
            Ok(names) if names.is_empty() => continue,
            Ok(names) => names,
            Err(_) => Vec::new(),
        };
        roots.push(FirefoxProfileRoots {
            roaming_root,
            local_root,
            package_version: latest_firefox_package_version(&package_names),
        });
    }
    roots
}

#[cfg(windows)]
fn registered_msix_package_full_names(package_family: &str) -> Result<Vec<String>, u32> {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
        Storage::Packaging::Appx::GetPackagesByPackageFamily,
    };

    let family = OsStr::new(package_family).encode_wide().chain(Some(0)).collect::<Vec<_>>();
    let mut count = 0u32;
    let mut buffer_length = 0u32;
    let status = unsafe {
        GetPackagesByPackageFamily(
            family.as_ptr(),
            &mut count,
            ptr::null_mut(),
            &mut buffer_length,
            ptr::null_mut(),
        )
    };
    if status != ERROR_INSUFFICIENT_BUFFER && status != ERROR_SUCCESS {
        return Err(status);
    }
    if count == 0 || buffer_length == 0 {
        return Ok(Vec::new());
    }

    for _ in 0..2 {
        let mut names = vec![ptr::null_mut(); count as usize];
        let mut buffer = vec![0u16; buffer_length as usize];
        let status = unsafe {
            GetPackagesByPackageFamily(
                family.as_ptr(),
                &mut count,
                names.as_mut_ptr(),
                &mut buffer_length,
                buffer.as_mut_ptr(),
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if status != ERROR_SUCCESS {
            return Err(status);
        }

        let mut full_names = Vec::with_capacity(count as usize);
        for name in names.into_iter().take(count as usize) {
            if name.is_null() {
                continue;
            }
            let offset = (name as usize)
                .checked_sub(buffer.as_ptr() as usize)
                .filter(|offset| *offset < buffer.len());
            if let Some(offset) = offset {
                let remaining = &buffer[offset..];
                if let Some(length) = remaining.iter().position(|unit| *unit == 0) {
                    full_names.push(String::from_utf16_lossy(&remaining[..length]));
                }
            }
        }
        return Ok(full_names);
    }
    Err(ERROR_INSUFFICIENT_BUFFER)
}

#[cfg(not(windows))]
fn registered_msix_package_full_names(_package_family: &str) -> Result<Vec<String>, u32> {
    Err(1)
}

fn latest_firefox_package_version(package_full_names: &[String]) -> Option<String> {
    package_full_names
        .iter()
        .filter_map(|full_name| full_name.split('_').nth(1))
        .filter(|version| {
            let parts = version.split('.').collect::<Vec<_>>();
            parts.len() == 4 && parts.iter().all(|part| part.parse::<u32>().is_ok())
        })
        .max_by(|left, right| {
            let parts = |value: &str| {
                value.split('.').filter_map(|part| part.parse::<u32>().ok()).collect::<Vec<_>>()
            };
            parts(left).cmp(&parts(right))
        })
        .map(str::to_owned)
}

fn firefox_profiles(roaming_root: &Path, local_root: &Path) -> Vec<CleanupBrowserProfile> {
    let mut profiles = Vec::new();
    let mut seen = HashSet::new();
    // Firefox keeps profile mappings in profiles.ini and per-install defaults in installs.ini.
    // Read both known profile roots because Store installs and redirected profiles can differ.
    for root in [roaming_root, local_root] {
        for file_name in ["profiles.ini", "installs.ini"] {
            if let Some(text) = read_firefox_ini(&root.join(file_name)) {
                for profile in parse_firefox_profiles(&text, root, local_root) {
                    if seen.insert(normalized(&profile.profile_path)) {
                        profiles.push(profile);
                    }
                }
            }
        }
    }

    for root in [roaming_root, local_root] {
        if let Ok(entries) = fs::read_dir(root.join("Profiles")) {
            for entry in entries.filter_map(Result::ok) {
                let path = entry.path();
                let Some(path) = canonical_firefox_profile(&path, roaming_root, local_root) else {
                    continue;
                };
                if !seen.insert(normalized(&path)) {
                    continue;
                }
                let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
                profiles.push(make_firefox_profile(name, path, roaming_root, local_root));
            }
        }
    }
    profiles
}

fn read_firefox_ini(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let text = if bytes.starts_with(&[0xFF, 0xFE]) {
        String::from_utf16_lossy(
            &bytes[2..]
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>(),
        )
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        String::from_utf16_lossy(
            &bytes[2..]
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes))
            .into_owned()
    };
    Some(text)
}

fn parse_firefox_profiles(
    text: &str,
    roaming_root: &Path,
    local_root: &Path,
) -> Vec<CleanupBrowserProfile> {
    let mut profiles = Vec::new();
    let mut seen = HashSet::new();
    for section in parse_ini_sections(text) {
        let is_profile =
            section.name.get(..7).is_some_and(|name| name.eq_ignore_ascii_case("Profile"));
        let is_install =
            section.name.get(..7).is_some_and(|name| name.eq_ignore_ascii_case("Install"));
        if !is_profile && !is_install {
            continue;
        }
        let path_value = ini_value(&section, if is_profile { "Path" } else { "Default" });
        let Some(path_value) = path_value else { continue };
        let relative = ini_value(&section, "IsRelative").is_none_or(|value| value == "1");
        let candidate =
            if relative { roaming_root.join(path_value) } else { PathBuf::from(path_value) };
        let Some(profile_path) = canonical_firefox_profile(&candidate, roaming_root, local_root)
        else {
            continue;
        };
        if !seen.insert(normalized(&profile_path)) {
            continue;
        }
        let name = ini_value(&section, "Name").map(str::to_owned).unwrap_or_else(|| {
            profile_path.file_name().unwrap_or_default().to_string_lossy().to_string()
        });
        profiles.push(make_firefox_profile(name, profile_path, roaming_root, local_root));
    }
    profiles
}

fn ini_value<'a>(section: &'a IniSection, key: &str) -> Option<&'a str> {
    section
        .values
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.as_str())
}

fn canonical_firefox_profile(
    candidate: &Path,
    roaming_root: &Path,
    local_root: &Path,
) -> Option<PathBuf> {
    if !candidate.is_absolute() {
        return None;
    }
    let canonical = candidate.canonicalize().ok()?;
    if !canonical.is_dir() || is_network_or_removable(&canonical) {
        return None;
    }
    let is_local_profile = local_root
        .join("Profiles")
        .canonicalize()
        .ok()
        .is_some_and(|root| is_path_child(&canonical, &root));
    if is_local_profile
        && canonical
            .file_name()
            .is_some_and(|name| roaming_root.join("Profiles").join(name).is_dir())
    {
        // The Local profile tree mirrors cache data for a roaming profile; it
        // is not a second browser profile to display or clean independently.
        return None;
    }
    let is_in_known_root = [roaming_root.join("Profiles"), local_root.join("Profiles")]
        .into_iter()
        .any(|root| root.canonicalize().ok().is_some_and(|root| is_path_child(&canonical, &root)));
    let has_firefox_markers = ["prefs.js", "compatibility.ini", "places.sqlite", "cookies.sqlite"]
        .iter()
        .any(|name| canonical.join(name).is_file());
    (is_in_known_root || has_firefox_markers).then_some(canonical)
}

fn make_firefox_profile(
    name: String,
    profile_path: PathBuf,
    roaming_root: &Path,
    local_root: &Path,
) -> CleanupBrowserProfile {
    let folder_name = profile_path.file_name().unwrap_or_default().to_string_lossy();
    let edition = firefox_edition(&name, &folder_name);
    let profile_name = edition.map(|edition| format!("{edition} · {name}")).unwrap_or(name);
    let roaming_root = roaming_root.canonicalize().unwrap_or_else(|_| roaming_root.to_path_buf());
    let cache = if let Ok(suffix) = profile_path.strip_prefix(&roaming_root) {
        local_root.join(suffix)
    } else {
        let local_profile = local_root.join("Profiles").join(folder_name.as_ref());
        if local_profile.join("cache2").is_dir() || !profile_path.join("cache2").is_dir() {
            local_profile
        } else {
            profile_path.clone()
        }
    };
    CleanupBrowserProfile {
        id: format!("browser.firefox.{}", safe_id_segment(&normalized(&profile_path))),
        browser: "Mozilla Firefox".to_owned(),
        profile_name,
        user_data_path: profile_path.clone(),
        profile_path,
        cache_path: cache,
        process_names: vec!["firefox.exe".to_owned()],
        selected: false,
    }
}

fn firefox_edition(profile_name: &str, folder_name: &str) -> Option<&'static str> {
    let identity = format!("{profile_name} {folder_name}").to_ascii_lowercase();
    if identity.contains("developer") || identity.contains("dev-edition") {
        Some("Developer Edition")
    } else if identity.contains("nightly") {
        Some("Nightly")
    } else if identity.contains("beta") {
        Some("Beta")
    } else if identity.contains("esr") {
        Some("ESR")
    } else if identity.contains("release") {
        Some("Release")
    } else {
        None
    }
}

#[derive(Default)]
struct IniSection {
    name: String,
    values: HashMap<String, String>,
}

fn parse_ini_sections(text: &str) -> Vec<IniSection> {
    let mut result: Vec<IniSection> = Vec::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with(';') && !line.starts_with('#'))
    {
        if line.starts_with('[') && line.ends_with(']') {
            result.push(IniSection {
                name: line[1..line.len() - 1].to_owned(),
                values: HashMap::new(),
            });
        } else if let Some((key, value)) = line.split_once('=') {
            if let Some(section) = result.last_mut() {
                section.values.insert(key.trim().to_owned(), value.trim().to_owned());
            }
        }
    }
    result
}

fn browser_process_running(process_names: &[String]) -> Option<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Some("Impossible de vérifier les processus du navigateur.".to_owned());
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut running = None;
        let mut has_entry = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
        if !has_entry {
            let error = std::io::Error::last_os_error();
            unsafe { CloseHandle(snapshot) };
            return Some(format!("Impossible de vérifier les processus du navigateur : {error}"));
        }
        while has_entry {
            let end =
                entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if process_names.iter().any(|candidate| candidate.eq_ignore_ascii_case(&name)) {
                running = Some(name);
                break;
            }
            has_entry = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
        }
        let enumeration_error = if running.is_none() { unsafe { GetLastError() } } else { 0 };
        unsafe { CloseHandle(snapshot) };
        if running.is_none() && enumeration_error != ERROR_NO_MORE_FILES {
            return Some(format!(
                "Impossible de vérifier tous les processus du navigateur : {}",
                std::io::Error::from_raw_os_error(enumeration_error as i32)
            ));
        }
        running.map(|name| format!("{name} est en cours d’exécution"))
    }
    #[cfg(not(windows))]
    {
        let _ = process_names;
        Some("La détection des navigateurs est disponible uniquement sous Windows.".to_owned())
    }
}

/// Redécouvre uniquement les chemins de la règle déjà sélectionnée. Les
/// navigateurs peuvent modifier leurs bases et leurs fichiers WAL en quittant.
fn refresh_browser_targets(rule: &CleanupRule) -> (Vec<CleanupTarget>, Vec<String>) {
    let paths = rule.location.iter().map(PathBuf::from).collect::<Vec<_>>();
    let targets: Vec<_> = if rule.id.ends_with(".cookies")
        || rule.id.ends_with(".history-downloads")
        || rule.id.ends_with(".saved-credentials")
    {
        paths
            .iter()
            .flat_map(|path| existing_file_targets(path, "Donnée du profil navigateur"))
            .collect()
    } else if rule.id.ends_with(".sessions") {
        let mut targets = existing_directory_targets(&paths, "Session navigateur");
        targets.extend(
            paths
                .iter()
                .flat_map(|path| existing_file_targets(path, "Fichier de session navigateur")),
        );
        targets
    } else {
        existing_directory_targets(&paths, "Cache navigateur")
    };
    let accepted = targets.iter().map(|target| normalized(&target.root)).collect::<HashSet<_>>();
    let mut warnings = Vec::new();
    for path in &paths {
        if accepted.contains(&normalized(path)) {
            continue;
        }
        match fs::symlink_metadata(path) {
            Ok(_) => warnings.push(format!("Chemin protégé ou inaccessible : {}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                warnings.push(format!("Chemin inaccessible ({}) : {error}", path.display()))
            }
        }
    }
    (targets, warnings)
}

fn clean_browser_targets_in_batches<G>(
    targets: &[CleanupTarget],
    roots: &[PathBuf],
    minimum_age: Duration,
    cancel: &AtomicBool,
    mut guard: G,
    batch_limit: usize,
) -> cleanup::CleanupResult
where
    G: FnMut(&Path) -> Result<(), String>,
{
    let mut total = cleanup::CleanupResult::default();
    let mut attempted = HashSet::new();
    let mut scan_skipped = 0u64;
    let batch_limit = batch_limit.max(1);
    loop {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        let mut batch = Vec::new();
        let mut pending = false;
        let mut in_batch = HashSet::new();
        let mut pass_skipped = 0u64;
        for result in
            cleanup::analyze_targets_excluding(targets, roots, cancel, minimum_age, &attempted)
        {
            if minimum_age.is_zero() {
                pass_skipped = pass_skipped.saturating_add(result.stats.files_skipped);
            }
            pending |= result.candidates_truncated;
            for warning in result.warnings {
                if total.warnings.len() < 32 && !total.warnings.contains(&warning) {
                    total.warnings.push(warning);
                }
            }
            total.stats.errors = total.stats.errors.saturating_add(result.stats.errors);
            for candidate in result.candidates {
                if !in_batch.insert(normalized(&candidate.path)) {
                    continue;
                }
                if batch.len() >= batch_limit {
                    pending = true;
                    break;
                }
                batch.push(candidate);
            }
        }
        scan_skipped = scan_skipped.max(pass_skipped);
        if cancel.load(Ordering::Acquire) {
            break;
        }
        if batch.is_empty() {
            if pending {
                total.warnings.push(
                    "Certains fichiers n’ont pas pu être identifiés pour le nettoyage.".to_owned(),
                );
            }
            break;
        }
        let mut guard_failed = false;
        let cleaned = cleanup::clean_candidates_guarded(
            &batch,
            roots,
            cancel,
            minimum_age,
            |path| {
                let result = guard(path);
                guard_failed |= result.is_err();
                result
            },
            |_| {},
        );
        total.stats.files_found = total.stats.files_found.saturating_add(cleaned.stats.files_found);
        total.stats.bytes_found = total.stats.bytes_found.saturating_add(cleaned.stats.bytes_found);
        total.stats.files_deleted =
            total.stats.files_deleted.saturating_add(cleaned.stats.files_deleted);
        total.stats.bytes_freed = total.stats.bytes_freed.saturating_add(cleaned.stats.bytes_freed);
        total.stats.files_skipped =
            total.stats.files_skipped.saturating_add(cleaned.stats.files_skipped);
        total.stats.errors = total.stats.errors.saturating_add(cleaned.stats.errors);
        for warning in cleaned.warnings {
            if total.warnings.len() < 32 && !total.warnings.contains(&warning) {
                total.warnings.push(warning);
            }
        }
        if guard_failed || cancel.load(Ordering::Acquire) {
            break;
        }
        attempted.extend(batch.into_iter().map(|candidate| candidate.path));
        if !pending {
            break;
        }
    }
    if scan_skipped > 0 {
        total.stats.files_skipped = total.stats.files_skipped.saturating_add(scan_skipped);
        total.warnings.push("Certains éléments sont protégés, liés ou inaccessibles.".to_owned());
    }
    total
}

/// Arrête les processus des navigateurs sélectionnés, puis vérifie qu'ils ont
/// effectivement disparu avant de toucher aux fichiers de profil.
#[cfg(windows)]
fn force_close_browser_processes(
    process_names: &[String],
    cancel: &AtomicBool,
) -> Result<usize, String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
                QueryFullProcessImageNameW, TerminateProcess,
            },
        },
    };

    let mut terminated = HashSet::new();
    for _ in 0..4 {
        if cancel.load(Ordering::Acquire) {
            return Err("fermeture des navigateurs annulée".to_owned());
        }
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(format!(
                "Impossible de vérifier les processus : {}",
                std::io::Error::last_os_error()
            ));
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut pids = Vec::new();
        let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
        while ok {
            let end =
                entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            if entry.th32ProcessID != std::process::id()
                && process_names.iter().any(|candidate| candidate.eq_ignore_ascii_case(&name))
            {
                pids.push(entry.th32ProcessID);
            }
            ok = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
        }
        let enumeration_error = unsafe { GetLastError() };
        unsafe { CloseHandle(snapshot) };
        if enumeration_error != ERROR_NO_MORE_FILES {
            return Err(format!(
                "Impossible de vérifier tous les processus : {}",
                std::io::Error::from_raw_os_error(enumeration_error as i32)
            ));
        }
        if pids.is_empty() {
            return Ok(terminated.len());
        }
        for pid in pids {
            if cancel.load(Ordering::Acquire) {
                return Err("fermeture des navigateurs annulée".to_owned());
            }
            let process = unsafe {
                OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)
            };
            if process.is_null() {
                continue;
            }
            let mut path = vec![0u16; 32768];
            let mut length = path.len() as u32;
            let queried =
                unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) }
                    != 0;
            let verified = queried
                && Path::new(&String::from_utf16_lossy(&path[..length as usize]))
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        process_names.iter().any(|candidate| candidate.eq_ignore_ascii_case(name))
                    });
            if verified && unsafe { TerminateProcess(process, 1) } != 0 {
                terminated.insert(pid);
            }
            unsafe { CloseHandle(process) };
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if let Some(reason) = browser_process_running(process_names) {
        Err(format!("Fermeture automatique impossible ou navigateur relancé : {reason}"))
    } else {
        Ok(terminated.len())
    }
}

#[cfg(not(windows))]
fn force_close_browser_processes(
    _process_names: &[String],
    _cancel: &AtomicBool,
) -> Result<usize, String> {
    Err("La fermeture automatique des navigateurs est disponible uniquement sous Windows."
        .to_owned())
}

fn run_selected<F>(
    catalog: CleanupCatalog,
    confirmed_sensitive: bool,
    cancel: &AtomicBool,
    progress: F,
) -> CleanupRunReport
where
    F: FnMut(f32, String),
{
    run_selected_with_browser_control(
        catalog,
        confirmed_sensitive,
        cancel,
        progress,
        force_close_browser_processes,
        browser_process_running,
    )
}

fn run_selected_with_browser_control<F, C, R>(
    catalog: CleanupCatalog,
    confirmed_sensitive: bool,
    cancel: &AtomicBool,
    mut progress: F,
    mut close_browser: C,
    mut running_browser: R,
) -> CleanupRunReport
where
    F: FnMut(f32, String),
    C: FnMut(&[String], &AtomicBool) -> Result<usize, String>,
    R: FnMut(&[String]) -> Option<String>,
{
    let started = SystemTime::now();
    let clock = std::time::Instant::now();
    let selected = catalog
        .rules
        .iter()
        .filter(|rule| rule.selected && rule.is_available() && group_is_enabled(&catalog, rule))
        .cloned()
        .collect::<Vec<_>>();
    let total = selected.len().max(1);
    let mut report = CleanupRunReport { started_at: Some(started), ..CleanupRunReport::default() };
    if !catalog.analysis_complete {
        report.operations_skipped = catalog.selected_rule_count();
        report.messages.push(
            "Analyse préalable obligatoire : lancez Analyser pour la sélection actuelle."
                .to_owned(),
        );
        report.duration = clock.elapsed();
        progress(1.0, "Analyse préalable requise".to_owned());
        return report;
    }
    let mut browser_closures: HashMap<String, Result<usize, String>> = HashMap::new();
    for (index, rule) in selected.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            report.cancelled = true;
            break;
        }
        progress(index as f32 / total as f32, format!("Nettoyage : {}", rule.name));
        let profile = rule
            .group_id
            .as_ref()
            .and_then(|id| catalog.browser_profiles.iter().find(|profile| profile.id == *id));
        if let Some(profile) = profile {
            report.browser_bytes.entry(profile.browser.clone()).or_default();
        }
        let operation = profile.map_or_else(
            || rule.name.clone(),
            |profile| format!("{} · {} · {}", profile.browser, profile.profile_name, rule.name),
        );
        if rule.confirmation.is_some() && !confirmed_sensitive {
            report.operations_skipped += 1;
            report.issues.push(format!("{operation} : confirmation dédiée absente"));
            continue;
        }
        let result = match &rule.action {
            CleanupPageAction::Filesystem { targets, minimum_age } => {
                if profile.is_none() && rule.analysis.candidates_truncated {
                    report.operations_skipped += 1;
                    report.issues.push(format!("{operation} : limite de sécurité de {MAX_RULE_CANDIDATES} fichiers atteinte; affinez la sélection"));
                    continue;
                }
                if let Some(profile) = profile {
                    if !browser_closures.contains_key(&profile.id) {
                        let closure = close_browser(&profile.process_names, cancel);
                        if let Ok(count) = &closure {
                            if *count > 0 {
                                report.messages.push(format!(
                                    "{} : {count} processus fermé(s) avant le nettoyage.",
                                    profile.browser
                                ));
                            }
                        }
                        browser_closures.insert(profile.id.clone(), closure);
                    }
                    let closure =
                        browser_closures.get(&profile.id).expect("résultat de fermeture présent");
                    if let Err(reason) = closure {
                        report.operations_skipped += 1;
                        report.issues.push(format!("{operation} : {reason}"));
                        continue;
                    }
                }
                let (current_targets, target_warnings) = if profile.is_some() {
                    refresh_browser_targets(rule)
                } else {
                    (targets.clone(), Vec::new())
                };
                let roots =
                    current_targets.iter().map(|target| target.root.clone()).collect::<Vec<_>>();
                let mut process_guard = |_: &Path| {
                    if let Some(profile) = profile {
                        if let Some(reason) = running_browser(&profile.process_names) {
                            return Err(format!("Nettoyage interrompu : {reason}"));
                        }
                    }
                    Ok(())
                };
                let mut cleaned = if profile.is_some() {
                    clean_browser_targets_in_batches(
                        &current_targets,
                        &roots,
                        *minimum_age,
                        cancel,
                        &mut process_guard,
                        MAX_RULE_CANDIDATES,
                    )
                } else {
                    cleanup::clean_candidates_guarded(
                        &rule.analysis.candidates,
                        &roots,
                        cancel,
                        *minimum_age,
                        &mut process_guard,
                        |_| {},
                    )
                };
                cleaned.warnings.extend(target_warnings);
                if cancel.load(Ordering::Acquire) {
                    report.cancelled = true;
                    break;
                }
                if cleaned.stats.files_found == 0
                    && cleaned.stats.files_deleted == 0
                    && cleaned.stats.files_skipped == 0
                    && cleaned.stats.errors == 0
                    && cleaned.warnings.is_empty()
                {
                    report.operations_skipped += 1;
                    report.messages.push(format!("{operation} : aucun fichier encore éligible"));
                    continue;
                }
                report.bytes_logical_deleted =
                    report.bytes_logical_deleted.saturating_add(cleaned.stats.bytes_freed);
                if let Some(profile) = profile {
                    let bytes = report.browser_bytes.entry(profile.browser.clone()).or_default();
                    *bytes = bytes.saturating_add(cleaned.stats.bytes_freed);
                }
                if cleaned.stats.errors > 0
                    || cleaned.stats.files_skipped > 0
                    || !cleaned.warnings.is_empty()
                {
                    report.operations_partial += 1;
                    if cleaned.stats.files_skipped > 0 {
                        report.issues.push(format!("{operation} : {} fichier(s) conservé(s), modifié(s) pendant le nettoyage, indisponible(s) ou protégé(s).", cleaned.stats.files_skipped));
                    }
                } else {
                    report.operations_ok += 1;
                }
                for warning in cleaned.warnings.iter().take(3) {
                    report.issues.push(format!("{operation} : {warning}"));
                }
                Ok(())
            }
            CleanupPageAction::CleanmgrHandler { key_name } => {
                crate::maintenance::cleanmgr::purge_handler(key_name, cancel).map(|result| {
                    if let Some(freed) = result.freed_bytes {
                        report.bytes_logical_deleted =
                            report.bytes_logical_deleted.saturating_add(freed);
                        report.messages.push(format!(
                            "Cleanmgr a signalé {} octet(s) libéré(s) pour {}.",
                            freed, rule.name
                        ));
                    } else {
                        report.unmeasured_operations += 1;
                        report.messages.push(format!(
                            "{} : nettoyage terminé, quantité non communiquée par Windows.",
                            rule.name
                        ));
                    }
                })
            }
            CleanupPageAction::FileHistoryVersions => {
                match crate::maintenance::cleanmgr::purge_file_history_versions(cancel) {
                    Ok(crate::maintenance::cleanmgr::FileHistoryStatus::NoTarget) => {
                        report.operations_skipped += 1;
                        report.notes.push("Historique des fichiers : aucune destination configurée pour ce compte.".to_owned());
                        continue;
                    }
                    Ok(_) => {
                        report.unmeasured_operations += 1;
                        report.messages.push(
                            "Windows a traité les anciennes versions de l’Historique des fichiers ; la quantité supprimée n’est pas communiquée."
                                .to_owned(),
                        );
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            CleanupPageAction::Unavailable => Err("opération indisponible".to_owned()),
        };

        if let Err(error) = result {
            report.operations_failed += 1;
            report.issues.push(format!("{operation} : {error}"));
        } else if !matches!(&rule.action, CleanupPageAction::Filesystem { .. }) {
            report.operations_ok += 1;
        }
    }
    report.cancelled |= cancel.load(Ordering::Acquire);
    report.duration = clock.elapsed();
    progress(
        1.0,
        if report.cancelled { "Nettoyage annulé" } else { "Nettoyage terminé" }.to_owned(),
    );
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_sensitive_selection_identifies_downloads_and_history() {
        let mut catalog = CleanupCatalog::default();
        for key in ["DownloadsFolder", "User file versions"] {
            let spec = crate::maintenance::cleanmgr::handler_spec(key).unwrap();
            catalog.push_cleanmgr_rule(
                format!("cleanmgr.{}", normalize_rule_id(key)),
                key,
                spec.name,
                spec.description,
                spec.consequence,
                CleanupRisk::Sensitive,
                spec.selected_by_default,
                spec.confirmation.map(str::to_owned),
                Vec::new(),
            );
        }
        assert!(catalog.rules.iter().all(|rule| !rule.selected));
        assert!(!catalog.set_section(CleanupSection::WindowsNativeCleanup, true));
        let (_, warning) = catalog.pending_selection_warning().unwrap();
        assert!(warning.contains("Dossier Téléchargements"));
        assert!(warning.contains("Historique des fichiers"));
        assert!(catalog.confirm_pending_selection(true));
        assert!(catalog.rules.iter().all(|rule| rule.selected));
    }

    #[cfg(windows)]
    #[test]
    fn failed_cleanmgr_preview_keeps_selection_available() {
        let mut catalog = CleanupCatalog::default();
        catalog.push_cleanmgr_rule(
            "cleanmgr.fixture_missing".to_owned(),
            "Assistools non-existent fixture",
            "Fixture",
            "Fixture",
            "Fixture",
            CleanupRisk::Routine,
            true,
            None,
            Vec::new(),
        );
        catalog.analyze(&AtomicBool::new(false), |_, _| {}).unwrap();
        assert!(catalog.rules[0].selected);
        assert!(catalog.rules[0].is_available());
        assert_eq!(catalog.rules[0].analysis.bytes_recoverable, None);
        assert!(!catalog.rules[0].analysis.warnings.is_empty());
    }

    struct BrowserFixture(PathBuf);

    impl BrowserFixture {
        fn new() -> Self {
            static NEXT_FIXTURE: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let id = format!(
                "AssistoolsBrowserProfileTest-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
                NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(id);
            fs::create_dir(&path).expect("create isolated browser fixture");
            Self(path)
        }
    }

    impl Drop for BrowserFixture {
        fn drop(&mut self) {
            if let (Ok(base), Ok(target)) =
                (fs::canonicalize(std::env::temp_dir()), fs::canonicalize(&self.0))
                && target.parent() == Some(base.as_path())
                && target.file_name().is_some_and(|name| {
                    name.to_string_lossy().starts_with("AssistoolsBrowserProfileTest-")
                })
            {
                let _ = fs::remove_dir_all(target);
            }
        }
    }

    fn browser_cleanup_fixture(
        fixture: &BrowserFixture,
        process_name: &str,
    ) -> (CleanupCatalog, PathBuf) {
        let profile_path = fixture.0.join("Browser/Default");
        let cache = profile_path.join("Cache");
        fs::create_dir_all(&cache).expect("create isolated browser cache");
        fs::write(cache.join("cache.bin"), b"123456789").expect("write cache fixture");
        fs::write(profile_path.join("Bookmarks"), b"keep bookmarks")
            .expect("write bookmark fixture");
        let profile = CleanupBrowserProfile {
            id: "fixture.profile".to_owned(),
            browser: "Navigateur test".to_owned(),
            profile_name: "Default".to_owned(),
            profile_path: profile_path.clone(),
            user_data_path: fixture.0.join("Browser"),
            cache_path: profile_path,
            process_names: vec![process_name.to_owned()],
            selected: true,
        };
        let mut catalog = CleanupCatalog::default();
        catalog.browser_profiles.push(profile.clone());
        catalog.add_browser_rule(
            &profile,
            &profile.id,
            "cache-pages",
            "Cache des pages",
            "Cache test",
            "Cache recréable",
            vec![cache.clone()],
            true,
            CleanupRisk::Routine,
        );
        // The workflow fixtures exercise a selected cache rule. Production
        // discovery deliberately leaves browser rules unselected by default.
        catalog.rules[0].selected = true;
        (catalog, cache)
    }

    #[test]
    fn dashboard_browser_rule_activates_profile_after_confirmation() {
        let fixture = BrowserFixture::new();
        let (mut catalog, _) = browser_cleanup_fixture(&fixture, "no-browser.exe");
        catalog.rules[0].selected = false;
        catalog.browser_profiles[0].selected = false;
        let profile = catalog.browser_profiles[0].clone();
        let cookie = profile.profile_path.join("Network").join("Cookies");
        fs::create_dir_all(cookie.parent().unwrap()).unwrap();
        fs::write(cookie, b"cookies").unwrap();
        catalog.add_browser_cookie_rule(&profile, &profile.id);
        let id = catalog.rules.last().unwrap().id.clone();
        assert!(!catalog.request_dashboard_browser_rule(&id, true));
        assert!(catalog.has_pending_selection_confirmation());
        assert!(!catalog.browser_profiles[0].selected);
        assert!(!catalog.confirm_pending_selection(false));
        assert!(!catalog.request_dashboard_browser_rule(&id, true));
        assert!(catalog.confirm_pending_selection(true));
        assert!(catalog.browser_profiles[0].selected);
        assert_eq!(catalog.selected_browser_rule_count(), 1);
        assert!(catalog.request_dashboard_browser_rule(&id, false));
        assert!(!catalog.browser_profiles[0].selected);
        assert_eq!(catalog.selected_browser_rule_count(), 0);
    }

    #[test]
    fn browser_cookies_can_be_selected_before_files_are_accessible() {
        let fixture = BrowserFixture::new();
        let (mut catalog, _) = browser_cleanup_fixture(&fixture, "no-browser.exe");
        catalog.rules[0].selected = false;
        catalog.browser_profiles[0].selected = false;
        let profile = catalog.browser_profiles[0].clone();
        catalog.add_browser_cookie_rule(&profile, &profile.id);
        let rule = catalog.rules.last().unwrap();
        let id = rule.id.clone();
        assert!(rule.is_available());
        assert!(!catalog.request_dashboard_browser_rule(&id, true));
        assert!(catalog.confirm_pending_selection(true));
        catalog.analyze(&AtomicBool::new(false), |_, _| {}).unwrap();
        catalog.analysis_complete = true;
        let cookie = profile.profile_path.join("Network").join("Cookies");
        let report = run_selected_with_browser_control(
            catalog,
            true,
            &AtomicBool::new(false),
            |_, _| {},
            |_, _| {
                fs::create_dir_all(cookie.parent().unwrap()).unwrap();
                fs::write(&cookie, b"cookies").unwrap();
                Ok(1)
            },
            |_| None,
        );
        assert_eq!(report.operations_ok, 1, "{:?}", report.issues);
        assert_eq!(report.browser_bytes.get("Navigateur test"), Some(&7));
        assert!(!cookie.exists());
    }

    #[cfg(windows)]
    #[test]
    fn browser_full_workflow_removes_analyzed_cache_and_preserves_personal_data() {
        let fixture = BrowserFixture::new();
        let (mut catalog, cache) =
            browser_cleanup_fixture(&fixture, "assistools-nonexistent-browser.exe");
        let cancel = AtomicBool::new(false);
        catalog.analyze(&cancel, |_, _| {}).expect("analyze isolated browser cache");
        assert_eq!(catalog.selected_bytes(), Some(9));
        catalog.analysis_complete = true;
        let report = run_selected(catalog, false, &cancel, |_, _| {});
        assert_eq!(report.bytes_logical_deleted, 9);
        assert_eq!(report.operations_ok, 1);
        assert!(report.issues.is_empty());
        assert!(!cache.join("cache.bin").exists());
        assert!(fixture.0.join("Browser/Default/Bookmarks").exists());
    }

    #[cfg(windows)]
    #[test]
    fn browser_changed_file_is_rescanned_and_cleaned() {
        let fixture = BrowserFixture::new();
        let (mut catalog, cache) =
            browser_cleanup_fixture(&fixture, "assistools-nonexistent-browser.exe");
        fs::write(cache.join("other.bin"), b"removable").unwrap();
        let cancel = AtomicBool::new(false);
        catalog.analyze(&cancel, |_, _| {}).unwrap();
        catalog.analysis_complete = true;
        fs::write(cache.join("cache.bin"), b"changed since analysis").unwrap();
        let report = run_selected(catalog, false, &cancel, |_, _| {});
        assert_eq!(report.operations_ok, 1);
        assert_eq!(report.bytes_logical_deleted, 9 + b"changed since analysis".len() as u64);
        assert!(report.issues.is_empty());
        assert!(!cache.join("cache.bin").exists());
        assert!(!cache.join("other.bin").exists());
    }

    #[cfg(windows)]
    #[test]
    fn browser_file_created_after_preview_is_cleaned_when_selected() {
        let fixture = BrowserFixture::new();
        let (mut catalog, cache) =
            browser_cleanup_fixture(&fixture, "assistools-nonexistent-browser.exe");
        fs::remove_file(cache.join("cache.bin")).unwrap();
        let cancel = AtomicBool::new(false);
        catalog.analyze(&cancel, |_, _| {}).unwrap();
        assert_eq!(catalog.selected_bytes(), Some(0));
        catalog.analysis_complete = true;
        fs::write(cache.join("new.bin"), b"new data").unwrap();
        let report = run_selected(catalog, false, &cancel, |_, _| {});
        assert_eq!(report.operations_ok, 1);
        assert_eq!(report.bytes_logical_deleted, 8);
        assert!(!cache.join("new.bin").exists());
    }

    #[cfg(windows)]
    #[test]
    fn browser_cleanup_without_analysis_does_not_remove_files() {
        let fixture = BrowserFixture::new();
        let (catalog, cache) =
            browser_cleanup_fixture(&fixture, "assistools-nonexistent-browser.exe");
        let report = run_selected(catalog, false, &AtomicBool::new(false), |_, _| {});
        assert_eq!(report.operations_skipped, 1);
        assert_eq!(report.bytes_logical_deleted, 0);
        assert!(cache.join("cache.bin").exists());
    }

    #[cfg(windows)]
    #[test]
    fn selected_cookie_databases_are_refreshed_after_browser_closes() {
        for browser in
            ["Google Chrome", "Microsoft Edge", "Brave", "Opera", "Opera GX", "Mozilla Firefox"]
        {
            let fixture = BrowserFixture::new();
            let (mut catalog, _) =
                browser_cleanup_fixture(&fixture, "assistools-nonexistent-browser.exe");
            catalog.rules.clear();
            let profile = &mut catalog.browser_profiles[0];
            profile.browser = browser.to_owned();
            let profile = profile.clone();
            let cookie = if browser == "Mozilla Firefox" {
                profile.profile_path.join("cookies.sqlite")
            } else {
                profile.profile_path.join("Network").join("Cookies")
            };
            fs::create_dir_all(cookie.parent().unwrap()).unwrap();
            fs::write(&cookie, b"old cookies").unwrap();
            let bookmark = profile.profile_path.join("Bookmarks");
            let password = profile.profile_path.join("Login Data");
            fs::write(&password, b"preserve passwords").unwrap();
            catalog.add_browser_cookie_rule(&profile, &profile.id);
            assert!(!catalog.rules[0].selected, "{browser}: sensitive selection defaults off");
            assert!(catalog.rules[0].confirmation.is_some());
            catalog.rules[0].selected = true;
            let cancel = AtomicBool::new(false);
            catalog.analyze(&cancel, |_, _| {}).unwrap();
            catalog.analysis_complete = true;
            let wal = PathBuf::from(format!("{}-wal", cookie.display()));
            let report = run_selected_with_browser_control(
                catalog,
                true,
                &cancel,
                |_, _| {},
                |_, _| {
                    fs::write(&cookie, b"cookies changed while closing").unwrap();
                    fs::write(&wal, b"new wal").unwrap();
                    Ok(1)
                },
                |_| None,
            );
            assert_eq!(report.operations_ok, 1, "{browser}: {:?}", report.issues);
            assert!(report.issues.is_empty(), "{browser}: {:?}", report.issues);
            assert!(!cookie.exists(), "{browser}: cookie database remains");
            assert!(!wal.exists(), "{browser}: WAL remains");
            assert!(bookmark.exists() && password.exists(), "{browser}: personal data must remain");
        }
    }

    #[cfg(windows)]
    #[test]
    fn firefox_cookies_require_explicit_selection_and_confirmation() {
        let fixture = BrowserFixture::new();
        let (mut catalog, _) =
            browser_cleanup_fixture(&fixture, "assistools-nonexistent-browser.exe");
        catalog.rules.clear();
        catalog.browser_profiles[0].browser = "Mozilla Firefox".to_owned();
        let profile = catalog.browser_profiles[0].clone();
        let cookies = profile.profile_path.join("cookies.sqlite");
        fs::write(&cookies, b"cookies").unwrap();
        catalog.add_browser_cookie_rule(&profile, &profile.id);
        let rule_id = catalog.rules[0].id.clone();
        assert!(!catalog.rules[0].selected);
        assert!(!catalog.request_rule_selection(&rule_id, true));
        assert!(catalog.has_pending_selection_confirmation());
        assert!(!catalog.rules[0].selected);
        assert!(!catalog.confirm_pending_selection(false));
        assert!(cookies.exists());
        assert!(!catalog.request_rule_selection(&rule_id, true));
        assert!(catalog.confirm_pending_selection(true));
        assert!(catalog.rules[0].selected);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "test local avec navigateurs installés et profils temporaires isolés"]
    fn installed_browsers_clear_a_real_local_test_cookie() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            os::windows::process::CommandExt,
            process::{Command, Stdio},
            sync::{atomic::AtomicBool, mpsc},
        };
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local fixture server");
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let server_stop = Arc::clone(&stopping);
        let (sender, receiver) = mpsc::channel();
        let server = std::thread::spawn(move || {
            while !server_stop.load(Ordering::Acquire) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") && request.len() < 16384
                {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&request);
                let first = text.lines().next().unwrap_or_default();
                let set_cookie = first.starts_with("GET /set ");
                if first.starts_with("GET /set ") || first.starts_with("GET /check ") {
                    let has_cookie = text.lines().any(|line| {
                        line.to_ascii_lowercase().starts_with("cookie:")
                            && line.contains("assistools_fixture=isolated")
                    });
                    let _ = sender.send((set_cookie, has_cookie));
                }
                let cookie = if set_cookie {
                    "Set-Cookie: assistools_fixture=isolated; Max-Age=3600; Path=/; SameSite=Lax\r\n"
                } else {
                    ""
                };
                let body = b"<html><body>Assistools test local</body></html>";
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\n{cookie}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(body);
            }
        });

        struct ServerGuard(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);
        impl Drop for ServerGuard {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
                if let Some(thread) = self.1.take() {
                    let _ = thread.join();
                }
            }
        }
        let _server_guard = ServerGuard(stopping, Some(server));
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
        let browsers = [
            (
                "Google Chrome",
                PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
                false,
            ),
            (
                "Microsoft Edge",
                PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
                false,
            ),
            (
                "Brave",
                [
                    PathBuf::from(
                        r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
                    ),
                    local.join(r"BraveSoftware\Brave-Browser\Application\brave.exe"),
                ]
                .into_iter()
                .find(|path| path.is_file())
                .unwrap_or_default(),
                false,
            ),
            ("Opera", local.join(r"Programs\Opera\opera.exe"), false),
            ("Opera GX", local.join(r"Programs\Opera GX\opera.exe"), false),
            (
                "Mozilla Firefox",
                PathBuf::from(r"C:\Program Files\Mozilla Firefox\firefox.exe"),
                true,
            ),
        ];
        let mut tested = 0;
        for (browser, executable, firefox) in browsers {
            let selected_browser = std::env::var("ASSISTOOLS_TEST_BROWSER").ok();
            if selected_browser.as_deref().is_some_and(|selected| selected != browser) {
                continue;
            }
            if selected_browser.is_none() && matches!(browser, "Brave" | "Opera" | "Opera GX") {
                eprintln!(
                    "{browser}: test sans interface non disponible ; utiliser ASSISTOOLS_TEST_BROWSER pour le lancer explicitement"
                );
                continue;
            }
            let executable =
                std::env::var_os("ASSISTOOLS_TEST_EXE").map(PathBuf::from).unwrap_or(executable);
            if !executable.is_file() {
                eprintln!("{browser}: navigateur absent, test ignoré");
                continue;
            }
            let fixture = BrowserFixture::new();
            let user_data = fixture.0.join("isolated-user-data");
            fs::create_dir_all(&user_data).unwrap();
            let launch = |route: &str| {
                for attempt in 0..3 {
                    while receiver.try_recv().is_ok() {}
                    let mut command = Command::new(&executable);
                    command
                        .creation_flags(CREATE_NO_WINDOW)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null());
                    if firefox {
                        command
                            .args(["--headless", "--no-remote", "--profile"])
                            .arg(&user_data)
                            .arg("--screenshot")
                            .arg(fixture.0.join("page.png"));
                    } else {
                        command
                            .args([
                                "--headless=new",
                                "--disable-gpu",
                                "--no-first-run",
                                "--no-default-browser-check",
                                "--disable-background-networking",
                                "--disable-background-mode",
                                "--disable-component-update",
                            ])
                            .arg(format!("--user-data-dir={}", user_data.display()))
                            .arg("--dump-dom");
                    }
                    let mut child = command
                        .arg(format!("http://{address}/{route}"))
                        .spawn()
                        .expect("start isolated browser");
                    let deadline = std::time::Instant::now() + Duration::from_secs(45);
                    loop {
                        if let Some(status) = child.try_wait().unwrap() {
                            assert!(status.success(), "{browser}: {status}");
                            break;
                        }
                        if std::time::Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            panic!("{browser}: délai dépassé");
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    while let Ok((set, has_cookie)) = receiver.recv_timeout(Duration::from_secs(3))
                    {
                        if set == (route == "set") {
                            return has_cookie;
                        }
                    }
                    eprintln!("{browser} /{route} : relance isolée {}", attempt + 1);
                    std::thread::sleep(Duration::from_secs(1));
                }
                panic!("{browser} /{route} : aucune requête locale après trois lancements");
            };
            assert!(!launch("set"), "{browser}: new profile must start without the cookie");
            assert!(launch("check"), "{browser}: fixture cookie must persist before cleaning");
            let profile_path = if firefox { user_data.clone() } else { user_data.join("Default") };
            let profile = CleanupBrowserProfile {
                id: "fixture.real-browser".to_owned(),
                browser: browser.to_owned(),
                profile_name: "isolé".to_owned(),
                profile_path: profile_path.clone(),
                user_data_path: user_data.clone(),
                cache_path: profile_path.clone(),
                process_names: vec!["assistools-nonexistent-browser.exe".to_owned()],
                selected: true,
            };
            let mut catalog = CleanupCatalog::default();
            catalog.browser_profiles.push(profile.clone());
            catalog.add_browser_cookie_rule(&profile, &profile.id);
            assert!(
                catalog.rules[0].is_available(),
                "{browser}: cookie database must be discovered"
            );
            catalog.rules[0].selected = true;
            let cancel = AtomicBool::new(false);
            catalog.analyze(&cancel, |_, _| {}).unwrap();
            catalog.analysis_complete = true;
            let report = run_selected(catalog, true, &cancel, |_, _| {});
            assert!(report.issues.is_empty(), "{browser}: {:?}", report.issues);
            assert!(report.operations_ok > 0, "{browser}: cookie cleanup did not run");
            assert!(!launch("check"), "{browser}: cookie must be absent after cleaning");
            eprintln!("{browser}: cookie local supprimé avec succès");
            tested += 1;
        }
        assert!(tested > 0, "aucun navigateur installé à vérifier");
    }

    #[cfg(windows)]
    #[test]
    fn shared_browser_cache_is_counted_once_across_selected_profiles() {
        let fixture = BrowserFixture::new();
        let (mut catalog, cache) =
            browser_cleanup_fixture(&fixture, "assistools-nonexistent-browser.exe");
        let mut second = catalog.browser_profiles[0].clone();
        second.id = "fixture.second-profile".to_owned();
        second.profile_name = "Profile 2".to_owned();
        catalog.browser_profiles.push(second.clone());
        catalog.add_browser_rule(
            &second,
            &second.id,
            "shared-cache",
            "Cache partagé",
            "Cache test",
            "Cache recréable",
            vec![cache.clone()],
            true,
            CleanupRisk::Routine,
        );
        catalog.rules.last_mut().unwrap().selected = true;
        let cancel = AtomicBool::new(false);
        catalog.analyze(&cancel, |_, _| {}).unwrap();
        assert_eq!(catalog.selected_bytes(), Some(9));
        assert_eq!(
            catalog.rules.iter().map(|rule| rule.analysis.candidates.len()).sum::<usize>(),
            1
        );
        catalog.analysis_complete = true;
        let report = run_selected(catalog, false, &cancel, |_, _| {});
        assert_eq!(report.bytes_logical_deleted, 9);
        assert_eq!(report.operations_ok, 1);
        assert_eq!(report.operations_skipped, 1);
        assert!(report.issues.is_empty());
        assert!(!cache.join("cache.bin").exists());
    }

    #[cfg(windows)]
    #[test]
    fn browser_multiple_cache_roots_are_scanned_and_cleaned() {
        let fixture = BrowserFixture::new();
        let (mut catalog, first) =
            browser_cleanup_fixture(&fixture, "assistools-nonexistent-browser.exe");
        let second = fixture.0.join("Browser/Default/Code Cache");
        fs::create_dir_all(&second).unwrap();
        fs::write(second.join("code.bin"), b"code").unwrap();
        if let CleanupPageAction::Filesystem { targets, .. } = &mut catalog.rules[0].action {
            targets.push(CleanupTarget { label: "code cache fixture", root: second.clone() });
        } else {
            panic!("expected filesystem cleanup rule");
        }
        catalog.rules[0].location.push(second.display().to_string());
        let cancel = AtomicBool::new(false);
        catalog.analyze(&cancel, |_, _| {}).unwrap();
        assert_eq!(catalog.selected_bytes(), Some(13));
        assert_eq!(catalog.rules[0].analysis.candidates.len(), 2);
        catalog.analysis_complete = true;
        let report = run_selected(catalog, false, &cancel, |_, _| {});
        assert_eq!(report.bytes_logical_deleted, 13);
        assert!(report.issues.is_empty());
        assert!(!first.join("cache.bin").exists());
        assert!(!second.join("code.bin").exists());
    }

    #[cfg(windows)]
    #[test]
    fn browser_cleanup_processes_multiple_bounded_batches() {
        let fixture = BrowserFixture::new();
        let (_, cache) = browser_cleanup_fixture(&fixture, "fake-browser.exe");
        for index in 0..5 {
            fs::write(cache.join(format!("extra-{index}.bin")), b"abcd").unwrap();
        }
        let targets = vec![CleanupTarget { label: "cache test", root: cache.clone() }];
        let result = clean_browser_targets_in_batches(
            &targets,
            std::slice::from_ref(&cache),
            Duration::ZERO,
            &AtomicBool::new(false),
            |_| Ok(()),
            2,
        );
        assert_eq!(result.stats.files_deleted, 6);
        assert_eq!(result.stats.bytes_freed, 29);
        assert!(result.warnings.is_empty());
        assert_eq!(fs::read_dir(cache).unwrap().count(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn browser_cleanup_continues_batches_when_one_file_is_locked() {
        use std::{os::windows::ffi::OsStrExt, ptr};
        use windows_sys::Win32::{
            Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{
                CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
                OPEN_EXISTING,
            },
        };
        let fixture = BrowserFixture::new();
        let (_, cache) = browser_cleanup_fixture(&fixture, "fake-browser.exe");
        for index in 0..5 {
            fs::write(cache.join(format!("extra-{index}.bin")), b"abcd").unwrap();
        }
        let locked = cache.join("cache.bin");
        let wide = locked.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        assert_ne!(handle, INVALID_HANDLE_VALUE);
        let targets = vec![CleanupTarget { label: "cache test", root: cache.clone() }];
        let result = clean_browser_targets_in_batches(
            &targets,
            std::slice::from_ref(&cache),
            Duration::ZERO,
            &AtomicBool::new(false),
            |_| Ok(()),
            2,
        );
        unsafe { CloseHandle(handle) };
        assert_eq!(result.stats.files_deleted, 5);
        assert_eq!(result.stats.files_skipped, 1);
        assert!(!result.warnings.is_empty());
        assert!(locked.exists());
    }

    #[cfg(windows)]
    #[test]
    fn browser_close_failure_is_visible_and_cache_is_preserved() {
        let fixture = BrowserFixture::new();
        let (mut catalog, cache) = browser_cleanup_fixture(&fixture, "fake-browser.exe");
        let cancel = AtomicBool::new(false);
        catalog.analyze(&cancel, |_, _| {}).unwrap();
        catalog.analysis_complete = true;
        let report = run_selected_with_browser_control(
            catalog,
            false,
            &cancel,
            |_, _| {},
            |_, _| Err("accès refusé".to_owned()),
            |_| None,
        );
        assert_eq!(report.operations_skipped, 1);
        assert_eq!(report.bytes_logical_deleted, 0);
        assert!(
            report
                .issues
                .iter()
                .any(|issue| issue.contains("accès refusé") && issue.contains("Navigateur test"))
        );
        assert!(cache.join("cache.bin").exists());
    }

    #[cfg(windows)]
    #[test]
    fn browser_reopened_during_cleanup_is_reported_and_file_is_preserved() {
        let fixture = BrowserFixture::new();
        let (mut catalog, cache) = browser_cleanup_fixture(&fixture, "fake-browser.exe");
        fs::write(cache.join("second.bin"), b"cache two").unwrap();
        fs::write(cache.join("third.bin"), b"cache three").unwrap();
        let cancel = AtomicBool::new(false);
        catalog.analyze(&cancel, |_, _| {}).unwrap();
        catalog.analysis_complete = true;
        let report = run_selected_with_browser_control(
            catalog,
            false,
            &cancel,
            |_, _| {},
            |_, _| Ok(1),
            |_| Some("fake-browser.exe est en cours d’exécution".to_owned()),
        );
        assert_eq!(report.operations_partial, 1);
        assert_eq!(report.bytes_logical_deleted, 0);
        assert!(report.issues.iter().any(|issue| issue.contains("en cours d’exécution")));
        assert!(report.issues.iter().any(|issue| issue.contains("3 fichier(s) conservé(s)")));
        assert!(cache.join("cache.bin").exists());
        assert!(cache.join("second.bin").exists());
        assert!(cache.join("third.bin").exists());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "processus auxiliaire démarré uniquement par le test de fermeture"]
    fn browser_fixture_child() {
        std::thread::sleep(Duration::from_secs(60));
    }

    #[cfg(windows)]
    #[test]
    fn browser_cleanup_closes_only_the_selected_browser_and_then_removes_cache() {
        use std::{
            os::windows::process::CommandExt,
            process::{Child, Command, Stdio},
        };
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        struct ChildGuard(Child);
        impl Drop for ChildGuard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let fixture = BrowserFixture::new();
        let test_binary = std::env::current_exe().unwrap();
        let selected_name = format!("assistools-browser-selected-{}.exe", std::process::id());
        let other_name = format!("assistools-browser-other-{}.exe", std::process::id());
        let selected_exe = fixture.0.join(&selected_name);
        let other_exe = fixture.0.join(&other_name);
        fs::copy(&test_binary, &selected_exe).unwrap();
        fs::copy(&test_binary, &other_exe).unwrap();
        let spawn = |exe: &Path| {
            ChildGuard(
                Command::new(exe)
                    .args([
                        "--exact",
                        "maintenance::cleanup_page::tests::browser_fixture_child",
                        "--ignored",
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .expect("start isolated fake browser"),
            )
        };
        let mut selected = spawn(&selected_exe);
        let mut other = spawn(&other_exe);
        let (mut catalog, cache) = browser_cleanup_fixture(&fixture, &selected_name);
        let cancel = AtomicBool::new(false);
        catalog.analyze(&cancel, |_, _| {}).unwrap();
        assert!(browser_process_running(std::slice::from_ref(&selected_name)).is_some());
        assert_eq!(catalog.selected_bytes(), Some(9));
        catalog.analysis_complete = true;
        let report = run_selected(catalog, false, &cancel, |_, _| {});
        assert_eq!(report.bytes_logical_deleted, 9);
        assert_eq!(report.operations_ok, 1);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        assert!(report.messages.iter().any(|message| message.contains("processus fermé")));
        assert!(selected.0.try_wait().unwrap().is_some(), "selected fake browser must be closed");
        assert!(
            other.0.try_wait().unwrap().is_none(),
            "unselected fake browser must remain running"
        );
        assert!(!cache.join("cache.bin").exists());
        assert!(fixture.0.join("Browser/Default/Bookmarks").exists());
    }
    #[test]
    fn chromium_discovery_accepts_multiple_named_profiles_only() {
        let fixture = BrowserFixture::new();
        let root = fixture.0.join("Google/Chrome/User Data");
        for name in ["Default", "Profile 1", "Profile 2", "System Profile", "Guest Profile"] {
            let profile = root.join(name);
            fs::create_dir_all(&profile).expect("create fake profile directory");
            fs::write(profile.join("Preferences"), b"{}").expect("write profile marker");
        }
        let profiles = chromium_profiles(
            "chrome",
            "Google Chrome",
            &root,
            None,
            vec!["chrome.exe".to_owned()],
        );
        let names =
            profiles.iter().map(|profile| profile.profile_name.as_str()).collect::<HashSet<_>>();
        assert_eq!(names, HashSet::from(["Default", "Profile 1", "Profile 2"]));
        assert!(profiles.iter().all(|profile| !profile.selected));
    }

    #[test]
    fn profile_discovery_covers_chromium_families_and_opera_stable_layout() {
        let fixture = BrowserFixture::new();
        for (id, browser, process) in [
            ("chrome", "Google Chrome", "chrome.exe"),
            ("edge", "Microsoft Edge", "msedge.exe"),
            ("brave", "Brave", "brave.exe"),
        ] {
            let root = fixture.0.join(format!("{id}/User Data"));
            for name in ["Default", "Profile 1"] {
                let profile = root.join(name);
                fs::create_dir_all(&profile).expect("create isolated Chromium profile");
                fs::write(profile.join("Preferences"), b"{}").expect("write profile marker");
            }
            let profiles = chromium_profiles(id, browser, &root, None, vec![process.to_owned()]);
            assert_eq!(profiles.len(), 2, "{browser} profile count");
            assert!(profiles.iter().all(|profile| !profile.selected));
            assert!(profiles.iter().all(|profile| profile.user_data_path == root));
        }

        let opera_root = fixture.0.join("Opera/Opera Stable");
        fs::create_dir_all(&opera_root).expect("create isolated Opera profile");
        fs::write(opera_root.join("Preferences"), b"{}").expect("write Opera profile marker");
        let opera_cache = fixture.0.join("Opera/Local Cache");
        fs::create_dir_all(&opera_cache).expect("create isolated Opera cache path");
        let profiles = chromium_profiles(
            "opera",
            "Opera",
            &opera_root,
            Some(&opera_cache),
            vec!["opera.exe".to_owned()],
        );
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].profile_name, "Stable");
        assert_eq!(profiles[0].profile_path, opera_root);
        assert_eq!(profiles[0].cache_path, opera_cache);
        assert!(!profiles[0].selected);
    }

    #[test]
    fn chromium_crash_reports_cover_user_data_and_profile_roots() {
        let fixture = BrowserFixture::new();
        let user_data = fixture.0.join("Chrome/User Data");
        let profile_path = user_data.join("Default");
        fs::create_dir_all(&profile_path).expect("create isolated Chromium profile");
        let profile = CleanupBrowserProfile {
            id: "browser.chrome.default".to_owned(),
            browser: "Google Chrome".to_owned(),
            profile_name: "Default".to_owned(),
            profile_path: profile_path.clone(),
            user_data_path: user_data.clone(),
            cache_path: profile_path.clone(),
            process_names: vec!["chrome.exe".to_owned()],
            selected: false,
        };
        assert_eq!(
            browser_crash_paths(&profile),
            vec![
                user_data.join("Crashpad/reports"),
                user_data.join("Crash Reports"),
                profile_path.join("Crashpad/reports"),
                profile_path.join("Crash Reports"),
            ]
        );
    }

    #[test]
    fn disabled_browser_profiles_are_not_scanned_until_explicitly_enabled() {
        let fixture = BrowserFixture::new();
        let profile_path = fixture.0.join("Chrome/Profile 1");
        let cache_path = profile_path.join("Cache");
        fs::create_dir_all(&cache_path).expect("create isolated cache fixture");
        fs::write(cache_path.join("cache.bin"), b"synthetic cache fixture")
            .expect("write synthetic cache fixture");
        let group = "browser.chrome.profile-1".to_owned();
        let mut catalog = CleanupCatalog::default();
        catalog.browser_profiles.push(CleanupBrowserProfile {
            id: group.clone(),
            browser: "Google Chrome".to_owned(),
            profile_name: "Profile 1".to_owned(),
            user_data_path: fixture.0.join("Chrome"),
            profile_path,
            cache_path: cache_path.clone(),
            process_names: vec!["chrome.exe".to_owned()],
            selected: false,
        });
        catalog.rules.push(CleanupRule {
            id: "browser.chrome.profile-1.cache".to_owned(),
            section: CleanupSection::Browsers,
            group_id: Some(group),
            name: "Cache fixture".to_owned(),
            description: String::new(),
            consequence: String::new(),
            location: vec![cache_path.display().to_string()],
            selected_by_default: true,
            selected: true,
            risk: CleanupRisk::Routine,
            unavailable_reason: None,
            confirmation: None,
            dashboard_category: None,
            windows_compatibility: String::new(),
            required_privileges: String::new(),
            exclusions: Vec::new(),
            dependencies: Vec::new(),
            conflicts: Vec::new(),
            references: Vec::new(),
            action: CleanupPageAction::Filesystem {
                targets: vec![CleanupTarget {
                    label: "synthetic browser fixture",
                    root: cache_path.clone(),
                }],
                minimum_age: Duration::ZERO,
            },
            analysis: RuleAnalysis::default(),
        });

        catalog.analyze(&AtomicBool::new(false), |_, _| {}).expect("analyze isolated profile");
        assert!(catalog.rules[0].analysis.bytes_recoverable.is_none());

        catalog.browser_profiles[0].selected = true;
        catalog.analyze(&AtomicBool::new(false), |_, _| {}).expect("analyze enabled profile");
        assert_eq!(
            catalog.rules[0].analysis.bytes_recoverable,
            Some(fs::metadata(cache_path.join("cache.bin")).unwrap().len())
        );
    }

    #[test]
    fn browser_profiles_without_available_cleanup_items_have_no_visible_operations() {
        let mut catalog = CleanupCatalog::default();
        let profile_id = "browser.firefox.empty-profile".to_owned();
        catalog.push_unavailable(
            "browser.firefox.empty-profile.cache",
            CleanupSection::Browsers,
            "Cache réseau",
            "Cache Firefox absent.",
            "Aucun cache à nettoyer.",
            true,
            CleanupRisk::Routine,
            Vec::new(),
            Some(profile_id.clone()),
        );
        assert_eq!(catalog.browser_profile_available_rule_count(&profile_id), 0);

        catalog.rules[0].unavailable_reason = None;
        assert_eq!(catalog.browser_profile_available_rule_count(&profile_id), 1);
    }

    #[test]
    fn browser_cache_cleanup_preserves_history_password_bookmark_and_session_files() {
        let fixture = BrowserFixture::new();
        let profile = fixture.0.join("Chrome/User Data/Default");
        let cache = profile.join("Cache/Cache_Data");
        fs::create_dir_all(&cache).expect("create isolated Chromium cache");
        let cache_file = cache.join("synthetic-cache.bin");
        fs::write(&cache_file, b"cache").expect("write synthetic cache");

        for relative in [
            "History",
            "Network/Cookies",
            "Bookmarks",
            "Login Data",
            "Preferences",
            "Sessions/Session_1",
        ] {
            let path = profile.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create synthetic sensitive-data directory");
            }
            fs::write(path, b"preservation sentinel").expect("write preservation sentinel");
        }

        let target = CleanupTarget { label: "synthetic browser cache", root: cache.clone() };
        let scanned = cleanup::analyze_targets_detailed_with_age(
            std::slice::from_ref(&target),
            std::slice::from_ref(&cache),
            &AtomicBool::new(false),
            Duration::ZERO,
        );
        assert_eq!(scanned[0].candidates.len(), 1);

        let blocked = cleanup::clean_candidates_guarded(
            &scanned[0].candidates,
            std::slice::from_ref(&cache),
            &AtomicBool::new(false),
            Duration::ZERO,
            |_| Err("browser is running".to_owned()),
            |_| {},
        );
        assert_eq!(blocked.stats.files_deleted, 0);
        assert_eq!(blocked.stats.files_skipped, 1);
        assert!(cache_file.exists());

        let cleaned = cleanup::clean_candidates_guarded(
            &scanned[0].candidates,
            std::slice::from_ref(&cache),
            &AtomicBool::new(false),
            Duration::ZERO,
            |_| Ok(()),
            |_| {},
        );
        assert_eq!(cleaned.stats.files_deleted, 1);
        assert!(!cache_file.exists());
        for relative in [
            "History",
            "Network/Cookies",
            "Bookmarks",
            "Login Data",
            "Preferences",
            "Sessions/Session_1",
        ] {
            assert!(profile.join(relative).is_file(), "sensitive marker {relative} must remain");
        }
    }

    #[test]
    fn firefox_discovery_resolves_relative_profiles_and_rejects_outside_profiles() {
        let fixture = BrowserFixture::new();
        let roaming = fixture.0.join("Roaming/Mozilla/Firefox");
        let local = fixture.0.join("Local/Mozilla/Firefox");
        let profile = roaming.join("Profiles/test.default-release");
        fs::create_dir_all(&profile).expect("create fake Firefox profile");
        fs::write(
            roaming.join("profiles.ini"),
            "[Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/test.default-release\n[Profile1]\nName=outside\nIsRelative=0\nPath=Z:/unrelated/profile\n",
        )
        .expect("write isolated Firefox profile list");
        let profiles = firefox_profiles(&roaming, &local);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].profile_name, "Release · default-release");
        assert_eq!(profiles[0].profile_path, profile.canonicalize().unwrap());
        assert_eq!(profiles[0].cache_path, local.join("Profiles/test.default-release"));
        assert!(!profiles[0].selected);
    }

    #[test]
    fn firefox_msix_roots_discover_profiles_without_family_name_assumptions() {
        let fixture = BrowserFixture::new();
        let local_app_data = fixture.0.join("AppData/Local");
        let family = "Mozilla.MozillaFirefox_fakepublisher";
        let package = local_app_data.join("Packages").join(family).join("LocalCache");
        let roaming = package.join("Roaming/Mozilla/Firefox");
        let local = package.join("Local/Mozilla/Firefox");
        let profile = roaming.join("Profiles/test.default-esr");
        fs::create_dir_all(&profile).expect("create redirected MSIX Firefox profile");
        let mirrored_local_profile = local.join("Profiles/test.default-esr");
        fs::create_dir_all(&mirrored_local_profile).expect("create local profile cache mirror");
        let local_only_profile = local.join("Profiles/local-only.default");
        fs::create_dir_all(&local_only_profile).expect("create local-only Firefox profile");

        let roots = firefox_msix_profile_roots_with(&local_app_data, |package_family| {
            assert_eq!(package_family, family);
            Ok(vec!["Mozilla.MozillaFirefox_115.6.0.0_x64__fakepublisher".to_owned()])
        });
        assert_eq!(
            roots,
            vec![FirefoxProfileRoots {
                roaming_root: roaming.clone(),
                local_root: local.clone(),
                package_version: Some("115.6.0.0".to_owned()),
            }]
        );
        let mut profiles = firefox_profiles(&roots[0].roaming_root, &roots[0].local_root);
        for profile in &mut profiles {
            profile.profile_name = format!(
                "{} · {}",
                roots[0].package_version.as_deref().unwrap(),
                profile.profile_name
            );
        }
        assert_eq!(profiles.len(), 2);
        assert!(profiles.iter().any(|entry| {
            entry.profile_path == profile.canonicalize().unwrap()
                && entry.profile_name == "115.6.0.0 · ESR · test.default-esr"
        }));
        assert!(
            profiles
                .iter()
                .any(|entry| entry.profile_path == local_only_profile.canonicalize().unwrap())
        );
        assert!(
            !profiles
                .iter()
                .any(|entry| entry.profile_path == mirrored_local_profile.canonicalize().unwrap())
        );

        assert!(firefox_msix_profile_roots_with(&local_app_data, |_| Ok(Vec::new())).is_empty());
    }

    #[test]
    fn firefox_msix_version_uses_the_highest_registered_package_version() {
        let names = vec![
            "Mozilla.Firefox_115.6.0.0_x64__publisher".to_owned(),
            "Mozilla.Firefox_128.3.2.0_x64__publisher".to_owned(),
            "Mozilla.Firefox_128.3.2_x64__publisher".to_owned(),
            "Mozilla.Firefox_preview_x64__publisher".to_owned(),
        ];
        assert_eq!(latest_firefox_package_version(&names).as_deref(), Some("128.3.2.0"));
    }

    #[cfg(windows)]
    #[test]
    fn extended_local_drive_paths_are_not_classified_as_network_paths() {
        let windows = paths::windows_directory().expect("Windows directory");
        let extended_local = PathBuf::from(format!(r"\\?\{}", windows.display()));
        assert!(!is_network_or_removable(&extended_local));
        assert!(is_network_or_removable(Path::new(r"\\?\UNC\server\share\profile")));
    }

    #[test]
    fn firefox_ini_profiles_resolve_relative_and_reject_outside_paths() {
        let roaming = Path::new(r"C:\Users\Fixture\AppData\Roaming\Mozilla\Firefox");
        let local = Path::new(r"C:\Users\Fixture\AppData\Local\Mozilla\Firefox");
        let input = "[Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/abc.default-release\n[Profile1]\nName=outside\nIsRelative=0\nPath=D:/elsewhere/profile\n";
        let parsed = parse_ini_sections(input);
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            parsed[0].values.get("Path").map(String::as_str),
            Some("Profiles/abc.default-release")
        );
        assert!(is_path_child(&roaming.join("Profiles/abc.default-release"), roaming));
        assert!(!is_path_child(Path::new(r"D:\elsewhere\profile"), local));
    }
}
