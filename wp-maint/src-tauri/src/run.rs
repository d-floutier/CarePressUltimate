//! The Maintenance run: the remote Steps of a maintenance, run against a
//! `RemoteWp`. The SSH adapter lives in `ssh.rs`; tests use a scripted fake.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::maintenance::LogLevel;
use crate::sites::SiteInfo;

/// What a WP-CLI subcommand printed and how it exited.
#[derive(Debug, Clone, PartialEq)]
pub struct WpOutput {
    pub stdout: String,
    pub code: i32,
}

/// What became of a write subcommand.
#[derive(Debug, Clone, PartialEq)]
pub enum Written {
    /// The Site received it.
    Sent(WpOutput),
    /// Only recorded: the Site was not changed.
    Recorded,
}

/// The remote WordPress a Maintenance run works on.
///
/// Subcommands are WP-CLI ones without the leading `wp`
/// (`"plugin list --format=json"`), split by whether they change the Site so
/// a Dry run can refuse every write at this seam. The adapter owns everything
/// around them: the WordPress path, the WP-CLI binary, `--allow-root`.
pub trait RemoteWp {
    /// Open the connection and check the remote answers.
    fn connect(&mut self) -> Result<(), String>;
    /// A subcommand that only reads the Site.
    fn read(&mut self, subcommand: &str) -> Result<WpOutput, String>;
    /// A subcommand that changes the Site.
    fn write(&mut self, subcommand: &str) -> Result<Written, String>;
}

/// The Dry run's adapter: reads reach the wrapped remote, writes are only
/// recorded and never sent.
pub struct ReadOnlyWp<'a> {
    remote: &'a mut dyn RemoteWp,
}

impl<'a> ReadOnlyWp<'a> {
    pub fn new(remote: &'a mut dyn RemoteWp) -> Self {
        ReadOnlyWp { remote }
    }
}

impl RemoteWp for ReadOnlyWp<'_> {
    fn connect(&mut self) -> Result<(), String> {
        self.remote.connect()
    }

    fn read(&mut self, subcommand: &str) -> Result<WpOutput, String> {
        self.remote.read(subcommand)
    }

    fn write(&mut self, _subcommand: &str) -> Result<Written, String> {
        Ok(Written::Recorded)
    }
}

/// Receives the progress of a Maintenance run: one `step` per Step, the log
/// lines inside it, and the BEFORE/AFTER snapshots as they are collected.
pub trait RunObserver {
    fn step(&mut self, label: &str);
    fn log(&mut self, level: LogLevel, message: &str);
    /// A `plugins_before`, `themes_before`, `plugins_after` or `themes_after`
    /// list as WP-CLI printed it.
    fn snapshot(&mut self, _name: &str, _json: &str) {}
}

/// What became of a Step that runs a plugin's command (the Backup, the cache
/// purge). Serialized as the text the Report shows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum ActionState {
    #[serde(rename = "OK")]
    Done,
    #[serde(rename = "SKIPPED")]
    Disabled,
    #[serde(rename = "SKIPPED (plugin manquant)")]
    PluginMissing,
    #[serde(rename = "SKIPPED (dry run)")]
    Recorded,
    #[serde(rename = "FAILED")]
    Failed,
}

impl ActionState {
    pub fn label(self) -> &'static str {
        match self {
            ActionState::Done => "OK",
            ActionState::Disabled => "SKIPPED",
            ActionState::PluginMissing => "SKIPPED (plugin manquant)",
            ActionState::Recorded => "SKIPPED (dry run)",
            ActionState::Failed => "FAILED",
        }
    }

    pub fn is_skipped(self) -> bool {
        matches!(
            self,
            ActionState::Disabled | ActionState::PluginMissing | ActionState::Recorded
        )
    }
}

/// What the remote Steps found and did, for the Report and the Mail draft.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct RunSummary {
    pub wp_version_before: String,
    pub wp_version_after: String,
    /// `None` until the Backup Step has run.
    pub backup_status: Option<ActionState>,
    /// `None` until the cache purge Step has run.
    pub cache_status: Option<ActionState>,
    pub plugin_failures: Vec<String>,
    pub theme_failures: Vec<String>,
    pub plugins_before_json: String,
    pub plugins_after_json: String,
    pub themes_before_json: String,
    pub themes_after_json: String,
    /// Whether an update Step (past the Backup) has started: from then on the
    /// Site has changed.
    pub updates_started: bool,
    /// The updates WP-CLI reported as done, in order, as logged.
    pub updates_done: Vec<String>,
}

/// How a Maintenance run or a Dry run ended: one of the four Outcomes of
/// GLOSSARY.md, sent as is across the Tauri seam (`kind`: `succeeded`,
/// `warnings`, `failed` or `cancelled`). `S` is what a run that went through
/// hands over: the `RunSummary` here, the Report and Mail draft paths once
/// `maintenance.rs` has written them.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Outcome<S = RunSummary> {
    /// The run went through without a Warning.
    Succeeded { summary: S },
    /// The run went through with non-blocking problems: a plugin or theme
    /// left un-updated, a failed core or translation update, a missing backup
    /// or cache plugin, a failed cache purge.
    Warnings { summary: S, warnings: Vec<String> },
    /// The run stopped at `step` because of `reason`. `summary` holds what
    /// the Steps before it collected.
    Failed {
        step: String,
        reason: String,
        summary: RunSummary,
    },
    /// The user cancelled; `step` is the Step that did not complete.
    /// `summary` holds what the Steps before it collected and did.
    Cancelled { step: String, summary: RunSummary },
}

/// The four Outcomes without their details, as the run history stores them.
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum OutcomeKind {
    Succeeded,
    Warnings,
    Failed,
    Cancelled,
}

/// What a cancelled run gives as its reason, in the Report.
pub const CANCELLED_BY_USER: &str = "Annulée par l'utilisateur";

impl<S> Outcome<S> {
    /// The Outcome of a run that went through: the one place deciding
    /// between `succeeded` and `warnings`.
    pub fn went_through(summary: S, warnings: Vec<String>) -> Self {
        if warnings.is_empty() {
            Outcome::Succeeded { summary }
        } else {
            Outcome::Warnings { summary, warnings }
        }
    }

    pub fn kind(&self) -> OutcomeKind {
        match self {
            Outcome::Succeeded { .. } => OutcomeKind::Succeeded,
            Outcome::Warnings { .. } => OutcomeKind::Warnings,
            Outcome::Failed { .. } => OutcomeKind::Failed,
            Outcome::Cancelled { .. } => OutcomeKind::Cancelled,
        }
    }

    /// Title and body of the macOS notification for this Outcome.
    pub fn notification(&self, site_name: &str) -> (String, String) {
        let (title, body) = match self {
            Outcome::Succeeded { .. } => (
                "Succès".to_string(),
                format!("Maintenance de {} terminée avec succès.", site_name),
            ),
            Outcome::Warnings { warnings, .. } => (
                "Succès avec avertissements".to_string(),
                format!(
                    "Maintenance de {} terminée avec {} avertissement(s).",
                    site_name,
                    warnings.len()
                ),
            ),
            Outcome::Failed { step, reason, .. } => (
                format!("Échec à l'étape {}", step),
                format!("Maintenance de {} : {}", site_name, reason),
            ),
            Outcome::Cancelled { step, .. } => (
                "Annulée".to_string(),
                format!("Maintenance de {} annulée à l'étape {}.", site_name, step),
            ),
        };
        (format!("WP Maint — {}", title), body)
    }
}

/// Why the Steps stopped before the end of the plan.
enum Stop {
    Failed(String),
    Cancelled,
}

impl From<String> for Stop {
    fn from(reason: String) -> Self {
        Stop::Failed(reason)
    }
}

/// Whether a run changes the Site (`Live`) or only reads it (`DryRun`). The
/// front names them `maintenance` and `dry-run`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
pub enum Mode {
    #[serde(rename = "maintenance")]
    Live,
    #[serde(rename = "dry-run")]
    DryRun,
}

/// Whether a Step changes the Site.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Access {
    Read,
    Write,
}

/// A named Step of a Maintenance run.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    CheckSsh,
    CheckWordPress,
    CollectBefore,
    Backup,
    UpdateCore,
    UpdatePlugins,
    UpdateThemes,
    UpdateCoreTranslations,
    UpdatePluginTranslations,
    UpdateThemeTranslations,
    DetectFailures,
    PurgeCache,
    CollectAfter,
}

/// The one list of Steps: the live run, the Dry run and the step total are
/// all derived from it.
const PLAN: [Step; 13] = [
    Step::CheckSsh,
    Step::CheckWordPress,
    Step::CollectBefore,
    Step::Backup,
    Step::UpdateCore,
    Step::UpdatePlugins,
    Step::UpdateThemes,
    Step::UpdateCoreTranslations,
    Step::UpdatePluginTranslations,
    Step::UpdateThemeTranslations,
    Step::DetectFailures,
    Step::PurgeCache,
    Step::CollectAfter,
];

impl Step {
    fn label(self) -> &'static str {
        match self {
            Step::CheckSsh => "Vérification de la connexion SSH",
            Step::CheckWordPress => "Vérification de WordPress et WP-CLI",
            Step::CollectBefore => "Collecte de l'état initial (BEFORE)",
            Step::Backup => "Sauvegarde UpdraftPlus",
            Step::UpdateCore => "Mise à jour du cœur WordPress",
            Step::UpdatePlugins => "Mise à jour des plugins",
            Step::UpdateThemes => "Mise à jour des thèmes",
            Step::UpdateCoreTranslations => "Mise à jour des traductions (cœur)",
            Step::UpdatePluginTranslations => "Mise à jour des traductions (plugins)",
            Step::UpdateThemeTranslations => "Mise à jour des traductions (thèmes)",
            Step::DetectFailures => "Détection des mises à jour échouées",
            Step::PurgeCache => "Purge du cache WP Rocket",
            Step::CollectAfter => "Collecte de l'état final (AFTER)",
        }
    }

    fn access(self) -> Access {
        match self {
            Step::CheckSsh
            | Step::CheckWordPress
            | Step::CollectBefore
            | Step::DetectFailures
            | Step::CollectAfter => Access::Read,
            Step::Backup
            | Step::UpdateCore
            | Step::UpdatePlugins
            | Step::UpdateThemes
            | Step::UpdateCoreTranslations
            | Step::UpdatePluginTranslations
            | Step::UpdateThemeTranslations
            | Step::PurgeCache => Access::Write,
        }
    }

    /// The Dry run stops after the cache purge: the AFTER state and the
    /// failure detection only mean something once the updates were sent.
    fn in_dry_run(self) -> bool {
        !matches!(self, Step::DetectFailures | Step::CollectAfter)
    }
}

fn steps(mode: Mode) -> impl Iterator<Item = Step> {
    PLAN.into_iter().filter(move |step| mode == Mode::Live || step.in_dry_run())
}

/// How many Steps a run in this `mode` goes through.
pub fn step_total(mode: Mode) -> usize {
    steps(mode).count()
}

/// Run the remote Steps of a maintenance on `site`, in order.
///
/// Ends `Failed` when a fatal Step fails (connection, WP-CLI check,
/// BEFORE/AFTER state, an enabled Backup) and `Cancelled` when `cancel` is set
/// before a Step starts or before the next plugin update.
pub fn execute(
    site: &SiteInfo,
    remote: &mut dyn RemoteWp,
    observer: &mut dyn RunObserver,
    cancel: &AtomicBool,
) -> Outcome {
    run(Mode::Live, site, remote, observer, cancel)
}

/// Run the plan's Steps up to the cache purge through a `ReadOnlyWp`: read
/// subcommands really run, write subcommands are only logged as « serait
/// exécutée ». Fails and can be cancelled like a live run.
pub fn dry_run(
    site: &SiteInfo,
    remote: &mut dyn RemoteWp,
    observer: &mut dyn RunObserver,
    cancel: &AtomicBool,
) -> Outcome {
    let mut read_only = ReadOnlyWp::new(remote);
    run(Mode::DryRun, site, &mut read_only, observer, cancel)
}

fn run(
    mode: Mode,
    site: &SiteInfo,
    remote: &mut dyn RemoteWp,
    observer: &mut dyn RunObserver,
    cancel: &AtomicBool,
) -> Outcome {
    let mut run = Run {
        mode,
        site,
        remote,
        observer,
        cancel,
        current: PLAN[0],
        summary: RunSummary::default(),
        warnings: Vec::new(),
    };
    let walked = steps(mode).try_for_each(|step| {
        run.step(step)?;
        run.perform(step)
    });
    let step = run.current.label().to_string();
    match walked {
        Ok(()) => Outcome::went_through(run.summary, run.warnings),
        Err(Stop::Failed(reason)) => Outcome::Failed {
            step,
            reason,
            summary: run.summary,
        },
        Err(Stop::Cancelled) => Outcome::Cancelled {
            step,
            summary: run.summary,
        },
    }
}

struct Run<'a> {
    mode: Mode,
    site: &'a SiteInfo,
    remote: &'a mut dyn RemoteWp,
    observer: &'a mut dyn RunObserver,
    cancel: &'a AtomicBool,
    /// The Step being performed, or about to start when a cancel stops it.
    current: Step,
    summary: RunSummary,
    warnings: Vec<String>,
}

/// A Step that runs a plugin's command only when the Site enables it and the
/// plugin is installed. Gives the `ActionState` of the Step, or the failure
/// message, which the caller logs and decides whether it is fatal.
struct OptionalAction {
    enabled: bool,
    plugin: &'static str,
    subcommand: &'static str,
    disabled: &'static str,
    missing: &'static str,
    done: &'static str,
    failed: &'static str,
}

/// What a WordPress state Step (BEFORE or AFTER) reads.
struct WpState {
    wp_version: String,
    plugins_json: String,
    themes_json: String,
}

/// What follows a failed update.
#[derive(Clone, Copy)]
enum IfFailed {
    /// Only logged: the failure detection Step turns what stays un-updated
    /// into a Warning.
    Detected,
    /// Nothing detects it later: it is a Warning now.
    Warn,
}

impl Run<'_> {
    fn step(&mut self, step: Step) -> Result<(), Stop> {
        self.current = step;
        self.check_cancel()?;
        self.observer.step(step.label());
        if self.mode == Mode::Live && step.access() == Access::Write && step != Step::Backup {
            self.summary.updates_started = true;
        }
        Ok(())
    }

    fn check_cancel(&self) -> Result<(), Stop> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Stop::Cancelled);
        }
        Ok(())
    }

    /// Log a Warning and keep it for the Outcome of the run.
    fn warn(&mut self, warning: &str) {
        self.observer.log(LogLevel::Warning, warning);
        self.warnings.push(warning.to_string());
    }

    fn perform(&mut self, step: Step) -> Result<(), Stop> {
        let site = self.site;
        match step {
            Step::CheckSsh => self.connect(),
            Step::CheckWordPress => self.check_wordpress(),
            Step::CollectBefore => {
                let state = self.collect("BEFORE")?;
                self.summary.wp_version_before = state.wp_version;
                self.summary.plugins_before_json = state.plugins_json;
                self.summary.themes_before_json = state.themes_json;
                Ok(())
            }
            Step::Backup => {
                let backup = self.optional_plugin_action(OptionalAction {
                    enabled: site.backup_enabled,
                    plugin: "updraftplus",
                    subcommand: "updraftplus backup",
                    disabled: "Sauvegarde désactivée pour ce site",
                    missing: "UpdraftPlus non installé, sauvegarde ignorée",
                    done: "Sauvegarde terminée avec succès",
                    failed: "Sauvegarde échouée",
                });
                self.summary.backup_status = match backup {
                    Ok(state) => Some(state),
                    // Updating a Site without a fresh Backup risks an unrecoverable Site.
                    Err(failure) => {
                        self.summary.backup_status = Some(ActionState::Failed);
                        self.observer.log(LogLevel::Error, &failure);
                        return Err(Stop::Failed(failure));
                    }
                };
                Ok(())
            }
            Step::UpdateCore => Ok(self.update(step.label(), "core update", IfFailed::Warn)),
            Step::UpdatePlugins => self.update_plugins(),
            Step::UpdateThemes => {
                Ok(self.update(step.label(), "theme update --all", IfFailed::Detected))
            }
            Step::UpdateCoreTranslations => {
                Ok(self.update(step.label(), "language core update", IfFailed::Warn))
            }
            Step::UpdatePluginTranslations => {
                Ok(self.update(step.label(), "language plugin update --all", IfFailed::Warn))
            }
            Step::UpdateThemeTranslations => {
                Ok(self.update(step.label(), "language theme update --all", IfFailed::Warn))
            }
            Step::DetectFailures => {
                self.detect_failures();
                Ok(())
            }
            Step::PurgeCache => {
                let cache = self.optional_plugin_action(OptionalAction {
                    enabled: site.cache_clear_enabled,
                    plugin: "wp-rocket",
                    subcommand: "rocket clean --confirm",
                    disabled: "Purge du cache désactivée pour ce site",
                    missing: "WP Rocket non installé, purge ignorée",
                    done: "Cache purgé avec succès",
                    failed: "Purge échouée",
                });
                self.summary.cache_status = Some(match cache {
                    Ok(state) => state,
                    Err(failure) => {
                        self.warn(&failure);
                        ActionState::Failed
                    }
                });
                Ok(())
            }
            Step::CollectAfter => {
                let state = self.collect("AFTER")?;
                self.summary.wp_version_after = state.wp_version;
                self.summary.plugins_after_json = state.plugins_json;
                self.summary.themes_after_json = state.themes_json;
                Ok(())
            }
        }
    }

    fn connect(&mut self) -> Result<(), Stop> {
        let site = self.site;
        let msg = format!("Connexion à {}@{}:{}", site.user, site.host, site.port);
        self.observer.log(LogLevel::Info, &msg);
        if let Err(e) = self.remote.connect() {
            self.observer.log(LogLevel::Error, &format!("Échec de connexion SSH : {}", e));
            return Err(Stop::Failed(e));
        }
        self.observer.log(LogLevel::Success, "Connexion SSH OK");
        Ok(())
    }

    fn check_wordpress(&mut self) -> Result<(), Stop> {
        let out = match self.remote.read("core version") {
            Ok(out) => out,
            Err(e) => {
                self.observer.log(LogLevel::Error, &format!("Erreur WP-CLI : {}", e));
                return Err(Stop::Failed(e));
            }
        };
        if out.code != 0 {
            let msg = format!("WP-CLI inaccessible ou WordPress absent (code {})", out.code);
            self.observer.log(LogLevel::Error, &msg);
            return Err(Stop::Failed(msg));
        }
        let version = last_line(&out.stdout, "?");
        self.observer
            .log(LogLevel::Success, &format!("WordPress détecté : version {}", version));
        Ok(())
    }

    /// Read the WordPress state at `moment` (`BEFORE` or `AFTER`) and hand
    /// its plugin and theme lists to the observer. Its failure stops the run.
    fn collect(&mut self, moment: &str) -> Result<WpState, Stop> {
        let state = WpState {
            wp_version: last_line(&self.read("core version")?, "").to_string(),
            plugins_json: self.read("plugin list --format=json")?,
            themes_json: self.read("theme list --format=json")?,
        };
        let suffix = moment.to_lowercase();
        self.observer.snapshot(&format!("plugins_{suffix}"), &state.plugins_json);
        self.observer.snapshot(&format!("themes_{suffix}"), &state.themes_json);
        let msg = format!("État {} collecté — WP {}", moment, state.wp_version);
        self.observer.log(LogLevel::Success, &msg);
        Ok(state)
    }

    /// A read the run cannot do without: its failure stops the run.
    fn read(&mut self, subcommand: &str) -> Result<String, String> {
        Ok(self.remote.read(subcommand)?.stdout.trim().to_string())
    }

    /// Send a write subcommand. `None` when the remote only recorded it, as
    /// in a Dry run.
    fn write(&mut self, subcommand: &str) -> Result<Option<WpOutput>, String> {
        debug_assert_eq!(self.current.access(), Access::Write, "write in a read Step");
        match self.remote.write(subcommand)? {
            Written::Sent(out) => Ok(Some(out)),
            Written::Recorded => {
                let msg = format!("⏭ serait exécutée : `{}`", subcommand);
                self.observer.log(LogLevel::Info, &msg);
                Ok(None)
            }
        }
    }

    /// An update whose failure does not stop the run.
    fn update(&mut self, label: &str, subcommand: &str, if_failed: IfFailed) {
        let failure = match self.write(subcommand) {
            Ok(None) => return,
            Ok(Some(WpOutput { stdout, code: 0 })) => {
                let msg = format!("{} — {}", label, last_line(&stdout, "OK"));
                self.observer.log(LogLevel::Success, &msg);
                self.summary.updates_done.push(msg);
                return;
            }
            Ok(Some(WpOutput { stdout, code })) => {
                format!("{} — code {} : {}", label, code, last_line(&stdout, "(pas de sortie)"))
            }
            Err(e) => format!("{} — erreur : {}", label, e),
        };
        match if_failed {
            IfFailed::Detected => self.observer.log(LogLevel::Warning, &failure),
            IfFailed::Warn => self.warn(&failure),
        }
    }

    /// One `plugin update` per plugin, so one failing plugin does not stop
    /// the others. A cancel takes effect before the next plugin; plugins
    /// already updated stay updated.
    fn update_plugins(&mut self) -> Result<(), Stop> {
        let plugins = match self.remote.read("plugin list --update=available --field=name") {
            Ok(out) => names(&out.stdout),
            Err(e) => {
                let msg = format!(
                    "Mise à jour des plugins — impossible de lister les plugins : {}",
                    e
                );
                self.observer.log(LogLevel::Warning, &msg);
                return Ok(());
            }
        };
        if plugins.is_empty() {
            self.observer.log(
                LogLevel::Success,
                "Mise à jour des plugins — aucun plugin à mettre à jour",
            );
        }
        for plugin in plugins {
            self.check_cancel()?;
            let label = format!("Plugin {}", plugin);
            self.update(&label, &format!("plugin update {}", plugin), IfFailed::Detected);
        }
        Ok(())
    }

    fn detect_failures(&mut self) {
        if let Ok(out) = self.remote.read("plugin list --update=available --field=name") {
            self.summary.plugin_failures = names(&out.stdout);
        }
        if let Ok(out) = self.remote.read("theme list --update=available --field=name") {
            self.summary.theme_failures = names(&out.stdout);
        }
        let (plugins, themes) = (&self.summary.plugin_failures, &self.summary.theme_failures);
        if plugins.is_empty() && themes.is_empty() {
            self.observer.log(LogLevel::Success, "Aucune mise à jour échouée");
            return;
        }
        let mut warnings = Vec::new();
        if !plugins.is_empty() {
            warnings.push(format!("Plugins non mis à jour : {}", plugins.join(", ")));
        }
        if !themes.is_empty() {
            warnings.push(format!("Thèmes non mis à jour : {}", themes.join(", ")));
        }
        for warning in warnings {
            self.warn(&warning);
        }
    }

    fn optional_plugin_action(&mut self, action: OptionalAction) -> Result<ActionState, String> {
        if !action.enabled {
            self.observer.log(LogLevel::Info, action.disabled);
            return Ok(ActionState::Disabled);
        }
        let installed = self
            .remote
            .read(&format!("plugin is-installed {}", action.plugin))
            .map(|out| out.code == 0)
            .unwrap_or(false);
        if !installed {
            self.warn(action.missing);
            return Ok(ActionState::PluginMissing);
        }
        match self.write(action.subcommand) {
            Ok(None) => Ok(ActionState::Recorded),
            Ok(Some(WpOutput { code: 0, .. })) => {
                self.observer.log(LogLevel::Success, action.done);
                Ok(ActionState::Done)
            }
            Ok(Some(WpOutput { stdout, code })) => {
                Err(format!("{} (code {}) : {}", action.failed, code, stdout.trim()))
            }
            Err(e) => Err(format!("{} : {}", action.failed, e)),
        }
    }
}

fn last_line<'s>(output: &'s str, default: &'s str) -> &'s str {
    output.trim().lines().last().unwrap_or(default)
}

fn names(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

/// Test doubles for the Maintenance run, shared with `maintenance.rs` tests.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    use std::sync::Arc;

    /// A remote that answers from a script. A subcommand with several queued
    /// answers gives them in order and repeats the last one; an unscripted
    /// subcommand succeeds with no output.
    #[derive(Default)]
    pub(crate) struct ScriptedWp {
        pub(crate) connect_error: Option<String>,
        pub(crate) answers: HashMap<String, VecDeque<(String, i32)>>,
        pub(crate) calls: Vec<String>,
        /// Sets the flag once this subcommand is sent, as a user clicking
        /// Cancel while it runs.
        pub(crate) cancel_on: Option<(String, Arc<AtomicBool>)>,
        /// The connection drops once this subcommand has answered: every
        /// later subcommand fails.
        pub(crate) lose_connection_after: Option<String>,
        pub(crate) connection_lost: bool,
    }

    impl ScriptedWp {
        pub(crate) fn answer(mut self, subcommand: &str, stdout: &str, code: i32) -> Self {
            self.answers
                .entry(subcommand.to_string())
                .or_default()
                .push_back((stdout.to_string(), code));
            self
        }
    }

    impl RemoteWp for ScriptedWp {
        fn connect(&mut self) -> Result<(), String> {
            match &self.connect_error {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }

        fn read(&mut self, subcommand: &str) -> Result<WpOutput, String> {
            self.send(subcommand)
        }

        fn write(&mut self, subcommand: &str) -> Result<Written, String> {
            self.send(subcommand).map(Written::Sent)
        }
    }

    impl ScriptedWp {
        fn send(&mut self, subcommand: &str) -> Result<WpOutput, String> {
            self.calls.push(subcommand.to_string());
            if self.connection_lost {
                return Err("Connexion SSH perdue".into());
            }
            if self.lose_connection_after.as_deref() == Some(subcommand) {
                self.connection_lost = true;
            }
            if let Some((trigger, cancel)) = &self.cancel_on {
                if trigger == subcommand {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            let (stdout, code) = match self.answers.get_mut(subcommand) {
                Some(queue) if queue.len() > 1 => queue.pop_front().unwrap(),
                Some(queue) => queue.front().cloned().unwrap_or_default(),
                None => (String::new(), 0),
            };
            Ok(WpOutput { stdout, code })
        }
    }

    #[derive(Default)]
    pub(crate) struct RecordingObserver {
        pub(crate) steps: Vec<String>,
        pub(crate) logs: Vec<(LogLevel, String)>,
        /// Sets the flag once this Step starts, as a user clicking Cancel
        /// during it.
        pub(crate) cancel_on_step: Option<(String, Arc<AtomicBool>)>,
    }

    impl RunObserver for RecordingObserver {
        fn step(&mut self, label: &str) {
            self.steps.push(label.to_string());
            if let Some((trigger, cancel)) = &self.cancel_on_step {
                if trigger == label {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
        }
        fn log(&mut self, level: LogLevel, message: &str) {
            self.logs.push((level, message.to_string()));
        }
    }

    pub(crate) fn site(backup: bool, cache: bool) -> SiteInfo {
        SiteInfo {
            id: "client-a".into(),
            name: "Studio Exemple".into(),
            host: "ssh.example.com".into(),
            user: "studio".into(),
            port: "22".into(),
            key_path: None,
            wp_path: "/var/www/studio".into(),
            wp_cli_path: None,
            domain: "https://studio.example.com/".into(),
            client_email: "contact@example.com".into(),
            allow_root: false,
            backup_enabled: backup,
            cache_clear_enabled: cache,
        }
    }

    pub(crate) const PLUGINS_BEFORE: &str = r#"[{"name":"akismet","version":"5.0"}]"#;
    pub(crate) const PLUGINS_AFTER: &str = r#"[{"name":"akismet","version":"5.1"}]"#;

    /// A site where every Step succeeds and one plugin gets updated.
    pub(crate) fn healthy_site() -> ScriptedWp {
        ScriptedWp::default()
            .answer("core version", "6.4.0", 0)
            .answer("core version", "6.4.0", 0)
            .answer("core version", "6.5.0", 0)
            .answer("plugin list --format=json", PLUGINS_BEFORE, 0)
            .answer("plugin list --format=json", PLUGINS_AFTER, 0)
            .answer("theme list --format=json", "[]", 0)
            .answer("plugin list --update=available --field=name", "akismet\n", 0)
            .answer("plugin list --update=available --field=name", "", 0)
            .answer("plugin update akismet", "Success: Updated 1 of 1 plugins.", 0)
            .answer("updraftplus backup", "Backup complete", 0)
            .answer("rocket clean --confirm", "Success", 0)
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Arc;

    /// The summary and Warnings of a run that went through.
    fn succeeded(outcome: Outcome) -> (RunSummary, Vec<String>) {
        match outcome {
            Outcome::Succeeded { summary } => (summary, vec![]),
            Outcome::Warnings { summary, warnings } => (summary, warnings),
            other => panic!("the run should succeed: {other:?}"),
        }
    }

    fn cancelled_at(outcome: Outcome) -> String {
        match outcome {
            Outcome::Cancelled { step, .. } => step,
            other => panic!("the run should be cancelled: {other:?}"),
        }
    }

    fn failed(outcome: Outcome) -> (String, String) {
        match outcome {
            Outcome::Failed { step, reason, .. } => (step, reason),
            other => panic!("the run should fail: {other:?}"),
        }
    }


    const STEPS: [&str; 13] = [
        "Vérification de la connexion SSH",
        "Vérification de WordPress et WP-CLI",
        "Collecte de l'état initial (BEFORE)",
        "Sauvegarde UpdraftPlus",
        "Mise à jour du cœur WordPress",
        "Mise à jour des plugins",
        "Mise à jour des thèmes",
        "Mise à jour des traductions (cœur)",
        "Mise à jour des traductions (plugins)",
        "Mise à jour des traductions (thèmes)",
        "Détection des mises à jour échouées",
        "Purge du cache WP Rocket",
        "Collecte de l'état final (AFTER)",
    ];

    #[test]
    fn full_run_goes_through_every_step_and_summarises_it() {
        let mut remote = healthy_site();
        let mut observer = RecordingObserver::default();

        let (summary, warnings) =
            succeeded(execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false)));

        assert_eq!(observer.steps, STEPS);
        assert!(warnings.is_empty(), "no Warning on a healthy Site: {warnings:?}");
        assert_eq!(
            summary,
            RunSummary {
                wp_version_before: "6.4.0".into(),
                wp_version_after: "6.5.0".into(),
                backup_status: Some(ActionState::Done),
                cache_status: Some(ActionState::Done),
                plugin_failures: vec![],
                theme_failures: vec![],
                plugins_before_json: PLUGINS_BEFORE.into(),
                plugins_after_json: PLUGINS_AFTER.into(),
                themes_before_json: "[]".into(),
                themes_after_json: "[]".into(),
                updates_started: true,
                updates_done: vec![
                    "Mise à jour du cœur WordPress — OK".into(),
                    "Plugin akismet — Success: Updated 1 of 1 plugins.".into(),
                    "Mise à jour des thèmes — OK".into(),
                    "Mise à jour des traductions (cœur) — OK".into(),
                    "Mise à jour des traductions (plugins) — OK".into(),
                    "Mise à jour des traductions (thèmes) — OK".into(),
                ],
            }
        );
        for sent in [
            "updraftplus backup",
            "core update",
            "plugin update akismet",
            "theme update --all",
            "language core update",
            "language plugin update --all",
            "language theme update --all",
            "rocket clean --confirm",
        ] {
            assert!(remote.calls.iter().any(|c| c == sent), "should send `{sent}`");
        }
    }

    #[test]
    fn disabled_backup_and_cache_are_skipped() {
        let mut remote = healthy_site();
        let (summary, warnings) = succeeded(execute(
            &site(false, false),
            &mut remote,
            &mut RecordingObserver::default(),
            &AtomicBool::new(false),
        ));

        assert!(warnings.is_empty(), "a disabled Step is no Warning: {warnings:?}");
        assert_eq!(summary.backup_status, Some(ActionState::Disabled));
        assert_eq!(summary.cache_status, Some(ActionState::Disabled));
        assert!(!remote.calls.iter().any(|c| c == "updraftplus backup"));
        assert!(!remote.calls.iter().any(|c| c == "rocket clean --confirm"));
    }

    #[test]
    fn plugin_still_outdated_after_updates_is_a_warning_of_the_run() {
        let mut remote = ScriptedWp::default()
            .answer("plugin list --update=available --field=name", "akismet\n", 0)
            .answer("plugin update akismet", "Error: could not update", 1);

        let outcome = execute(
            &site(false, false),
            &mut remote,
            &mut RecordingObserver::default(),
            &AtomicBool::new(false),
        );

        let Outcome::Warnings { summary, warnings } = outcome else {
            panic!("an un-updated plugin does not fail the run: {outcome:?}");
        };
        assert_eq!(summary.plugin_failures, vec!["akismet".to_string()]);
        assert_eq!(warnings, ["Plugins non mis à jour : akismet"]);
    }

    #[test]
    fn failed_connection_fails_at_the_ssh_step() {
        let mut remote = ScriptedWp {
            connect_error: Some("Échec du handshake SSH".into()),
            ..Default::default()
        };
        let mut observer = RecordingObserver::default();

        let (step, err) =
            failed(execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false)));

        assert_eq!(step, "Vérification de la connexion SSH");
        assert!(err.contains("Échec du handshake SSH"));
        assert_eq!(observer.steps, ["Vérification de la connexion SSH"]);
        assert!(observer
            .logs
            .iter()
            .any(|(level, m)| *level == LogLevel::Error && m.contains("Échec du handshake SSH")));
        assert!(remote.calls.is_empty(), "nothing is sent without a connection");
    }

    #[test]
    fn missing_wp_cli_fails_at_the_wordpress_step() {
        let mut remote = ScriptedWp::default().answer("core version", "wp: command not found", 127);
        let mut observer = RecordingObserver::default();

        let (step, err) =
            failed(execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false)));

        assert_eq!(step, "Vérification de WordPress et WP-CLI");
        assert!(err.contains("code 127"));
        assert_eq!(observer.steps.last().unwrap(), "Vérification de WordPress et WP-CLI");
    }

    fn sent_an_update(remote: &ScriptedWp) -> bool {
        remote
            .calls
            .iter()
            .any(|c| c.split_whitespace().any(|word| word == "update"))
    }

    #[test]
    fn failed_backup_fails_at_the_backup_step_before_any_update() {
        let mut remote = healthy_site().answer("updraftplus backup", "Error: disk full", 1);
        // healthy_site already queued a successful backup: drop it.
        remote.answers.get_mut("updraftplus backup").unwrap().pop_front();
        let mut observer = RecordingObserver::default();

        let outcome = execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false));

        let Outcome::Failed { step, reason: err, summary } = outcome else {
            panic!("a failed Backup fails the run: {outcome:?}");
        };
        assert_eq!(step, "Sauvegarde UpdraftPlus");
        assert_eq!(summary.wp_version_before, "6.4.0", "the partial summary keeps BEFORE");
        assert!(err.contains("disk full"), "the error says why: {err}");
        assert_eq!(observer.steps.last().unwrap(), "Sauvegarde UpdraftPlus");
        assert!(observer
            .logs
            .iter()
            .any(|(level, m)| *level == LogLevel::Error && m.contains("disk full")));
        assert!(!sent_an_update(&remote), "no update after a failed Backup: {:?}", remote.calls);
    }

    #[test]
    fn missing_updraftplus_continues_with_a_warning() {
        let mut remote = healthy_site().answer("plugin is-installed updraftplus", "", 1);
        let mut observer = RecordingObserver::default();

        let (summary, warnings) =
            succeeded(execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false)));

        assert_eq!(warnings, ["UpdraftPlus non installé, sauvegarde ignorée"]);
        assert_eq!(summary.backup_status, Some(ActionState::PluginMissing));
        assert!(observer
            .logs
            .iter()
            .any(|(level, m)| *level == LogLevel::Warning && m.contains("UpdraftPlus non installé")));
        assert!(!remote.calls.iter().any(|c| c == "updraftplus backup"));
        assert!(sent_an_update(&remote));
    }

    #[test]
    fn cancelled_run_stops_before_the_next_step() {
        let mut remote = healthy_site();
        let mut observer = RecordingObserver::default();

        let outcome = execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(true));

        assert_eq!(cancelled_at(outcome), "Vérification de la connexion SSH");
        assert!(observer.steps.is_empty());
        assert!(remote.calls.is_empty());
    }

    #[test]
    fn cancel_during_the_plugin_loop_stops_before_the_next_plugin_update() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut remote = healthy_site();
        // Three plugins to update instead of healthy_site's one.
        remote.answers.insert(
            "plugin list --update=available --field=name".into(),
            VecDeque::from([("akismet\njetpack\nwoocommerce\n".into(), 0)]),
        );
        remote.cancel_on = Some(("plugin update jetpack".into(), cancel.clone()));
        let mut observer = RecordingObserver::default();

        let outcome = execute(&site(true, true), &mut remote, &mut observer, &cancel);

        assert_eq!(cancelled_at(outcome), "Mise à jour des plugins");
        assert!(remote.calls.iter().any(|c| c == "plugin update akismet"));
        assert!(!remote.calls.iter().any(|c| c == "plugin update woocommerce"));
        // Already updated plugins stay updated: nothing is sent after the cancel.
        assert_eq!(remote.calls.last().unwrap(), "plugin update jetpack");
        assert_eq!(observer.steps.last().unwrap(), "Mise à jour des plugins");
    }

    /// The write subcommands `healthy_site` gets in a live run.
    const WRITES: [&str; 8] = [
        "updraftplus backup",
        "core update",
        "plugin update akismet",
        "theme update --all",
        "language core update",
        "language plugin update --all",
        "language theme update --all",
        "rocket clean --confirm",
    ];

    #[test]
    fn dry_run_sends_every_read_and_only_logs_the_writes() {
        let mut remote = healthy_site();
        let mut observer = RecordingObserver::default();

        succeeded(dry_run(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false)));

        for read in [
            "core version",
            "plugin list --format=json",
            "theme list --format=json",
            "plugin is-installed updraftplus",
            "plugin list --update=available --field=name",
            "plugin is-installed wp-rocket",
        ] {
            assert!(remote.calls.iter().any(|c| c == read), "should send `{read}`");
        }
        for write in WRITES {
            assert!(!remote.calls.iter().any(|c| c == write), "should not send `{write}`");
            let logged = format!("⏭ serait exécutée : `{write}`");
            assert!(
                observer.logs.iter().any(|(_, m)| *m == logged),
                "should log `{logged}`: {:?}",
                observer.logs
            );
        }
    }

    #[test]
    fn read_only_remote_sends_reads_and_never_writes() {
        let mut remote = healthy_site();
        let mut read_only = ReadOnlyWp::new(&mut remote);

        let version = read_only.read("core version").unwrap();
        let written = read_only.write("core update").unwrap();

        assert_eq!(version.stdout, "6.4.0");
        assert_eq!(written, Written::Recorded);
        assert_eq!(remote.calls, ["core version"]);
    }

    #[test]
    fn dry_run_goes_through_the_live_plan_up_to_the_cache_purge() {
        let mut live = RecordingObserver::default();
        succeeded(execute(&site(true, true), &mut healthy_site(), &mut live, &AtomicBool::new(false)));
        let mut dry = RecordingObserver::default();
        succeeded(dry_run(&site(true, true), &mut healthy_site(), &mut dry, &AtomicBool::new(false)));

        let live_only = ["Détection des mises à jour échouées", "Collecte de l'état final (AFTER)"];
        let expected: Vec<&str> = STEPS.into_iter().filter(|s| !live_only.contains(s)).collect();
        assert_eq!(live.steps, STEPS);
        assert_eq!(dry.steps, expected);
        assert_eq!(step_total(Mode::Live), STEPS.len());
        assert_eq!(step_total(Mode::DryRun), expected.len());
    }

    #[test]
    fn cancelled_dry_run_stops_before_the_next_step() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut remote = healthy_site();
        remote.cancel_on = Some(("plugin is-installed updraftplus".into(), cancel.clone()));
        let mut observer = RecordingObserver::default();

        let outcome = dry_run(&site(true, true), &mut remote, &mut observer, &cancel);

        assert_eq!(cancelled_at(outcome), "Mise à jour du cœur WordPress");
        assert_eq!(observer.steps.last().unwrap(), "Sauvegarde UpdraftPlus");
    }

    #[test]
    fn failed_cache_purge_is_a_warning_of_the_run() {
        let mut remote = healthy_site().answer("rocket clean --confirm", "Error: locked", 1);
        remote.answers.get_mut("rocket clean --confirm").unwrap().pop_front();

        let (summary, warnings) = succeeded(execute(
            &site(true, true),
            &mut remote,
            &mut RecordingObserver::default(),
            &AtomicBool::new(false),
        ));

        assert_eq!(summary.cache_status, Some(ActionState::Failed));
        assert_eq!(warnings, ["Purge échouée (code 1) : Error: locked"]);
    }

    #[test]
    fn failed_core_or_translation_update_is_a_warning_of_the_run() {
        for update in ["core update", "language core update", "language plugin update --all"] {
            let mut remote = healthy_site().answer(update, "Error: no space left", 1);

            let (_, warnings) = succeeded(execute(
                &site(true, true),
                &mut remote,
                &mut RecordingObserver::default(),
                &AtomicBool::new(false),
            ));

            assert_eq!(warnings.len(), 1, "`{update}` failing is one Warning: {warnings:?}");
            assert!(warnings[0].contains("code 1"), "says how it exited: {warnings:?}");
        }
    }

    #[test]
    fn outcome_crosses_the_tauri_seam_tagged_by_kind() {
        let cancelled = Outcome::<RunSummary>::Cancelled {
            step: "Mise à jour des plugins".into(),
            summary: RunSummary::default(),
        };
        let json = serde_json::to_value(&cancelled).unwrap();
        assert_eq!(json["kind"], "cancelled");
        assert_eq!(json["step"], "Mise à jour des plugins");
        assert_eq!(json["summary"]["updates_started"], false);
        assert_eq!(
            serde_json::to_value(Outcome::went_through(1, vec![])).unwrap(),
            serde_json::json!({ "kind": "succeeded", "summary": 1 })
        );
        assert_eq!(
            serde_json::to_value(Outcome::went_through(1, vec!["w".into()])).unwrap(),
            serde_json::json!({ "kind": "warnings", "summary": 1, "warnings": ["w"] })
        );
    }

    #[test]
    fn each_outcome_has_its_notification() {
        let title = |outcome: Outcome| outcome.notification("Studio Exemple").0;
        let mut failing = healthy_site().answer("updraftplus backup", "Error: disk full", 1);
        failing.answers.get_mut("updraftplus backup").unwrap().pop_front();
        let run = |remote: &mut ScriptedWp, cancel: bool| {
            execute(&site(true, true), remote, &mut RecordingObserver::default(), &AtomicBool::new(cancel))
        };

        assert_eq!(title(run(&mut healthy_site(), false)), "WP Maint — Succès");
        assert_eq!(
            title(run(&mut healthy_site().answer("plugin is-installed wp-rocket", "", 1), false)),
            "WP Maint — Succès avec avertissements"
        );
        assert_eq!(
            title(run(&mut failing, false)),
            "WP Maint — Échec à l'étape Sauvegarde UpdraftPlus"
        );
        assert_eq!(title(run(&mut healthy_site(), true)), "WP Maint — Annulée");
    }
}
