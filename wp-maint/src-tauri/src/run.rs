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
    let mut run = Run { site, remote, observer, cancel, summary: RunSummary::default() };

    run.step("Vérification de la connexion SSH")?;
    run.connect()?;

    run.step("Vérification de WordPress et WP-CLI")?;
    run.check_wordpress()?;

    run.step("Collecte de l'état initial (BEFORE)")?;
    run.summary.wp_version_before = run.read("core version")?;
    run.summary.plugins_before_json = run.read("plugin list --format=json")?;
    run.summary.themes_before_json = run.read("theme list --format=json")?;
    let msg = format!("État BEFORE collecté — WP {}", run.summary.wp_version_before);
    run.observer.log(LogLevel::Success, &msg);

    run.step("Sauvegarde UpdraftPlus")?;
    let backup = run.optional_plugin_action(OptionalAction {
        enabled: site.backup_enabled,
        plugin: "updraftplus",
        subcommand: "updraftplus backup",
        disabled: "Sauvegarde désactivée pour ce site",
        missing: "UpdraftPlus non installé, sauvegarde ignorée",
        starting: "Lancement de la sauvegarde UpdraftPlus…",
        done: "Sauvegarde terminée avec succès",
        failed: "Sauvegarde échouée",
    });
    run.summary.backup_status = match backup {
        Ok(status) => status.into(),
        // Updating a Site without a fresh Backup risks an unrecoverable Site.
        Err(failure) => {
            run.observer.log(LogLevel::Error, &failure);
            return Err(failure);
        }
    };

    run.step("Mise à jour du cœur WordPress")?;
    run.update("Mise à jour du cœur WordPress", "core update");

    run.step("Mise à jour des plugins")?;
    run.update_plugins()?;

    for (label, subcommand) in [
        ("Mise à jour des thèmes", "theme update --all"),
        ("Mise à jour des traductions (cœur)", "language core update"),
        ("Mise à jour des traductions (plugins)", "language plugin update --all"),
        ("Mise à jour des traductions (thèmes)", "language theme update --all"),
    ] {
        run.step(label)?;
        run.update(label, subcommand);
    }

    run.step("Détection des mises à jour échouées")?;
    run.detect_failures();

    run.step("Purge du cache WP Rocket")?;
    let cache = run.optional_plugin_action(OptionalAction {
        enabled: site.cache_clear_enabled,
        plugin: "wp-rocket",
        subcommand: "rocket clean --confirm",
        disabled: "Purge du cache désactivée pour ce site",
        missing: "WP Rocket non installé, purge ignorée",
        starting: "Purge du cache WP Rocket…",
        done: "Cache purgé avec succès",
        failed: "Purge échouée",
    });
    run.summary.cache_status = match cache {
        Ok(status) => status.into(),
        Err(failure) => {
            run.observer.log(LogLevel::Warning, &failure);
            "FAILED".into()
        }
    };

    run.step("Collecte de l'état final (AFTER)")?;
    run.summary.wp_version_after = run.read("core version")?;
    run.summary.plugins_after_json = run.read("plugin list --format=json")?;
    run.summary.themes_after_json = run.read("theme list --format=json")?;
    let msg = format!("État AFTER collecté — WP {}", run.summary.wp_version_after);
    run.observer.log(LogLevel::Success, &msg);

    Ok(run.summary)
}

struct Run<'a> {
    site: &'a SiteInfo,
    remote: &'a mut dyn RemoteWp,
    observer: &'a mut dyn RunObserver,
    cancel: &'a AtomicBool,
    summary: RunSummary,
}

/// A Step that runs a plugin's command only when the Site enables it and the
/// plugin is installed. Returns `SKIPPED`, `SKIPPED (plugin manquant)` or `OK`,
/// or the failure message, which the caller logs and decides whether it is fatal.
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
    fn step(&mut self, label: &str) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.into());
        }
        self.observer.step(label);
        Ok(())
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
    fn update(&mut self, label: &str, subcommand: &str) {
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
            self.update(&format!("Plugin {}", plugin), &format!("plugin update {}", plugin));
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
}
