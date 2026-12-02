use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::Local;
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use crate::sites::{wp_maint_base_dir, SiteInfo};
use crate::ssh::{build_wp_cmd, connect, exec_remote};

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

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct MaintenanceResult {
    pub site_id: String,
    pub timestamp: String,
    pub success: bool,
    pub backup_status: String,
    pub cache_status: String,
    pub wp_version_before: String,
    pub wp_version_after: String,
    pub plugin_failures: Vec<String>,
    pub theme_failures: Vec<String>,
    pub log_path: String,
    pub report_path: String,
    pub mail_path: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RunRecord {
    pub timestamp: String,
    pub success: bool,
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

fn run_history_path() -> PathBuf {
    wp_maint_base_dir().join("config").join("run_history.json")
}

fn save_run_record_at(
    path: &std::path::Path,
    site_id: &str,
    result: &MaintenanceResult,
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

    history.insert(
        site_id.to_string(),
        RunRecord {
            timestamp: result.timestamp.clone(),
            success: result.success,
        },
    );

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

pub fn save_run_record(site_id: &str, result: &MaintenanceResult) -> Result<(), String> {
    save_run_record_at(&run_history_path(), site_id, result)
}

pub fn list_run_history() -> Result<HashMap<String, RunRecord>, String> {
    list_run_history_from(&run_history_path())
}

// ─────────────────────────────────────────────
// Report listing
// ─────────────────────────────────────────────

/// Returns all HTML reports for a site, sorted newest first.
pub fn list_reports(site_id: &str) -> Result<Vec<ReportInfo>, String> {
    let report_dir = wp_maint_base_dir().join("reports");
    if !report_dir.exists() {
        return Ok(Vec::new());
    }

    let suffix = format!("_{}_report.html", site_id);
    let mut reports: Vec<ReportInfo> = fs::read_dir(&report_dir)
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
    let mail_dir = wp_maint_base_dir().join("mails");
    if !mail_dir.exists() {
        return Ok(Vec::new());
    }

    let suffix = format!("_{}_email.txt", site_id);
    let mut mails: Vec<MailDraft> = fs::read_dir(&mail_dir)
        .map_err(|e| format!("Impossible de lire le dossier mails : {}", e))?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !name.ends_with(&suffix) {
                return None;
            }
            let ts = name.strip_suffix(&suffix)?.to_string();
            parse_mail_file(&entry.path(), site_id, &ts)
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
    if failures.is_empty() {
        return "<p class=\"muted\">Aucun échec.</p>".to_string();
    }
    let mut html = String::from("<ul>");
    for f in failures {
        html.push_str(&format!("<li>{}</li>", html_escape(f)));
    }
    html.push_str("</ul>");
    html
}

fn generate_report_html(
    site: &SiteInfo,
    timestamp_human: &str,
    wp_before: &str,
    wp_after: &str,
    backup_status: &str,
    cache_status: &str,
    plugins_before_json: &str,
    plugins_after_json: &str,
    themes_before_json: &str,
    themes_after_json: &str,
    plugin_failures: &[String],
    theme_failures: &[String],
) -> String {
    let plugin_changes = compute_changes(plugins_before_json, plugins_after_json);
    let theme_changes = compute_changes(themes_before_json, themes_after_json);
    let plugin_changes_html = render_changes_html(&plugin_changes);
    let theme_changes_html = render_changes_html(&theme_changes);
    let plugin_failures_html = render_failures_html(plugin_failures);
    let theme_failures_html = render_failures_html(theme_failures);

    let cache_line_html = if !cache_status.starts_with("SKIPPED") {
        format!(
            r#"<p><span class="label">Purge du cache :</span> {}</p>"#,
            html_escape(cache_status)
        )
    } else {
        String::new()
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="fr">
<head>
  <meta charset="UTF-8">
  <title>Rapport de maintenance - {domain}</title>
  <style>
    body {{ font-family: Arial, sans-serif; color: #222; margin: 24px; line-height: 1.5; }}
    h1, h2 {{ color: #111; }}
    .meta, .box {{ background: #f7f7f7; border: 1px solid #ddd; padding: 16px; border-radius: 8px; margin-bottom: 20px; }}
    .label {{ font-weight: bold; }}
    table {{ border-collapse: collapse; width: 100%; margin-top: 12px; }}
    th, td {{ border: 1px solid #ddd; padding: 10px; text-align: left; vertical-align: top; }}
    th {{ background: #f0f0f0; }}
    .muted {{ color: #666; font-style: italic; }}
  </style>
</head>
<body>
  <h1>Rapport de maintenance WordPress</h1>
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
  <div class="box">
    <h2>Plugins mis à jour</h2>
    {plugin_changes}
  </div>
  <div class="box">
    <h2>Thèmes mis à jour</h2>
    {theme_changes}
  </div>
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
        backup = html_escape(backup_status),
        cache_line = cache_line_html,
        wp_before = html_escape(wp_before),
        wp_after = html_escape(wp_after),
        plugin_changes = plugin_changes_html,
        theme_changes = theme_changes_html,
        plugin_failures = plugin_failures_html,
        theme_failures = theme_failures_html,
    )
}

fn generate_email_text(
    site: &SiteInfo,
    timestamp_human: &str,
    wp_before: &str,
    wp_after: &str,
    backup_status: &str,
    cache_status: &str,
    plugins_before_json: &str,
    plugins_after_json: &str,
    themes_before_json: &str,
    themes_after_json: &str,
    plugin_failures: &[String],
    theme_failures: &[String],
) -> String {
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
    lines.push(format!("- Sauvegarde avant intervention : {}", backup_status));
    if cache_status != "SKIPPED" && !cache_status.starts_with("SKIPPED") {
        lines.push(format!("- Purge du cache : {}", cache_status));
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
// Maintenance context
// ─────────────────────────────────────────────

struct Context {
    site: SiteInfo,
    on_event: Channel<LogEvent>,
    cancel_flag: Arc<AtomicBool>,
    log_file: File,
    step: u32,
    step_total: u32,
    timestamp_human: String,
    base_dir: PathBuf,
    // Accumulated state
    wp_version_before: String,
    wp_version_after: String,
    backup_status: String,
    cache_status: String,
    plugin_failures: Vec<String>,
    theme_failures: Vec<String>,
    plugins_before_json: String,
    plugins_after_json: String,
    themes_before_json: String,
    themes_after_json: String,
}

impl Context {
    fn log(&mut self, level: LogLevel, message: &str) {
        let ts = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let event = LogEvent {
            timestamp: ts.clone(),
            level: level.clone(),
            message: message.to_string(),
            step_index: self.step,
            step_total: self.step_total,
        };
        let _ = self.on_event.send(event);

        let level_str = match &level {
            LogLevel::Info => "INFO",
            LogLevel::Warning => "WARN",
            LogLevel::Error => "ERROR",
            LogLevel::Success => "OK",
        };
        let _ = writeln!(self.log_file, "[{}] [{}] {}", ts, level_str, message);
    }

    fn check_cancel(&self) -> Result<(), String> {
        if self.cancel_flag.load(Ordering::Relaxed) {
            Err("Maintenance annulée par l'utilisateur.".into())
        } else {
            Ok(())
        }
    }

    fn advance_step(&mut self, label: &str) -> Result<(), String> {
        self.step += 1;
        self.check_cancel()?;
        self.log(LogLevel::Info, &format!("[{}/{}] {}", self.step, self.step_total, label));
        Ok(())
    }
}

// ─────────────────────────────────────────────
// Main entry point (called from spawn_blocking)
// ─────────────────────────────────────────────

pub fn run_maintenance_sync(
    site: SiteInfo,
    on_event: Channel<LogEvent>,
    cancel_flag: Arc<AtomicBool>,
) -> Result<MaintenanceResult, String> {
    let base_dir = wp_maint_base_dir();
    let log_dir = base_dir.join("logs");
    let report_dir = base_dir.join("reports");
    let mail_dir = base_dir.join("mails");

    for dir in &[&log_dir, &report_dir, &mail_dir] {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Impossible de créer le dossier : {}", e))?;
    }

    let timestamp = Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    let timestamp_human = Local::now().format("%d/%m/%Y %H:%M").to_string();

    let log_path = log_dir.join(format!("{}_{}.log", timestamp, site.id));
    let report_path = report_dir.join(format!("{}_{}_report.html", timestamp, site.id));
    let mail_path = mail_dir.join(format!("{}_{}_email.txt", timestamp, site.id));

    let log_file = File::create(&log_path)
        .map_err(|e| format!("Impossible de créer le fichier de log : {}", e))?;

    let mut ctx = Context {
        site,
        on_event,
        cancel_flag,
        log_file,
        step: 0,
        step_total: 15,
        timestamp_human,
        base_dir,
        wp_version_before: String::new(),
        wp_version_after: String::new(),
        backup_status: "UNKNOWN".into(),
        cache_status: "UNKNOWN".into(),
        plugin_failures: Vec::new(),
        theme_failures: Vec::new(),
        plugins_before_json: String::new(),
        plugins_after_json: String::new(),
        themes_before_json: String::new(),
        themes_after_json: String::new(),
    };

    ctx.log(
        LogLevel::Info,
        &format!(
            "Démarrage de la maintenance pour {} ({})",
            ctx.site.name, ctx.site.id
        ),
    );

    // ── Step 1: SSH connectivity ──────────────────────────
    ctx.advance_step("Vérification de la connexion SSH")?;
    ctx.log(
        LogLevel::Info,
        &format!("Connexion à {}@{}:{}", ctx.site.user, ctx.site.host, ctx.site.port),
    );

    let sess = connect(&ctx.site).map_err(|e| {
        ctx.log(LogLevel::Error, &format!("Échec de connexion SSH : {}", e));
        e
    })?;

    let (probe_out, _) = exec_remote(&sess, "echo CONNECTED").map_err(|e| {
        ctx.log(LogLevel::Error, &format!("Échec du test SSH : {}", e));
        e
    })?;
    if !probe_out.trim().ends_with("CONNECTED") {
        let msg = format!("Réponse SSH inattendue : {:?}", probe_out.trim());
        ctx.log(LogLevel::Error, &msg);
        return Err(msg);
    }
    ctx.log(LogLevel::Success, "Connexion SSH OK");

    // ── Step 2: Check WP + WP-CLI ────────────────────────
    ctx.advance_step("Vérification de WordPress et WP-CLI")?;
    let wp_check_cmd = build_wp_cmd(&ctx.site, "core version");
    let (wp_out, status) = exec_remote(&sess, &wp_check_cmd).map_err(|e| {
        ctx.log(LogLevel::Error, &format!("Erreur WP-CLI : {}", e));
        e
    })?;
    if status != 0 {
        let msg = format!(
            "WP-CLI inaccessible ou WordPress absent (code {})",
            status
        );
        ctx.log(LogLevel::Error, &msg);
        return Err(msg);
    }
    let wp_detected = wp_out.trim().lines().last().unwrap_or("?").to_string();
    ctx.log(LogLevel::Success, &format!("WordPress détecté : version {}", wp_detected));

    // ── Step 3: Collect BEFORE state ─────────────────────
    ctx.advance_step("Collecte de l'état initial (BEFORE)")?;
    {
        let cmd = build_wp_cmd(&ctx.site, "core version");
        let (out, _) = exec_remote(&sess, &cmd)?;
        ctx.wp_version_before = out.trim().lines().last().unwrap_or("").to_string();
    }
    {
        let cmd = build_wp_cmd(&ctx.site, "plugin list --format=json");
        let (out, _) = exec_remote(&sess, &cmd)?;
        ctx.plugins_before_json = out.trim().to_string();
        let plugins_before_path = ctx
            .base_dir
            .join("reports")
            .join(format!("{}_{}_plugins_before.json", timestamp, ctx.site.id));
        fs::write(&plugins_before_path, &ctx.plugins_before_json).ok();
    }
    {
        let cmd = build_wp_cmd(&ctx.site, "theme list --format=json");
        let (out, _) = exec_remote(&sess, &cmd)?;
        ctx.themes_before_json = out.trim().to_string();
        let themes_before_path = ctx
            .base_dir
            .join("reports")
            .join(format!("{}_{}_themes_before.json", timestamp, ctx.site.id));
        fs::write(&themes_before_path, &ctx.themes_before_json).ok();
    }
    ctx.log(
        LogLevel::Success,
        &format!("État BEFORE collecté — WP {}", ctx.wp_version_before),
    );

    // ── Step 4: Backup ───────────────────────────────────
    ctx.advance_step("Sauvegarde UpdraftPlus")?;
    if !ctx.site.backup_enabled {
        ctx.backup_status = "SKIPPED".into();
        ctx.log(LogLevel::Info, "Sauvegarde désactivée pour ce site");
    } else {
        let check_cmd = build_wp_cmd(&ctx.site, "plugin is-installed updraftplus");
        let (_, status) = exec_remote(&sess, &check_cmd).unwrap_or(("".into(), 1));
        if status != 0 {
            ctx.backup_status = "SKIPPED (plugin manquant)".into();
            ctx.log(LogLevel::Warning, "UpdraftPlus non installé, sauvegarde ignorée");
        } else {
            ctx.log(LogLevel::Info, "Lancement de la sauvegarde UpdraftPlus…");
            let backup_cmd = build_wp_cmd(&ctx.site, "updraftplus backup");
            match exec_remote(&sess, &backup_cmd) {
                Ok((_, 0)) => {
                    ctx.backup_status = "OK".into();
                    ctx.log(LogLevel::Success, "Sauvegarde terminée avec succès");
                }
                Ok((out, code)) => {
                    ctx.backup_status = "FAILED".into();
                    ctx.log(
                        LogLevel::Warning,
                        &format!("Sauvegarde échouée (code {}) : {}", code, out.trim()),
                    );
                }
                Err(e) => {
                    ctx.backup_status = "FAILED".into();
                    ctx.log(LogLevel::Warning, &format!("Sauvegarde échouée : {}", e));
                }
            }
        }
    }

    // ── Step 5: Core update ───────────────────────────────
    {
        ctx.advance_step("Mise à jour du cœur WordPress")?;
        let cmd = build_wp_cmd(&ctx.site, "core update");
        match exec_remote(&sess, &cmd) {
            Ok((out, 0)) => {
                let last_line = out.trim().lines().last().unwrap_or("OK");
                ctx.log(LogLevel::Success, &format!("Mise à jour du cœur WordPress — {}", last_line));
            }
            Ok((out, code)) => {
                let last_line = out.trim().lines().last().unwrap_or("(pas de sortie)");
                ctx.log(LogLevel::Warning, &format!("Mise à jour du cœur WordPress — code {} : {}", code, last_line));
            }
            Err(e) => {
                ctx.log(LogLevel::Warning, &format!("Mise à jour du cœur WordPress — erreur : {}", e));
            }
        }
    }

    // ── Step 6: Plugin updates (un par un pour éviter l'arrêt sur erreur) ──
    ctx.advance_step("Mise à jour des plugins")?;
    {
        let cmd = build_wp_cmd(&ctx.site, "plugin list --update=available --field=name");
        match exec_remote(&sess, &cmd) {
            Ok((out, _)) => {
                let plugins: Vec<String> = out
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(String::from)
                    .collect();
                if plugins.is_empty() {
                    ctx.log(LogLevel::Success, "Mise à jour des plugins — aucun plugin à mettre à jour");
                } else {
                    for plugin in &plugins {
                        let cmd = build_wp_cmd(&ctx.site, &format!("plugin update {}", plugin));
                        match exec_remote(&sess, &cmd) {
                            Ok((out, 0)) => {
                                let last_line = out.trim().lines().last().unwrap_or("OK");
                                ctx.log(LogLevel::Success, &format!("Plugin {} — {}", plugin, last_line));
                            }
                            Ok((out, code)) => {
                                let last_line = out.trim().lines().last().unwrap_or("(pas de sortie)");
                                ctx.log(LogLevel::Warning, &format!("Plugin {} — code {} : {}", plugin, code, last_line));
                            }
                            Err(e) => {
                                ctx.log(LogLevel::Warning, &format!("Plugin {} — erreur : {}", plugin, e));
                            }
                        }
                    }
                }
            }
            Err(e) => {
                ctx.log(LogLevel::Warning, &format!("Mise à jour des plugins — impossible de lister les plugins : {}", e));
            }
        }
    }

    // ── Steps 7-10: Themes + translations ────────────────
    let post_plugin_steps = [
        ("Mise à jour des thèmes", "theme update --all"),
        ("Mise à jour des traductions (cœur)", "language core update"),
        ("Mise à jour des traductions (plugins)", "language plugin update --all"),
        ("Mise à jour des traductions (thèmes)", "language theme update --all"),
    ];

    for (label, subcommand) in &post_plugin_steps {
        ctx.advance_step(label)?;
        let cmd = build_wp_cmd(&ctx.site, subcommand);
        match exec_remote(&sess, &cmd) {
            Ok((out, 0)) => {
                let last_line = out.trim().lines().last().unwrap_or("OK");
                ctx.log(LogLevel::Success, &format!("{} — {}", label, last_line));
            }
            Ok((out, code)) => {
                let last_line = out.trim().lines().last().unwrap_or("(pas de sortie)");
                ctx.log(
                    LogLevel::Warning,
                    &format!("{} — code {} : {}", label, code, last_line),
                );
            }
            Err(e) => {
                ctx.log(LogLevel::Warning, &format!("{} — erreur : {}", label, e));
            }
        }
    }

    // ── Step 11: Detect failures ─────────────────────────
    ctx.advance_step("Détection des mises à jour échouées")?;
    {
        let cmd = build_wp_cmd(&ctx.site, "plugin list --update=available --field=name");
        if let Ok((out, _)) = exec_remote(&sess, &cmd) {
            ctx.plugin_failures = out
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect();
        }
    }
    {
        let cmd = build_wp_cmd(&ctx.site, "theme list --update=available --field=name");
        if let Ok((out, _)) = exec_remote(&sess, &cmd) {
            ctx.theme_failures = out
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect();
        }
    }
    if ctx.plugin_failures.is_empty() && ctx.theme_failures.is_empty() {
        ctx.log(LogLevel::Success, "Aucune mise à jour échouée");
    } else {
        if !ctx.plugin_failures.is_empty() {
            ctx.log(
                LogLevel::Warning,
                &format!("Plugins non mis à jour : {}", ctx.plugin_failures.join(", ")),
            );
        }
        if !ctx.theme_failures.is_empty() {
            ctx.log(
                LogLevel::Warning,
                &format!("Thèmes non mis à jour : {}", ctx.theme_failures.join(", ")),
            );
        }
    }

    // ── Step 12: Clear cache ─────────────────────────────
    ctx.advance_step("Purge du cache WP Rocket")?;
    if !ctx.site.cache_clear_enabled {
        ctx.cache_status = "SKIPPED".into();
        ctx.log(LogLevel::Info, "Purge du cache désactivée pour ce site");
    } else {
        let check_cmd = build_wp_cmd(&ctx.site, "plugin is-installed wp-rocket");
        let (_, status) = exec_remote(&sess, &check_cmd).unwrap_or(("".into(), 1));
        if status != 0 {
            ctx.cache_status = "SKIPPED (plugin manquant)".into();
            ctx.log(LogLevel::Warning, "WP Rocket non installé, purge ignorée");
        } else {
            ctx.log(LogLevel::Info, "Purge du cache WP Rocket…");
            let cache_cmd = build_wp_cmd(&ctx.site, "rocket clean --confirm");
            match exec_remote(&sess, &cache_cmd) {
                Ok((_, 0)) => {
                    ctx.cache_status = "OK".into();
                    ctx.log(LogLevel::Success, "Cache purgé avec succès");
                }
                Ok((out, code)) => {
                    ctx.cache_status = "FAILED".into();
                    ctx.log(
                        LogLevel::Warning,
                        &format!("Purge échouée (code {}) : {}", code, out.trim()),
                    );
                }
                Err(e) => {
                    ctx.cache_status = "FAILED".into();
                    ctx.log(LogLevel::Warning, &format!("Purge échouée : {}", e));
                }
            }
        }
    }

    // ── Step 13: Collect AFTER state ─────────────────────
    ctx.advance_step("Collecte de l'état final (AFTER)")?;
    {
        let cmd = build_wp_cmd(&ctx.site, "core version");
        let (out, _) = exec_remote(&sess, &cmd)?;
        ctx.wp_version_after = out.trim().lines().last().unwrap_or("").to_string();
    }
    {
        let cmd = build_wp_cmd(&ctx.site, "plugin list --format=json");
        let (out, _) = exec_remote(&sess, &cmd)?;
        ctx.plugins_after_json = out.trim().to_string();
        let path = ctx
            .base_dir
            .join("reports")
            .join(format!("{}_{}_plugins_after.json", timestamp, ctx.site.id));
        fs::write(&path, &ctx.plugins_after_json).ok();
    }
    {
        let cmd = build_wp_cmd(&ctx.site, "theme list --format=json");
        let (out, _) = exec_remote(&sess, &cmd)?;
        ctx.themes_after_json = out.trim().to_string();
        let path = ctx
            .base_dir
            .join("reports")
            .join(format!("{}_{}_themes_after.json", timestamp, ctx.site.id));
        fs::write(&path, &ctx.themes_after_json).ok();
    }
    ctx.log(
        LogLevel::Success,
        &format!("État AFTER collecté — WP {}", ctx.wp_version_after),
    );

    // ── Step 14: Generate HTML report ────────────────────
    ctx.advance_step("Génération du rapport HTML")?;
    let report_html = generate_report_html(
        &ctx.site,
        &ctx.timestamp_human,
        &ctx.wp_version_before,
        &ctx.wp_version_after,
        &ctx.backup_status,
        &ctx.cache_status,
        &ctx.plugins_before_json,
        &ctx.plugins_after_json,
        &ctx.themes_before_json,
        &ctx.themes_after_json,
        &ctx.plugin_failures,
        &ctx.theme_failures,
    );
    fs::write(&report_path, &report_html)
        .map_err(|e| format!("Impossible d'écrire le rapport HTML : {}", e))?;
    ctx.log(
        LogLevel::Success,
        &format!("Rapport HTML généré : {}", report_path.display()),
    );

    // ── Step 15: Generate email draft ────────────────────
    ctx.advance_step("Génération du brouillon email")?;
    let email_text = generate_email_text(
        &ctx.site,
        &ctx.timestamp_human,
        &ctx.wp_version_before,
        &ctx.wp_version_after,
        &ctx.backup_status,
        &ctx.cache_status,
        &ctx.plugins_before_json,
        &ctx.plugins_after_json,
        &ctx.themes_before_json,
        &ctx.themes_after_json,
        &ctx.plugin_failures,
        &ctx.theme_failures,
    );
    fs::write(&mail_path, &email_text)
        .map_err(|e| format!("Impossible d'écrire le brouillon email : {}", e))?;
    ctx.log(
        LogLevel::Success,
        &format!("Brouillon email généré : {}", mail_path.display()),
    );

    ctx.log(
        LogLevel::Success,
        &format!(
            "Maintenance de {} terminée avec succès !",
            ctx.site.name
        ),
    );

    Ok(MaintenanceResult {
        site_id: ctx.site.id.clone(),
        timestamp,
        success: true,
        backup_status: ctx.backup_status,
        cache_status: ctx.cache_status,
        wp_version_before: ctx.wp_version_before,
        wp_version_after: ctx.wp_version_after,
        plugin_failures: ctx.plugin_failures,
        theme_failures: ctx.theme_failures,
        log_path: log_path.to_string_lossy().to_string(),
        report_path: report_path.to_string_lossy().to_string(),
        mail_path: mail_path.to_string_lossy().to_string(),
    })
}

// ─────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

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
    fn save_and_read_run_history() {
        // Use internal path-based helpers to avoid env-var races with parallel tests.
        let tmpdir = std::env::temp_dir().join(format!(
            "wp-maint-hist-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&tmpdir).unwrap();
        let history_path = tmpdir.join("run_history.json");

        let result = MaintenanceResult {
            site_id: "test-site".into(),
            timestamp: "2026-04-15_10-00-00".into(),
            success: true,
            backup_status: "OK".into(),
            cache_status: "SKIPPED".into(),
            wp_version_before: "6.4.0".into(),
            wp_version_after: "6.5.0".into(),
            plugin_failures: vec![],
            theme_failures: vec![],
            log_path: "/tmp/test.log".into(),
            report_path: "/tmp/test.html".into(),
            mail_path: "/tmp/test.txt".into(),
        };

        save_run_record_at(&history_path, "test-site", &result).expect("save should succeed");
        let history = list_run_history_from(&history_path).expect("read should succeed");
        assert!(history.contains_key("test-site"), "history should contain test-site");
        assert!(history["test-site"].success);

        std::fs::remove_dir_all(tmpdir).ok();
    }
}
