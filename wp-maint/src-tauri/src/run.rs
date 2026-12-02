//! The Maintenance run: the remote Steps of a maintenance, run against a
//! `RemoteWp`. The SSH adapter lives in `ssh.rs`; tests use a scripted fake.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::maintenance::LogLevel;
use crate::sites::SiteInfo;

/// What a WP-CLI subcommand printed and how it exited.
#[derive(Debug, Clone, PartialEq)]
pub struct WpOutput {
    pub stdout: String,
    pub code: i32,
}

/// The remote WordPress a Maintenance run works on.
///
/// `wp` takes a WP-CLI subcommand without the leading `wp`
/// (`"plugin list --format=json"`). The adapter owns everything around it:
/// the WordPress path, the WP-CLI binary, `--allow-root`.
pub trait RemoteWp {
    /// Open the connection and check the remote answers.
    fn connect(&mut self) -> Result<(), String>;
    fn wp(&mut self, subcommand: &str) -> Result<WpOutput, String>;
}

/// Receives the progress of a Maintenance run: one `step` per Step, and the
/// log lines inside it.
pub trait RunObserver {
    fn step(&mut self, label: &str);
    fn log(&mut self, level: LogLevel, message: &str);
}

/// What the remote Steps found and did, for the Report and the Mail draft.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RunSummary {
    pub wp_version_before: String,
    pub wp_version_after: String,
    pub backup_status: String,
    pub cache_status: String,
    pub plugin_failures: Vec<String>,
    pub theme_failures: Vec<String>,
    pub plugins_before_json: String,
    pub plugins_after_json: String,
    pub themes_before_json: String,
    pub themes_after_json: String,
}

pub const CANCELLED: &str = "Maintenance annulée par l'utilisateur.";

/// Whether a run changes the Site (`Live`) or only reads it (`DryRun`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Live,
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
/// Stops with `Err` when a fatal Step fails (connection, WP-CLI check,
/// BEFORE/AFTER state, an enabled Backup) or when `cancel` is set before a Step
/// starts or before the next plugin update.
pub fn execute(
    site: &SiteInfo,
    remote: &mut dyn RemoteWp,
    observer: &mut dyn RunObserver,
    cancel: &AtomicBool,
) -> Result<RunSummary, String> {
    run(Mode::Live, site, remote, observer, cancel)
}

/// Run the plan's Steps up to the cache purge without changing the Site: read
/// subcommands really run, write subcommands are only logged as « serait
/// exécutée ». Fails and can be cancelled like a live run.
pub fn dry_run(
    site: &SiteInfo,
    remote: &mut dyn RemoteWp,
    observer: &mut dyn RunObserver,
    cancel: &AtomicBool,
) -> Result<(), String> {
    run(Mode::DryRun, site, remote, observer, cancel).map(|_| ())
}

fn run(
    mode: Mode,
    site: &SiteInfo,
    remote: &mut dyn RemoteWp,
    observer: &mut dyn RunObserver,
    cancel: &AtomicBool,
) -> Result<RunSummary, String> {
    let mut run = Run {
        mode,
        site,
        remote,
        observer,
        cancel,
        current: PLAN[0],
        summary: RunSummary::default(),
    };
    for step in steps(mode) {
        run.step(step)?;
        run.perform(step)?;
    }
    Ok(run.summary)
}

struct Run<'a> {
    mode: Mode,
    site: &'a SiteInfo,
    remote: &'a mut dyn RemoteWp,
    observer: &'a mut dyn RunObserver,
    cancel: &'a AtomicBool,
    current: Step,
    summary: RunSummary,
}

/// A Step that runs a plugin's command only when the Site enables it and the
/// plugin is installed. Returns `SKIPPED`, `SKIPPED (plugin manquant)`,
/// `SKIPPED (dry run)` or `OK`, or the failure message, which the caller logs
/// and decides whether it is fatal.
struct OptionalAction {
    enabled: bool,
    plugin: &'static str,
    subcommand: &'static str,
    disabled: &'static str,
    missing: &'static str,
    starting: &'static str,
    done: &'static str,
    failed: &'static str,
}

impl Run<'_> {
    fn step(&mut self, step: Step) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        self.current = step;
        self.observer.step(step.label());
        Ok(())
    }

    fn perform(&mut self, step: Step) -> Result<(), String> {
        let site = self.site;
        match step {
            Step::CheckSsh => self.connect(),
            Step::CheckWordPress => self.check_wordpress(),
            Step::CollectBefore => {
                self.summary.wp_version_before = self.read("core version")?;
                self.summary.plugins_before_json = self.read("plugin list --format=json")?;
                self.summary.themes_before_json = self.read("theme list --format=json")?;
                let msg = format!("État BEFORE collecté — WP {}", self.summary.wp_version_before);
                self.observer.log(LogLevel::Success, &msg);
                Ok(())
            }
            Step::Backup => {
                let backup = self.optional_plugin_action(OptionalAction {
                    enabled: site.backup_enabled,
                    plugin: "updraftplus",
                    subcommand: "updraftplus backup",
                    disabled: "Sauvegarde désactivée pour ce site",
                    missing: "UpdraftPlus non installé, sauvegarde ignorée",
                    starting: "Lancement de la sauvegarde UpdraftPlus…",
                    done: "Sauvegarde terminée avec succès",
                    failed: "Sauvegarde échouée",
                });
                self.summary.backup_status = match backup {
                    Ok(status) => status.into(),
                    // Updating a Site without a fresh Backup risks an unrecoverable Site.
                    Err(failure) => {
                        self.observer.log(LogLevel::Error, &failure);
                        return Err(failure);
                    }
                };
                Ok(())
            }
            Step::UpdateCore => self.update(step.label(), "core update"),
            Step::UpdatePlugins => self.update_plugins(),
            Step::UpdateThemes => self.update(step.label(), "theme update --all"),
            Step::UpdateCoreTranslations => self.update(step.label(), "language core update"),
            Step::UpdatePluginTranslations => {
                self.update(step.label(), "language plugin update --all")
            }
            Step::UpdateThemeTranslations => {
                self.update(step.label(), "language theme update --all")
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
                    starting: "Purge du cache WP Rocket…",
                    done: "Cache purgé avec succès",
                    failed: "Purge échouée",
                });
                self.summary.cache_status = match cache {
                    Ok(status) => status.into(),
                    Err(failure) => {
                        self.observer.log(LogLevel::Warning, &failure);
                        "FAILED".into()
                    }
                };
                Ok(())
            }
            Step::CollectAfter => {
                self.summary.wp_version_after = self.read("core version")?;
                self.summary.plugins_after_json = self.read("plugin list --format=json")?;
                self.summary.themes_after_json = self.read("theme list --format=json")?;
                let msg = format!("État AFTER collecté — WP {}", self.summary.wp_version_after);
                self.observer.log(LogLevel::Success, &msg);
                Ok(())
            }
        }
    }

    /// Whether a write subcommand may be sent. In a Dry run it is only logged.
    fn may_write(&mut self, subcommand: &str) -> bool {
        debug_assert_eq!(self.current.access(), Access::Write, "write in a read Step");
        if self.mode == Mode::DryRun {
            let msg = format!("⏭ serait exécutée : `{}`", subcommand);
            self.observer.log(LogLevel::Info, &msg);
            return false;
        }
        true
    }


    fn connect(&mut self) -> Result<(), String> {
        let site = self.site;
        let msg = format!("Connexion à {}@{}:{}", site.user, site.host, site.port);
        self.observer.log(LogLevel::Info, &msg);
        if let Err(e) = self.remote.connect() {
            self.observer.log(LogLevel::Error, &format!("Échec de connexion SSH : {}", e));
            return Err(e);
        }
        self.observer.log(LogLevel::Success, "Connexion SSH OK");
        Ok(())
    }

    fn check_wordpress(&mut self) -> Result<(), String> {
        let out = match self.remote.wp("core version") {
            Ok(out) => out,
            Err(e) => {
                self.observer.log(LogLevel::Error, &format!("Erreur WP-CLI : {}", e));
                return Err(e);
            }
        };
        if out.code != 0 {
            let msg = format!("WP-CLI inaccessible ou WordPress absent (code {})", out.code);
            self.observer.log(LogLevel::Error, &msg);
            return Err(msg);
        }
        let version = last_line(&out.stdout, "?");
        self.observer
            .log(LogLevel::Success, &format!("WordPress détecté : version {}", version));
        Ok(())
    }

    /// A read the run cannot do without: its failure stops the run.
    fn read(&mut self, subcommand: &str) -> Result<String, String> {
        let out = self.remote.wp(subcommand)?;
        Ok(if subcommand == "core version" {
            last_line(&out.stdout, "").to_string()
        } else {
            out.stdout.trim().to_string()
        })
    }

    /// An update whose failure is logged as a warning, and the run goes on.
    fn update(&mut self, label: &str, subcommand: &str) -> Result<(), String> {
        if self.may_write(subcommand) {
            self.send_update(label, subcommand);
        }
        Ok(())
    }

    fn send_update(&mut self, label: &str, subcommand: &str) {
        match self.remote.wp(subcommand) {
            Ok(WpOutput { stdout, code: 0 }) => {
                let msg = format!("{} — {}", label, last_line(&stdout, "OK"));
                self.observer.log(LogLevel::Success, &msg);
            }
            Ok(WpOutput { stdout, code }) => {
                let msg = format!("{} — code {} : {}", label, code, last_line(&stdout, "(pas de sortie)"));
                self.observer.log(LogLevel::Warning, &msg);
            }
            Err(e) => {
                self.observer.log(LogLevel::Warning, &format!("{} — erreur : {}", label, e));
            }
        }
    }

    /// One `plugin update` per plugin, so one failing plugin does not stop
    /// the others. A cancel takes effect before the next plugin; plugins
    /// already updated stay updated.
    fn update_plugins(&mut self) -> Result<(), String> {
        let plugins = match self.remote.wp("plugin list --update=available --field=name") {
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
            if self.cancel.load(Ordering::Relaxed) {
                return Err(CANCELLED.into());
            }
            self.update(&format!("Plugin {}", plugin), &format!("plugin update {}", plugin))?;
        }
        Ok(())
    }

    fn detect_failures(&mut self) {
        if let Ok(out) = self.remote.wp("plugin list --update=available --field=name") {
            self.summary.plugin_failures = names(&out.stdout);
        }
        if let Ok(out) = self.remote.wp("theme list --update=available --field=name") {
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
            self.observer.log(LogLevel::Warning, &warning);
        }
    }

    fn optional_plugin_action(&mut self, action: OptionalAction) -> Result<&'static str, String> {
        if !action.enabled {
            self.observer.log(LogLevel::Info, action.disabled);
            return Ok("SKIPPED");
        }
        let installed = self
            .remote
            .wp(&format!("plugin is-installed {}", action.plugin))
            .map(|out| out.code == 0)
            .unwrap_or(false);
        if !installed {
            self.observer.log(LogLevel::Warning, action.missing);
            return Ok("SKIPPED (plugin manquant)");
        }
        if !self.may_write(action.subcommand) {
            return Ok("SKIPPED (dry run)");
        }
        self.observer.log(LogLevel::Info, action.starting);
        match self.remote.wp(action.subcommand) {
            Ok(WpOutput { code: 0, .. }) => {
                self.observer.log(LogLevel::Success, action.done);
                Ok("OK")
            }
            Ok(WpOutput { stdout, code }) => {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    use std::sync::Arc;

    /// A remote that answers from a script. A subcommand with several queued
    /// answers gives them in order and repeats the last one; an unscripted
    /// subcommand succeeds with no output.
    #[derive(Default)]
    struct ScriptedWp {
        connect_error: Option<String>,
        answers: HashMap<String, VecDeque<(String, i32)>>,
        calls: Vec<String>,
        /// Sets the flag once this subcommand is sent, as a user clicking
        /// Cancel while it runs.
        cancel_on: Option<(String, Arc<AtomicBool>)>,
    }

    impl ScriptedWp {
        fn answer(mut self, subcommand: &str, stdout: &str, code: i32) -> Self {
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

        fn wp(&mut self, subcommand: &str) -> Result<WpOutput, String> {
            self.calls.push(subcommand.to_string());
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
    struct RecordingObserver {
        steps: Vec<String>,
        logs: Vec<(LogLevel, String)>,
    }

    impl RunObserver for RecordingObserver {
        fn step(&mut self, label: &str) {
            self.steps.push(label.to_string());
        }
        fn log(&mut self, level: LogLevel, message: &str) {
            self.logs.push((level, message.to_string()));
        }
    }

    fn site(backup: bool, cache: bool) -> SiteInfo {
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

    const PLUGINS_BEFORE: &str = r#"[{"name":"akismet","version":"5.0"}]"#;
    const PLUGINS_AFTER: &str = r#"[{"name":"akismet","version":"5.1"}]"#;

    /// A site where every Step succeeds and one plugin gets updated.
    fn healthy_site() -> ScriptedWp {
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

        let summary = execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false))
            .expect("the run should succeed");

        assert_eq!(observer.steps, STEPS);
        assert_eq!(
            summary,
            RunSummary {
                wp_version_before: "6.4.0".into(),
                wp_version_after: "6.5.0".into(),
                backup_status: "OK".into(),
                cache_status: "OK".into(),
                plugin_failures: vec![],
                theme_failures: vec![],
                plugins_before_json: PLUGINS_BEFORE.into(),
                plugins_after_json: PLUGINS_AFTER.into(),
                themes_before_json: "[]".into(),
                themes_after_json: "[]".into(),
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
        let summary = execute(
            &site(false, false),
            &mut remote,
            &mut RecordingObserver::default(),
            &AtomicBool::new(false),
        )
        .unwrap();

        assert_eq!(summary.backup_status, "SKIPPED");
        assert_eq!(summary.cache_status, "SKIPPED");
        assert!(!remote.calls.iter().any(|c| c == "updraftplus backup"));
        assert!(!remote.calls.iter().any(|c| c == "rocket clean --confirm"));
    }

    #[test]
    fn plugin_still_outdated_after_updates_is_a_failure() {
        let mut remote = ScriptedWp::default()
            .answer("plugin list --update=available --field=name", "akismet\n", 0)
            .answer("plugin update akismet", "Error: could not update", 1);

        let summary = execute(
            &site(false, false),
            &mut remote,
            &mut RecordingObserver::default(),
            &AtomicBool::new(false),
        )
        .unwrap();

        assert_eq!(summary.plugin_failures, vec!["akismet".to_string()]);
    }

    #[test]
    fn failed_connection_fails_at_the_ssh_step() {
        let mut remote = ScriptedWp {
            connect_error: Some("Échec du handshake SSH".into()),
            ..Default::default()
        };
        let mut observer = RecordingObserver::default();

        let err = execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false))
            .unwrap_err();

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

        let err = execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false))
            .unwrap_err();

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

        let err = execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false))
            .unwrap_err();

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

        let summary = execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false))
            .expect("a missing UpdraftPlus does not stop the run");

        assert_eq!(summary.backup_status, "SKIPPED (plugin manquant)");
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

        let err = execute(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(true))
            .unwrap_err();

        assert_eq!(err, CANCELLED);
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

        let err = execute(&site(true, true), &mut remote, &mut observer, &cancel).unwrap_err();

        assert_eq!(err, CANCELLED);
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

        dry_run(&site(true, true), &mut remote, &mut observer, &AtomicBool::new(false))
            .expect("the Dry run should succeed");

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
    fn dry_run_goes_through_the_live_plan_up_to_the_cache_purge() {
        let mut live = RecordingObserver::default();
        execute(&site(true, true), &mut healthy_site(), &mut live, &AtomicBool::new(false)).unwrap();
        let mut dry = RecordingObserver::default();
        dry_run(&site(true, true), &mut healthy_site(), &mut dry, &AtomicBool::new(false)).unwrap();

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

        let err = dry_run(&site(true, true), &mut remote, &mut observer, &cancel).unwrap_err();

        assert_eq!(err, CANCELLED);
        assert_eq!(observer.steps.last().unwrap(), "Sauvegarde UpdraftPlus");
    }
}
