use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use crate::run::{
    self, ActionState, Mode, Outcome, OutcomeKind, RemoteWp, RunObserver, RunSummary,
    CANCELLED_BY_USER,
};
use crate::sites::{wp_maint_base_dir, SiteInfo};
use crate::ssh::SshWp;

// ─────────────────────────────────────────────
// Public types
// ─────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warning,
    Error,
    Success,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct LogEvent {
    pub timestamp: String,
    pub level: LogLevel,
    pub message: String,
    pub step_index: u32,
    pub step_total: u32,
}

/// What a Maintenance run that went through hands the front: its summary
/// and where its log, Report and Mail draft are.
#[derive(Debug, Serialize, Clone)]
pub struct CompletedRun {
    pub site_id: String,
    pub timestamp: String,
    pub backup_status: Option<ActionState>,
    pub cache_status: Option<ActionState>,
    pub wp_version_before: String,
    pub wp_version_after: String,
    pub plugin_failures: Vec<String>,
    pub theme_failures: Vec<String>,
    pub log_path: String,
    pub report_path: String,
    pub mail_path: String,
}

/// The last run of a Site in `run_history.json`: `{timestamp, outcome}`.
/// Entries written before the four Outcomes, `{timestamp, success}`, still
/// read: `true` as `succeeded`, `false` as `failed`.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(from = "StoredRunRecord")]
pub struct RunRecord {
    pub timestamp: String,
    pub outcome: OutcomeKind,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredRunRecord {
    Current { timestamp: String, outcome: OutcomeKind },
    Old { timestamp: String, success: bool },
}

impl From<StoredRunRecord> for RunRecord {
    fn from(stored: StoredRunRecord) -> Self {
        match stored {
            StoredRunRecord::Current { timestamp, outcome } => RunRecord { timestamp, outcome },
            StoredRunRecord::Old { timestamp, success } => RunRecord {
                timestamp,
                outcome: if success { OutcomeKind::Succeeded } else { OutcomeKind::Failed },
            },
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct ReportInfo {
    pub site_id: String,
    pub timestamp: String,
    pub html_path: String,
}

// ─────────────────────────────────────────────
// Run history persistence
// ─────────────────────────────────────────────

fn run_history_path(base_dir: &Path) -> PathBuf {
    base_dir.join("config").join("run_history.json")
}

fn save_run_record_at(
    path: &std::path::Path,
    site_id: &str,
    record: RunRecord,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Impossible de créer le dossier config : {}", e))?;
    }

    let mut history: HashMap<String, RunRecord> = if path.exists() {
        let content = fs::read_to_string(path).unwrap_or_default();
        serde_json::from_str(&content).unwrap_or_default()
    } else {
        HashMap::new()
    };

    history.insert(site_id.to_string(), record);

    let json = serde_json::to_string_pretty(&history)
        .map_err(|e| format!("Erreur de sérialisation : {}", e))?;
    fs::write(path, json)
        .map_err(|e| format!("Impossible d'écrire run_history.json : {}", e))
}

fn list_run_history_from(path: &std::path::Path) -> Result<HashMap<String, RunRecord>, String> {
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let content = fs::read_to_string(path)
        .map_err(|e| format!("Impossible de lire run_history.json : {}", e))?;
    serde_json::from_str(&content)
        .map_err(|e| format!("Impossible de parser run_history.json : {}", e))
}

/// Record how a Maintenance run of `site_id` started at `started` ended. A run
/// that could not start or whose task died (`Err`) counts as failed. Dry runs
/// are never recorded.
pub fn record_run<S>(site_id: &str, started: DateTime<Local>, outcome: &Result<Outcome<S>, String>) {
    record_run_under(&wp_maint_base_dir(), site_id, started, outcome)
}

/// A run history that cannot be written is logged as a Warning at the end of
/// the run's log.
fn record_run_under<S>(
    base_dir: &Path,
    site_id: &str,
    started: DateTime<Local>,
    outcome: &Result<Outcome<S>, String>,
) {
    let record = RunRecord {
        timestamp: run_timestamp(started),
        outcome: outcome.as_ref().map_or(OutcomeKind::Failed, Outcome::kind),
    };
    if let Err(e) = save_run_record_at(&run_history_path(base_dir), site_id, record) {
        let files = RunFiles::new(&RunFolders::under(base_dir), site_id, started);
        let line = log_line(&LogLevel::Warning, &format!("Historique non enregistré : {}", e));
        let appended = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&files.log)
            .and_then(|mut log| writeln!(log, "{}", line));
        if appended.is_err() {
            eprintln!("{}", line);
        }
    }
}

pub fn list_run_history() -> Result<HashMap<String, RunRecord>, String> {
    list_run_history_from(&run_history_path(&wp_maint_base_dir()))
}

// ─────────────────────────────────────────────
// Report listing
// ─────────────────────────────────────────────

/// Returns all HTML reports for a site, sorted newest first.
pub fn list_reports(site_id: &str) -> Result<Vec<ReportInfo>, String> {
    list_reports_in(&RunFolders::under(&wp_maint_base_dir()).reports, site_id)
}

/// The Reports of a site in `report_dir`, newest first. An interrupted Report
/// is listed like any other.
fn list_reports_in(report_dir: &Path, site_id: &str) -> Result<Vec<ReportInfo>, String> {
    if !report_dir.exists() {
        return Ok(Vec::new());
    }

    let suffix = format!("_{}_report.html", site_id);
    let mut reports: Vec<ReportInfo> = fs::read_dir(report_dir)
        .map_err(|e| format!("Impossible de lire le dossier reports : {}", e))?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !name.ends_with(&suffix) {
                return None;
            }
            // filename format: {timestamp}_{site_id}_report.html
            // timestamp part: everything before the first occurrence of "_{site_id}_report.html"
            let ts = name.strip_suffix(&suffix)?.to_string();
            Some(ReportInfo {
                site_id: site_id.to_string(),
                timestamp: ts,
                html_path: entry.path().to_string_lossy().to_string(),
            })
        })
        .collect();

    // Sort newest first (timestamp string is lexicographically sortable: YYYY-MM-DD_HH-MM-SS)
    reports.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    Ok(reports)
}

pub fn get_last_report(site_id: &str) -> Result<Option<ReportInfo>, String> {
    let mut reports = list_reports(site_id)?;
    Ok(if reports.is_empty() { None } else { Some(reports.remove(0)) })
}

// ─────────────────────────────────────────────
// Mail listing
// ─────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MailDraft {
    pub site_id: String,
    pub timestamp: String,
    pub to: String,
    pub subject: String,
    pub body: String,
    pub txt_path: String,
}

fn parse_mail_file(path: &std::path::Path, site_id: &str, timestamp: &str) -> Option<MailDraft> {
    let content = fs::read_to_string(path).ok()?;
    let mut lines = content.splitn(2, "\n\n");
    let headers = lines.next()?;
    let body = lines.next().unwrap_or("").to_string();

    let mut to = String::new();
    let mut subject = String::new();
    for line in headers.lines() {
        if let Some(v) = line.strip_prefix("To: ") {
            to = v.to_string();
        } else if let Some(v) = line.strip_prefix("Subject: ") {
            subject = v.to_string();
        }
    }

    Some(MailDraft {
        site_id: site_id.to_string(),
        timestamp: timestamp.to_string(),
        to,
        subject,
        body,
        txt_path: path.to_string_lossy().to_string(),
    })
}

/// Returns all mail drafts for a site, sorted newest first.
pub fn list_mails(site_id: &str) -> Result<Vec<MailDraft>, String> {
    list_mails_in(&RunFolders::under(&wp_maint_base_dir()).mails, site_id)
}

/// How a Mail draft file name ends, after `{timestamp}_{site_id}`.
const MAIL_DRAFT_SUFFIX: &str = "_mail.txt";
/// The suffix of Mail drafts written before, by the app and by
/// `bin/wp-maintenance.sh`: still listed.
const OLD_MAIL_DRAFT_SUFFIX: &str = "_email.txt";

fn list_mails_in(mail_dir: &Path, site_id: &str) -> Result<Vec<MailDraft>, String> {
    if !mail_dir.exists() {
        return Ok(Vec::new());
    }

    let suffixes = [MAIL_DRAFT_SUFFIX, OLD_MAIL_DRAFT_SUFFIX].map(|s| format!("_{}{}", site_id, s));
    let mut mails: Vec<MailDraft> = fs::read_dir(mail_dir)
        .map_err(|e| format!("Impossible de lire le dossier mails : {}", e))?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let ts = suffixes.iter().find_map(|suffix| name.strip_suffix(suffix.as_str()))?;
            parse_mail_file(&entry.path(), site_id, ts)
        })
        .collect();

    mails.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    Ok(mails)
}

pub fn get_last_mail(site_id: &str) -> Result<Option<MailDraft>, String> {
    let mut mails = list_mails(site_id)?;
    Ok(if mails.is_empty() { None } else { Some(mails.remove(0)) })
}

// ─────────────────────────────────────────────
// HTML report helpers
// ─────────────────────────────────────────────

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[derive(Debug, Deserialize)]
struct WpItem {
    name: Option<String>,
    title: Option<String>,
    version: Option<String>,
    status: Option<String>,
}

#[derive(Debug)]
struct WpChange {
    title: String,
    from: String,
    to: String,
    status: String,
}

fn compute_changes(before_json: &str, after_json: &str) -> Vec<WpChange> {
    let before: Vec<WpItem> = serde_json::from_str(before_json).unwrap_or_default();
    let after: Vec<WpItem> = serde_json::from_str(after_json).unwrap_or_default();

    let before_map: HashMap<String, &WpItem> = before
        .iter()
        .filter_map(|item| item.name.as_ref().map(|n| (n.clone(), item)))
        .collect();

    let mut changes = Vec::new();
    for after_item in &after {
        let name = match &after_item.name {
            Some(n) => n,
            None => continue,
        };
        let before_item = match before_map.get(name) {
            Some(b) => b,
            None => continue,
        };
        let vb = before_item.version.as_deref().unwrap_or("");
        let va = after_item.version.as_deref().unwrap_or("");
        if vb != va {
            changes.push(WpChange {
                title: after_item
                    .title
                    .clone()
                    .unwrap_or_else(|| name.clone()),
                from: vb.to_string(),
                to: va.to_string(),
                status: after_item.status.clone().unwrap_or_default(),
            });
        }
    }
    changes.sort_by(|a, b| a.title.cmp(&b.title));
    changes
}

fn render_changes_html(changes: &[WpChange]) -> String {
    if changes.is_empty() {
        return "<p class=\"muted\">Aucun changement détecté.</p>".to_string();
    }
    let mut html = String::from(
        "<table>\n<thead><tr><th>Élément</th><th>Avant</th><th>Après</th><th>Statut</th></tr></thead>\n<tbody>\n",
    );
    for c in changes {
        html.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>\n",
            html_escape(&c.title),
            html_escape(&c.from),
            html_escape(&c.to),
            html_escape(&c.status),
        ));
    }
    html.push_str("</tbody></table>");
    html
}

fn render_failures_html(failures: &[String]) -> String {
    render_list_html(failures, "Aucun échec.")
}

fn render_list_html(items: &[String], empty: &str) -> String {
    if items.is_empty() {
        return format!("<p class=\"muted\">{}</p>", html_escape(empty));
    }
    let mut html = String::from("<ul>");
    for f in items {
        html.push_str(&format!("<li>{}</li>", html_escape(f)));
    }
    html.push_str("</ul>");
    html
}

/// Where and why a Maintenance run stopped after its updates had started.
struct Interruption<'a> {
    step: &'a str,
    reason: &'a str,
}

/// The Report of a run. An `interruption` marks it "interrompu": it then
/// lists the updates done before the run stopped instead of the BEFORE/AFTER
/// comparison.
fn generate_report_html(
    site: &SiteInfo,
    timestamp_human: &str,
    summary: &RunSummary,
    interruption: Option<&Interruption>,
) -> String {
    let RunSummary {
        wp_version_before: wp_before,
        wp_version_after: wp_after,
        backup_status,
        cache_status,
        plugin_failures,
        theme_failures,
        plugins_before_json,
        plugins_after_json,
        themes_before_json,
        themes_after_json,
        ..
    } = summary;
    let plugin_changes = compute_changes(plugins_before_json, plugins_after_json);
    let theme_changes = compute_changes(themes_before_json, themes_after_json);
    let plugin_changes_html = render_changes_html(&plugin_changes);
    let theme_changes_html = render_changes_html(&theme_changes);
    let plugin_failures_html = render_failures_html(plugin_failures);
    let theme_failures_html = render_failures_html(theme_failures);

    let wp_after = if wp_after.is_empty() { "(non relevée)" } else { wp_after.as_str() };
    let (title_suffix, interruption_html, updates_html) = match interruption {
        None => (
            "",
            String::new(),
            format!(
                r#"<div class="box">
    <h2>Plugins mis à jour</h2>
    {plugin_changes_html}
  </div>
  <div class="box">
    <h2>Thèmes mis à jour</h2>
    {theme_changes_html}
  </div>"#
            ),
        ),
        Some(Interruption { step, reason }) => (
            " (interrompu)",
            format!(
                r#"<div class="box interrupted">
    <h2>Maintenance interrompue</h2>
    <p><span class="label">Étape :</span> {}</p>
    <p><span class="label">Raison :</span> {}</p>
  </div>
  "#,
                html_escape(step),
                html_escape(reason)
            ),
            format!(
                r#"<div class="box">
    <h2>Mises à jour effectuées avant l'interruption</h2>
    {}
  </div>"#,
                render_list_html(&summary.updates_done, "Aucune mise à jour terminée")
            ),
        ),
    };

    let cache_line_html = match cache_status {
        Some(cache) if !cache.is_skipped() => format!(
            r#"<p><span class="label">Purge du cache :</span> {}</p>"#,
            html_escape(cache.label())
        ),
        _ => String::new(),
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="fr">
<head>
  <meta charset="UTF-8">
  <title>Rapport de maintenance{title_suffix} - {domain}</title>
  <style>
    body {{ font-family: Arial, sans-serif; color: #222; margin: 24px; line-height: 1.5; }}
    h1, h2 {{ color: #111; }}
    .meta, .box {{ background: #f7f7f7; border: 1px solid #ddd; padding: 16px; border-radius: 8px; margin-bottom: 20px; }}
    .label {{ font-weight: bold; }}
    table {{ border-collapse: collapse; width: 100%; margin-top: 12px; }}
    th, td {{ border: 1px solid #ddd; padding: 10px; text-align: left; vertical-align: top; }}
    th {{ background: #f0f0f0; }}
    .muted {{ color: #666; font-style: italic; }}
    .interrupted {{ background: #fff4e5; border-color: #f0b46c; }}
  </style>
</head>
<body>
  <h1>Rapport de maintenance WordPress{title_suffix}</h1>
  {interruption}
  <div class="meta">
    <p><span class="label">Date :</span> {date}</p>
    <p><span class="label">Site :</span> {name}</p>
    <p><span class="label">Domaine :</span> {domain}</p>
    <p><span class="label">Client :</span> {email}</p>
  </div>
  <div class="box">
    <h2>Résumé de l'intervention</h2>
    <p><span class="label">Sauvegarde :</span> {backup}</p>
    {cache_line}
    <p><span class="label">Version WordPress :</span> {wp_before} → {wp_after}</p>
  </div>
  {updates}
  <div class="box">
    <h2>Mises à jour échouées</h2>
    <p><strong>Plugins :</strong></p>
    {plugin_failures}
    <p><strong>Thèmes :</strong></p>
    {theme_failures}
  </div>
</body>
</html>"#,
        domain = html_escape(&site.domain),
        date = html_escape(timestamp_human),
        name = html_escape(&site.name),
        email = html_escape(&site.client_email),
        backup = html_escape(action_label(*backup_status)),
        cache_line = cache_line_html,
        wp_before = html_escape(wp_before),
        wp_after = html_escape(wp_after),
        title_suffix = title_suffix,
        interruption = interruption_html,
        updates = updates_html,
        plugin_failures = plugin_failures_html,
        theme_failures = theme_failures_html,
    )
}

/// How the Report and the Mail draft show the Backup or the cache purge.
fn action_label(state: Option<ActionState>) -> &'static str {
    state.map_or("", ActionState::label)
}

fn generate_mail_draft(site: &SiteInfo, timestamp_human: &str, summary: &RunSummary) -> String {
    let RunSummary {
        wp_version_before: wp_before,
        wp_version_after: wp_after,
        backup_status,
        cache_status,
        plugin_failures,
        theme_failures,
        plugins_before_json,
        plugins_after_json,
        themes_before_json,
        themes_after_json,
        ..
    } = summary;
    let plugin_changes = compute_changes(plugins_before_json, plugins_after_json);
    let theme_changes = compute_changes(themes_before_json, themes_after_json);
    let subject = format!(
        "Rapport de maintenance WordPress - {} - {}",
        site.name, timestamp_human
    );

    let mut lines = Vec::new();
    lines.push(format!("To: {}", site.client_email));
    lines.push(format!("Subject: {}", subject));
    lines.push(String::new());
    lines.push("Bonjour,".into());
    lines.push(String::new());
    lines.push(format!(
        "La maintenance WordPress du site {} a été effectuée le {}.",
        site.domain, timestamp_human
    ));
    lines.push(String::new());
    lines.push("Résumé de l'intervention :".into());
    lines.push(format!("- Sauvegarde avant intervention : {}", action_label(*backup_status)));
    if let Some(cache) = cache_status.filter(|cache| !cache.is_skipped()) {
        lines.push(format!("- Purge du cache : {}", cache.label()));
    }
    lines.push(format!("- Version WordPress : {} -> {}", wp_before, wp_after));
    lines.push(String::new());

    if plugin_changes.is_empty() {
        lines.push("Plugins mis à jour : aucun changement détecté".into());
    } else {
        lines.push("Plugins mis à jour :".into());
        for c in &plugin_changes {
            lines.push(format!("- {} : {} -> {}", c.title, c.from, c.to));
        }
    }
    lines.push(String::new());

    if theme_changes.is_empty() {
        lines.push("Thèmes mis à jour : aucun changement détecté".into());
    } else {
        lines.push("Thèmes mis à jour :".into());
        for c in &theme_changes {
            lines.push(format!("- {} : {} -> {}", c.title, c.from, c.to));
        }
    }
    lines.push(String::new());

    if !plugin_failures.is_empty() || !theme_failures.is_empty() {
        lines.push("Mises à jour échouées (à vérifier manuellement) :".into());
        for slug in plugin_failures {
            lines.push(format!("- Plugin : {}", slug));
        }
        for slug in theme_failures {
            lines.push(format!("- Thème : {}", slug));
        }
        lines.push(String::new());
    }

    lines.push("Merci de faire une passe de contrôle en vérifiant le bon fonctionnement des formulaires et de nous signaler toute anomalie.".into());
    lines.push(String::new());
    lines.push("Cordialement,".into());

    lines.join("\n")
}

// ─────────────────────────────────────────────
// Progress: the live log in the UI and the log file
// ─────────────────────────────────────────────

/// One line of a run's log file.
fn log_line(level: &LogLevel, message: &str) -> String {
    let level = match level {
        LogLevel::Info => "INFO",
        LogLevel::Warning => "WARN",
        LogLevel::Error => "ERROR",
        LogLevel::Success => "OK",
    };
    format!("[{}] [{}] {}", Local::now().format("%Y-%m-%d %H:%M:%S"), level, message)
}

/// Sends each log line to the UI as a `LogEvent` and, for a live run, appends
/// it to the run's log file.
struct ChannelLog {
    on_event: Channel<LogEvent>,
    log_file: Option<File>,
    step: u32,
    step_total: u32,
}

impl RunObserver for ChannelLog {
    fn step(&mut self, label: &str) {
        self.step += 1;
        let message = format!("[{}/{}] {}", self.step, self.step_total, label);
        self.log(LogLevel::Info, &message);
    }

    fn log(&mut self, level: LogLevel, message: &str) {
        let ts = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        if let Some(file) = &mut self.log_file {
            let _ = writeln!(file, "{}", log_line(&level, message));
        }
        let _ = self.on_event.send(LogEvent {
            timestamp: ts,
            level,
            message: message.to_string(),
            step_index: self.step,
            step_total: self.step_total,
        });
    }
}

/// Writes the BEFORE/AFTER snapshots of a live run next to its Report as soon
/// as they are collected, so a run that stops later keeps them.
struct SnapshotWriter<'a> {
    progress: &'a mut dyn RunObserver,
    files: &'a RunFiles,
    site_id: &'a str,
}

impl RunObserver for SnapshotWriter<'_> {
    fn step(&mut self, label: &str) {
        self.progress.step(label);
    }

    fn log(&mut self, level: LogLevel, message: &str) {
        self.progress.log(level, message);
    }

    fn snapshot(&mut self, name: &str, json: &str) {
        let file = format!("{}_{}_{}.json", self.files.timestamp, self.site_id, name);
        if let Err(e) = fs::write(self.files.snapshots.join(&file), json) {
            let msg = format!("Impossible d'écrire l'instantané {} : {}", file, e);
            self.progress.log(LogLevel::Warning, &msg);
        }
    }
}

// ─────────────────────────────────────────────
// Main entry point (called from spawn_blocking)
// ─────────────────────────────────────────────

/// A Step a live run adds after the remote Steps of the plan: it writes one
/// file of the run.
#[derive(Clone, Copy, PartialEq)]
enum LocalStep {
    Report,
    MailDraft,
}

/// The one list of local Steps: what a live run does after the plan, and how
/// many Steps it adds to the total.
const LOCAL_STEPS: [LocalStep; 2] = [LocalStep::Report, LocalStep::MailDraft];

impl LocalStep {
    fn label(self) -> &'static str {
        match self {
            LocalStep::Report => "Génération du rapport HTML",
            LocalStep::MailDraft => "Génération du brouillon de mail",
        }
    }

    /// The file it writes and what goes in it.
    fn file(self, site: &SiteInfo, files: &RunFiles, summary: &RunSummary) -> (PathBuf, String) {
        match self {
            LocalStep::Report => (
                files.report.clone(),
                generate_report_html(site, &files.timestamp_human, summary, None),
            ),
            LocalStep::MailDraft => (
                files.mail.clone(),
                generate_mail_draft(site, &files.timestamp_human, summary),
            ),
        }
    }

    /// What it is called in its log lines.
    fn what(self) -> &'static str {
        match self {
            LocalStep::Report => "le rapport HTML",
            LocalStep::MailDraft => "le brouillon de mail",
        }
    }

    fn done(self) -> &'static str {
        match self {
            LocalStep::Report => "Rapport HTML généré",
            LocalStep::MailDraft => "Brouillon de mail généré",
        }
    }
}

/// Run a Dry run of `site`, streaming its log to the UI. Writes no log file,
/// Report, Mail draft or run history entry.
pub fn dry_run_sync(
    site: SiteInfo,
    on_event: Channel<LogEvent>,
    cancel_flag: Arc<AtomicBool>,
) -> Outcome {
    let mut progress = ChannelLog {
        on_event,
        log_file: None,
        step: 0,
        step_total: run::step_total(Mode::DryRun) as u32,
    };
    progress.log(
        LogLevel::Info,
        &format!("Démarrage du dry run pour {} ({})", site.name, site.id),
    );
    let mut remote = SshWp::new(site.clone());
    let outcome = run::dry_run(&site, &mut remote, &mut progress, &cancel_flag);
    if matches!(outcome, Outcome::Succeeded { .. } | Outcome::Warnings { .. }) {
        progress.log(
            LogLevel::Success,
            &format!("Dry run de {} terminé : aucune écriture envoyée.", site.name),
        );
    }
    outcome
}

/// The folders a Maintenance run writes its log, Report and Mail draft to.
pub struct RunFolders {
    pub logs: PathBuf,
    pub reports: PathBuf,
    pub mails: PathBuf,
}

impl RunFolders {
    pub fn under(base_dir: &Path) -> Self {
        RunFolders {
            logs: base_dir.join("logs"),
            reports: base_dir.join("reports"),
            mails: base_dir.join("mails"),
        }
    }

    fn create(&self) -> Result<(), String> {
        for dir in [&self.logs, &self.reports, &self.mails] {
            fs::create_dir_all(dir)
                .map_err(|e| format!("Impossible de créer le dossier : {}", e))?;
        }
        Ok(())
    }
}

/// How a Maintenance run's start time names its files and its run history
/// entry.
fn run_timestamp(started: DateTime<Local>) -> String {
    started.format("%Y-%m-%d_%H-%M-%S").to_string()
}

/// The files of one Maintenance run, named after its start time.
pub struct RunFiles {
    timestamp: String,
    timestamp_human: String,
    log: PathBuf,
    report: PathBuf,
    mail: PathBuf,
    /// Where the BEFORE/AFTER snapshots go, next to the Report.
    snapshots: PathBuf,
}

impl RunFiles {
    pub fn new(folders: &RunFolders, site_id: &str, started: DateTime<Local>) -> Self {
        let timestamp = run_timestamp(started);
        RunFiles {
            timestamp_human: started.format("%d/%m/%Y %H:%M").to_string(),
            log: folders.logs.join(format!("{}_{}.log", timestamp, site_id)),
            report: folders.reports.join(format!("{}_{}_report.html", timestamp, site_id)),
            mail: folders.mails.join(format!("{}_{}{}", timestamp, site_id, MAIL_DRAFT_SUFFIX)),
            snapshots: folders.reports.clone(),
            timestamp,
        }
    }
}

/// Run a Maintenance run of `site` started at `started`: the remote Steps,
/// then the Report and the Mail draft. `Err` only when the run cannot start
/// (folders, log file).
pub fn run_maintenance_sync(
    site: SiteInfo,
    started: DateTime<Local>,
    on_event: Channel<LogEvent>,
    cancel_flag: Arc<AtomicBool>,
) -> Result<Outcome<CompletedRun>, String> {
    let folders = RunFolders::under(&wp_maint_base_dir());
    folders.create()?;
    let files = RunFiles::new(&folders, &site.id, started);
    let log_file = File::create(&files.log)
        .map_err(|e| format!("Impossible de créer le fichier de log : {}", e))?;

    let mut progress = ChannelLog {
        on_event,
        log_file: Some(log_file),
        step: 0,
        step_total: (run::step_total(Mode::Live) + LOCAL_STEPS.len()) as u32,
    };
    let mut remote = SshWp::new(site.clone());
    Ok(maintain(&site, &mut remote, &mut progress, &cancel_flag, &files))
}

/// Once the updates have started the Site has changed: a run that stops
/// still leaves a Report, marked "interrompu", of what was done. No Mail
/// draft goes with it.
fn write_interrupted_report(
    site: &SiteInfo,
    progress: &mut dyn RunObserver,
    files: &RunFiles,
    summary: &RunSummary,
    interruption: &Interruption,
) {
    if !summary.updates_started {
        return;
    }
    let html = generate_report_html(site, &files.timestamp_human, summary, Some(interruption));
    match fs::write(&files.report, html) {
        Ok(()) => progress.log(
            LogLevel::Warning,
            &format!("Rapport interrompu généré : {}", files.report.display()),
        ),
        Err(e) => progress.log(
            LogLevel::Error,
            &format!("Impossible d'écrire le rapport interrompu : {}", e),
        ),
    }
}

/// The Maintenance run itself, writing the snapshots, the Report and the
/// Mail draft to `files`.
fn maintain(
    site: &SiteInfo,
    remote: &mut dyn RemoteWp,
    progress: &mut dyn RunObserver,
    cancel_flag: &AtomicBool,
    files: &RunFiles,
) -> Outcome<CompletedRun> {
    progress.log(
        LogLevel::Info,
        &format!("Démarrage de la maintenance pour {} ({})", site.name, site.id),
    );

    let mut observer = SnapshotWriter { progress, files, site_id: &site.id };
    let outcome = run::execute(site, remote, &mut observer, cancel_flag);
    let progress = observer.progress;
    let (summary, warnings) = match outcome {
        Outcome::Succeeded { summary } => (summary, Vec::new()),
        Outcome::Warnings { summary, warnings } => (summary, warnings),
        Outcome::Failed { step, reason, summary } => {
            let interruption = Interruption { step: &step, reason: &reason };
            write_interrupted_report(site, progress, files, &summary, &interruption);
            return Outcome::Failed { step, reason, summary };
        }
        Outcome::Cancelled { step, summary } => {
            let interruption = Interruption { step: &step, reason: CANCELLED_BY_USER };
            write_interrupted_report(site, progress, files, &summary, &interruption);
            return Outcome::Cancelled { step, summary };
        }
    };

    // The local Steps end the run like the remote ones: cancelled before they
    // start, failed when their file cannot be written. Either way a Report
    // already written is replaced by an interrupted one.
    for local in LOCAL_STEPS {
        let step = local.label();
        if cancel_flag.load(Ordering::Relaxed) {
            let interruption = Interruption { step, reason: CANCELLED_BY_USER };
            write_interrupted_report(site, progress, files, &summary, &interruption);
            return Outcome::Cancelled { step: step.into(), summary };
        }
        progress.step(step);
        let (path, content) = local.file(site, files, &summary);
        if let Err(e) = fs::write(&path, content) {
            let reason = format!("Impossible d'écrire {} : {}", local.what(), e);
            progress.log(LogLevel::Error, &reason);
            let interruption = Interruption { step, reason: &reason };
            write_interrupted_report(site, progress, files, &summary, &interruption);
            return Outcome::Failed { step: step.into(), reason, summary };
        }
        progress.log(LogLevel::Success, &format!("{} : {}", local.done(), path.display()));
    }

    let outcome = Outcome::went_through(
        CompletedRun {
            site_id: site.id.clone(),
            timestamp: files.timestamp.clone(),
            backup_status: summary.backup_status,
            cache_status: summary.cache_status,
            wp_version_before: summary.wp_version_before,
            wp_version_after: summary.wp_version_after,
            plugin_failures: summary.plugin_failures,
            theme_failures: summary.theme_failures,
            log_path: files.log.to_string_lossy().to_string(),
            report_path: files.report.to_string_lossy().to_string(),
            mail_path: files.mail.to_string_lossy().to_string(),
        },
        warnings,
    );
    let ending = match &outcome {
        Outcome::Warnings { warnings, .. } => {
            format!("terminée avec {} avertissement(s).", warnings.len())
        }
        _ => "terminée avec succès !".to_string(),
    };
    progress.log(LogLevel::Success, &format!("Maintenance de {} {}", site.name, ending));
    outcome
}

// ─────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::fake::{healthy_site, site, RecordingObserver, ScriptedWp};
    use chrono::TimeZone;

    /// A fresh base folder for one test's run files.
    fn folders(test: &str) -> RunFolders {
        let base = std::env::temp_dir()
            .join(format!("wp-maint-run-{}-{}", test, std::process::id()));
        fs::remove_dir_all(&base).ok();
        let folders = RunFolders::under(&base);
        folders.create().unwrap();
        folders
    }

    /// Run a Maintenance run of the test Site against `remote`, writing to
    /// `folders`.
    fn maintain_in(
        folders: &RunFolders,
        remote: &mut ScriptedWp,
        cancel: &AtomicBool,
    ) -> Outcome<CompletedRun> {
        let started = Local.with_ymd_and_hms(2026, 12, 2, 10, 0, 0).unwrap();
        let site = site(true, true);
        let files = RunFiles::new(folders, &site.id, started);
        maintain(&site, remote, &mut RecordingObserver::default(), cancel, &files)
    }

    /// The one Report of the test Site in `folders`, as its HTML.
    fn only_report(folders: &RunFolders) -> String {
        let reports = list_reports_in(&folders.reports, "client-a").unwrap();
        assert_eq!(reports.len(), 1, "one Report expected: {reports:?}");
        fs::read_to_string(&reports[0].html_path).unwrap()
    }

    fn no_mail_draft(folders: &RunFolders) -> bool {
        list_mails_in(&folders.mails, "client-a").unwrap().is_empty()
    }

    #[test]
    fn failure_after_the_core_update_leaves_an_interrupted_report_and_no_mail_draft() {
        let folders = folders("failure-after-core");
        let mut remote = healthy_site().answer("core update", "Success: WordPress updated.", 0);
        remote.lose_connection_after = Some("core update".into());

        let outcome = maintain_in(&folders, &mut remote, &AtomicBool::new(false));

        assert!(matches!(outcome, Outcome::Failed { .. }), "{outcome:?}");
        let html = only_report(&folders);
        assert!(html.contains("interrompu"), "marked interrupted: {html}");
        assert!(html.contains("Mise à jour du cœur WordPress"), "lists the core update: {html}");
        assert!(no_mail_draft(&folders));
    }

    #[test]
    fn html_escape_ampersand() {
        assert_eq!(html_escape("a & b"), "a &amp; b");
    }

    #[test]
    fn html_escape_lt_gt() {
        assert_eq!(html_escape("<b>"), "&lt;b&gt;");
    }

    #[test]
    fn compute_changes_detects_version_bump() {
        let before = r#"[{"name":"woo","title":"WooCommerce","version":"7.0.0","status":"active"}]"#;
        let after = r#"[{"name":"woo","title":"WooCommerce","version":"7.1.0","status":"active"}]"#;
        let changes = compute_changes(before, after);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].from, "7.0.0");
        assert_eq!(changes[0].to, "7.1.0");
    }

    #[test]
    fn compute_changes_no_change() {
        let json = r#"[{"name":"woo","title":"WooCommerce","version":"7.0.0","status":"active"}]"#;
        let changes = compute_changes(json, json);
        assert!(changes.is_empty());
    }

    #[test]
    fn compute_changes_invalid_json() {
        let changes = compute_changes("not json", "also not json");
        assert!(changes.is_empty());
    }

    #[test]
    fn render_changes_html_empty() {
        let html = render_changes_html(&[]);
        assert!(html.contains("Aucun changement"));
    }

    #[test]
    fn render_failures_html_empty() {
        let html = render_failures_html(&[]);
        assert!(html.contains("Aucun échec"));
    }

    #[test]
    fn render_failures_html_escapes() {
        let html = render_failures_html(&["plugin-<xss>".to_string()]);
        assert!(html.contains("&lt;xss&gt;"));
        assert!(!html.contains("<xss>"));
    }

    #[test]
    fn cancel_during_plugin_updates_leaves_an_interrupted_report_and_no_mail_draft() {
        let folders = folders("cancel-in-plugins");
        let cancel = Arc::new(AtomicBool::new(false));
        let mut remote = healthy_site()
            .answer("plugin update jetpack", "Success: Updated 1 of 1 plugins.", 0);
        // Three plugins to update instead of healthy_site's one.
        remote.answers.insert(
            "plugin list --update=available --field=name".into(),
            ["akismet\njetpack\nwoocommerce\n".to_string()].map(|o| (o, 0)).into(),
        );
        remote.cancel_on = Some(("plugin update jetpack".into(), cancel.clone()));

        let outcome = maintain_in(&folders, &mut remote, &cancel);

        assert!(matches!(outcome, Outcome::Cancelled { .. }), "{outcome:?}");
        let html = only_report(&folders);
        assert!(html.contains("interrompu"), "marked interrupted: {html}");
        assert!(html.contains("Mise à jour du cœur WordPress"), "lists the core update: {html}");
        assert!(html.contains("Plugin akismet"), "lists the first plugin: {html}");
        assert!(html.contains("Plugin jetpack"), "lists the plugin being updated: {html}");
        assert!(!html.contains("woocommerce"), "not the plugin never updated: {html}");
        assert!(no_mail_draft(&folders));
    }

    #[test]
    fn failed_backup_leaves_no_report_and_no_mail_draft() {
        let folders = folders("failed-backup");
        let mut remote = healthy_site().answer("updraftplus backup", "Error: disk full", 1);
        // healthy_site already queued a successful backup: drop it.
        remote.answers.get_mut("updraftplus backup").unwrap().pop_front();

        let outcome = maintain_in(&folders, &mut remote, &AtomicBool::new(false));

        assert!(matches!(outcome, Outcome::Failed { .. }), "{outcome:?}");
        assert!(list_reports_in(&folders.reports, "client-a").unwrap().is_empty());
        assert!(no_mail_draft(&folders));
    }

    #[test]
    fn succeeded_run_leaves_a_full_report_and_a_mail_draft() {
        let folders = folders("succeeded");

        let outcome = maintain_in(&folders, &mut healthy_site(), &AtomicBool::new(false));

        assert!(matches!(outcome, Outcome::Succeeded { .. }), "{outcome:?}");
        let html = only_report(&folders);
        assert!(!html.contains("interrompu"), "a full Report: {html}");
        assert!(html.contains("akismet"), "compares BEFORE and AFTER: {html}");
        assert_eq!(list_mails_in(&folders.mails, "client-a").unwrap().len(), 1);
    }

    #[test]
    fn failed_run_keeps_the_before_snapshots() {
        let folders = folders("before-snapshots");
        let mut remote = healthy_site().answer("updraftplus backup", "Error: disk full", 1);
        remote.answers.get_mut("updraftplus backup").unwrap().pop_front();

        maintain_in(&folders, &mut remote, &AtomicBool::new(false));

        let plugins = folders.reports.join("2026-12-02_10-00-00_client-a_plugins_before.json");
        assert_eq!(fs::read_to_string(plugins).unwrap(), crate::run::fake::PLUGINS_BEFORE);
        assert!(folders.reports.join("2026-12-02_10-00-00_client-a_themes_before.json").exists());
    }

    #[test]
    fn cancel_after_the_report_marks_it_interrupted_and_leaves_no_mail_draft() {
        let folders = folders("cancel-after-report");
        let cancel = Arc::new(AtomicBool::new(false));
        let started = Local.with_ymd_and_hms(2026, 12, 2, 10, 0, 0).unwrap();
        let site = site(true, true);
        let files = RunFiles::new(&folders, &site.id, started);
        let mut observer = RecordingObserver {
            cancel_on_step: Some((LocalStep::Report.label().into(), cancel.clone())),
            ..Default::default()
        };

        let outcome = maintain(&site, &mut healthy_site(), &mut observer, &cancel, &files);

        assert!(matches!(outcome, Outcome::Cancelled { .. }), "{outcome:?}");
        assert!(only_report(&folders).contains("interrompu"));
        assert!(no_mail_draft(&folders));
    }

    #[test]
    fn mail_draft_that_cannot_be_written_marks_the_report_interrupted() {
        let folders = folders("mail-draft-fails");
        fs::remove_dir_all(&folders.mails).unwrap();
        fs::write(&folders.mails, "not a folder").unwrap();

        let outcome = maintain_in(&folders, &mut healthy_site(), &AtomicBool::new(false));

        assert!(matches!(outcome, Outcome::Failed { .. }), "{outcome:?}");
        assert!(only_report(&folders).contains("interrompu"));
    }

    fn history_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "wp-maint-hist-{}-{}",
            name,
            std::process::id()
        ));
        std::fs::remove_dir_all(&dir).ok();
        dir
    }

    fn started() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 4, 15, 10, 0, 0).unwrap()
    }

    #[test]
    fn each_outcome_is_recorded_with_its_value_and_the_run_start() {
        let dir = history_dir("outcomes");
        let summary = RunSummary::default();
        let runs: Vec<(&str, Result<Outcome, String>, &str)> = vec![
            ("ok", Ok(Outcome::went_through(summary.clone(), vec![])), "succeeded"),
            ("warn", Ok(Outcome::went_through(summary.clone(), vec!["w".into()])), "warnings"),
            (
                "fail",
                Ok(Outcome::Failed { step: "Backup".into(), reason: "r".into(), summary }),
                "failed",
            ),
            ("cancel", Ok(Outcome::Cancelled { step: "Backup".into(), summary: RunSummary::default() }), "cancelled"),
            ("nostart", Err("Impossible de créer le dossier".into()), "failed"),
            ("task-died", Err("Tâche interrompue".into()), "failed"),
        ];

        for (site, outcome, _) in &runs {
            record_run_under(&dir, site, started(), outcome);
        }

        let file: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(run_history_path(&dir)).unwrap()).unwrap();
        for (site, _, expected) in &runs {
            assert_eq!(
                file[site],
                serde_json::json!({"timestamp": "2026-04-15_10-00-00", "outcome": expected}),
                "{}",
                site
            );
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn history_timestamp_is_the_one_naming_the_run_files() {
        let folders = folders("history-timestamp");
        let started = Local.with_ymd_and_hms(2026, 12, 2, 10, 0, 0).unwrap();
        let base = folders.logs.parent().unwrap().to_path_buf();

        let outcome = maintain_in(&folders, &mut healthy_site(), &AtomicBool::new(false));
        record_run_under(&base, "client-a", started, &Ok(outcome));

        let report = &list_reports_in(&folders.reports, "client-a").unwrap()[0];
        let history = list_run_history_from(&run_history_path(&base)).unwrap();
        assert_eq!(history["client-a"].timestamp, report.timestamp);
    }

    #[test]
    fn history_that_cannot_be_written_is_a_warning_in_the_run_log() {
        let dir = history_dir("unwritable");
        let folders = RunFolders::under(&dir);
        folders.create().unwrap();
        // A folder where the run history file should be.
        fs::create_dir_all(run_history_path(&dir)).unwrap();

        record_run_under(&dir, "client-a", started(), &Err::<Outcome, _>("x".into()));

        let log = folders.logs.join("2026-04-15_10-00-00_client-a.log");
        let log = fs::read_to_string(log).unwrap();
        assert!(log.contains("[WARN] Historique non enregistré"), "{log}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn mail_drafts_under_the_old_and_the_new_name_are_both_listed() {
        let folders = folders("mail-names");
        let draft = "To: contact@example.com\nSubject: Rapport\n\nBonjour,";
        fs::write(folders.mails.join("2026-04-15_10-00-00_client-a_email.txt"), draft).unwrap();
        fs::write(folders.mails.join("2026-04-16_10-00-00_client-a_mail.txt"), draft).unwrap();

        let mails = list_mails_in(&folders.mails, "client-a").unwrap();

        let timestamps: Vec<&str> = mails.iter().map(|m| m.timestamp.as_str()).collect();
        assert_eq!(timestamps, ["2026-04-16_10-00-00", "2026-04-15_10-00-00"]);
    }

    #[test]
    fn old_success_format_is_read_as_succeeded_or_failed() {
        let dir = history_dir("old-format");
        let path = run_history_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{
  "ok": {"timestamp": "2026-04-15_10-00-00", "success": true},
  "ko": {"timestamp": "2026-04-16_10-00-00", "success": false}
}"#,
        )
        .unwrap();

        let history = list_run_history_from(&path).expect("old file should load");
        assert_eq!(
            history["ok"],
            RunRecord { timestamp: "2026-04-15_10-00-00".into(), outcome: OutcomeKind::Succeeded }
        );
        assert_eq!(
            history["ko"],
            RunRecord { timestamp: "2026-04-16_10-00-00".into(), outcome: OutcomeKind::Failed }
        );

        // Recording another Site keeps the old entries.
        let cancelled = Outcome::<RunSummary>::Cancelled { step: "Backup".into(), summary: RunSummary::default() };
        record_run_under(&dir, "new", started(), &Ok(cancelled));
        let history = list_run_history_from(&path).unwrap();
        assert_eq!(history["ko"].outcome, OutcomeKind::Failed);
        assert_eq!(history["new"].outcome, OutcomeKind::Cancelled);
        std::fs::remove_dir_all(dir).ok();
    }
}
