mod maintenance;
mod run;
mod sites;
mod ssh;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use maintenance::{LogEvent, MailDraft, MaintenanceResult, ReportInfo, RunRecord};
use sites::SiteInfo;
use tauri::ipc::Channel;
use tauri_plugin_notification::NotificationExt;

// ─────────────────────────────────────────────
// App state (shared across commands)
// ─────────────────────────────────────────────

pub struct AppState {
    cancel_flags: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl AppState {
    fn new() -> Self {
        AppState {
            cancel_flags: Mutex::new(HashMap::new()),
        }
    }
}

// ─────────────────────────────────────────────
// Site CRUD commands (Phases 1-2)
// ─────────────────────────────────────────────

#[tauri::command]
fn list_sites() -> Result<Vec<SiteInfo>, String> {
    sites::parse_sites_conf()
}

#[tauri::command]
fn add_site(site: SiteInfo) -> Result<(), String> {
    sites::add_site(site)
}

#[tauri::command]
fn update_site(site_id: String, site: SiteInfo) -> Result<(), String> {
    sites::update_site(&site_id, site)
}

#[tauri::command]
fn delete_site(site_id: String) -> Result<(), String> {
    sites::delete_site(&site_id)
}

// ─────────────────────────────────────────────
// SSH commands (Phase 3)
// ─────────────────────────────────────────────

/// Test SSH connectivity using the provided site credentials.
/// Passes the full SiteInfo so unsaved form values can be tested before saving.
#[tauri::command]
fn test_connection(site: SiteInfo) -> Result<String, String> {
    ssh::test_connection(&site)
}

/// Run a Dry run of the site, streaming its log like a live run. It can be
/// cancelled with `cancel_maintenance`.
#[tauri::command]
async fn dry_run(
    site_id: String,
    on_event: Channel<LogEvent>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let sites = sites::parse_sites_conf()?;
    let site = sites
        .into_iter()
        .find(|s| s.id == site_id)
        .ok_or_else(|| format!("Site '{}' introuvable.", site_id))?;

    let cancel_flag = Arc::new(AtomicBool::new(false));
    state
        .cancel_flags
        .lock()
        .unwrap()
        .insert(site_id.clone(), cancel_flag.clone());

    let result = tokio::task::spawn_blocking(move || {
        maintenance::dry_run_sync(site, on_event, cancel_flag)
    })
    .await
    .map_err(|e| format!("Tâche interrompue : {:?}", e));

    state.cancel_flags.lock().unwrap().remove(&site_id);
    result?
}

// ─────────────────────────────────────────────
// Maintenance commands (Phase 4)
// ─────────────────────────────────────────────

#[tauri::command]
async fn run_maintenance(
    site_id: String,
    on_event: Channel<LogEvent>,
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<MaintenanceResult, String> {
    let sites = sites::parse_sites_conf()?;
    let site = sites
        .into_iter()
        .find(|s| s.id == site_id)
        .ok_or_else(|| format!("Site '{}' introuvable.", site_id))?;

    let site_name = site.name.clone();
    let site_id_clone = site_id.clone();

    // Register cancel flag
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        state
            .cancel_flags
            .lock()
            .unwrap()
            .insert(site_id.clone(), cancel_flag.clone());
    }

    let result = tokio::task::spawn_blocking(move || {
        maintenance::run_maintenance_sync(site, on_event, cancel_flag)
    })
    .await
    .map_err(|e| format!("Tâche interrompue : {:?}", e))?;

    // Remove cancel flag
    state.cancel_flags.lock().unwrap().remove(&site_id_clone);

    let result = result?;

    // Persist run record
    maintenance::save_run_record(&site_id_clone, &result).ok();

    // macOS notification
    if result.success {
        let _ = app
            .notification()
            .builder()
            .title("WP Maint — Succès")
            .body(&format!(
                "Maintenance de {} terminée avec succès.",
                site_name
            ))
            .show();
    } else {
        let _ = app
            .notification()
            .builder()
            .title("WP Maint — Échec")
            .body(&format!("Maintenance de {} a échoué.", site_name))
            .show();
    }

    Ok(result)
}

#[tauri::command]
fn cancel_maintenance(site_id: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let map = state.cancel_flags.lock().unwrap();
    if let Some(flag) = map.get(&site_id) {
        flag.store(true, Ordering::Relaxed);
        Ok(())
    } else {
        Err(format!("Aucune maintenance en cours pour '{}'.", site_id))
    }
}

#[tauri::command]
fn list_run_history() -> Result<HashMap<String, RunRecord>, String> {
    maintenance::list_run_history()
}

// ─────────────────────────────────────────────
// Report commands (Phase 5)
// ─────────────────────────────────────────────

#[tauri::command]
fn list_reports(site_id: String) -> Result<Vec<ReportInfo>, String> {
    maintenance::list_reports(&site_id)
}

#[tauri::command]
fn get_last_report(site_id: String) -> Result<Option<ReportInfo>, String> {
    maintenance::get_last_report(&site_id)
}

#[tauri::command]
fn read_report_content(path: String) -> Result<String, String> {
    std::fs::read_to_string(&path)
        .map_err(|e| format!("Impossible de lire le rapport : {}", e))
}

#[tauri::command]
fn open_report_in_browser(path: String, app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_path(&path, None::<&str>)
        .map_err(|e| format!("Impossible d'ouvrir le rapport : {}", e))
}

// ─────────────────────────────────────────────
// Mail commands (Phase 6)
// ─────────────────────────────────────────────

#[tauri::command]
fn list_mails(site_id: String) -> Result<Vec<MailDraft>, String> {
    maintenance::list_mails(&site_id)
}

#[tauri::command]
fn get_last_mail(site_id: String) -> Result<Option<MailDraft>, String> {
    maintenance::get_last_mail(&site_id)
}

#[tauri::command]
fn open_in_mail(to: String, subject: String, body: String, app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let encoded_subject = urlencoding_encode(&subject);
    let encoded_body = urlencoding_encode(&body);
    let mailto = format!("mailto:{}?subject={}&body={}", to, encoded_subject, encoded_body);
    app.opener()
        .open_url(&mailto, None::<&str>)
        .map_err(|e| format!("Impossible d'ouvrir Mail.app : {}", e))
}

fn urlencoding_encode(s: &str) -> String {
    let mut encoded = String::with_capacity(s.len() * 3);
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'0'..=b'9' | b'a'..=b'z' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char);
            }
            b' ' => encoded.push('+'),
            b => encoded.push_str(&format!("%{:02X}", b)),
        }
    }
    encoded
}

// ─────────────────────────────────────────────
// App bootstrap
// ─────────────────────────────────────────────

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::new())
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![
            list_sites,
            add_site,
            update_site,
            delete_site,
            test_connection,
            dry_run,
            run_maintenance,
            cancel_maintenance,
            list_run_history,
            list_reports,
            get_last_report,
            read_report_content,
            open_report_in_browser,
            list_mails,
            get_last_mail,
            open_in_mail,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
