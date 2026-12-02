#!/usr/bin/env bash
set -Eeuo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
CONFIG_FILE="$PROJECT_DIR/config/sites.conf"
LOG_DIR="$PROJECT_DIR/logs"
REPORT_DIR="$PROJECT_DIR/reports"
MAIL_DIR="$PROJECT_DIR/mails"

mkdir -p "$LOG_DIR" "$REPORT_DIR" "$MAIL_DIR"

readonly SCRIPT_NAME="$(basename "$0")"
readonly TIMESTAMP="$(date '+%Y-%m-%d_%H-%M-%S')"
readonly HUMAN_DATE="$(date '+%d/%m/%Y %H:%M')"

CURRENT_LOG_FILE=""
CURRENT_REPORT_HTML=""
CURRENT_MAIL_FILE=""

SITE_ID=""
SITE_NORM=""
SITE_NAME=""
SITE_HOST=""
SITE_USER=""
SITE_PORT=""
SITE_KEY=""
SITE_WP_CLI=""
SITE_WP_PATH=""
SITE_DOMAIN=""
SITE_CLIENT_EMAIL=""
SITE_ALLOW_ROOT=""
SITE_BACKUP_ENABLED=""
SITE_CACHE_CLEAR_ENABLED=""

WP_VERSION_BEFORE=""
WP_VERSION_AFTER=""
BACKUP_STATUS="UNKNOWN"
CACHE_STATUS="UNKNOWN"
PLUGIN_UPDATE_FAILURES=""
THEME_UPDATE_FAILURES=""

usage() {
  cat <<EOF
Usage:
  $SCRIPT_NAME menu
  $SCRIPT_NAME list
  $SCRIPT_NAME run <site-id>
  $SCRIPT_NAME dry-run <site-id>

Examples:
  $SCRIPT_NAME menu
  $SCRIPT_NAME list
  $SCRIPT_NAME run client-a
  $SCRIPT_NAME dry-run client-a
EOF
}

fail() {
  printf 'ERROR: %s\n' "$*" >&2
  exit 1
}

log() {
  local msg="$1"
  printf '[%s] %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$msg" | tee -a "$CURRENT_LOG_FILE"
}

require_file() {
  local path="$1"
  [[ -f "$path" ]] || fail "Missing file: $path"
}

require_command() {
  local cmd="$1"
  command -v "$cmd" >/dev/null 2>&1 || fail "Required command not found: $cmd"
}

load_config() {
  require_file "$CONFIG_FILE"
  # shellcheck disable=SC1090
  source "$CONFIG_FILE"
  [[ ${#SITE_IDS[@]:-0} -gt 0 ]] || fail "No sites configured in $CONFIG_FILE"
}

normalize_site_id() {
  local raw="$1"
  printf '%s' "${raw//-/_}"
}

site_var() {
  local site_norm="$1"
  local field="$2"
  local var_name="SITE_${site_norm}_${field}"
  printf '%s' "${!var_name:-}"
}

site_bool() {
  local value="$1"
  [[ "$value" == "true" ]]
}

validate_site() {
  local site_id="$1"
  local site_norm="$2"
  local required_fields=(
    NAME HOST USER PORT WP_PATH DOMAIN CLIENT_EMAIL
  )

  local field value
  for field in "${required_fields[@]}"; do
    value="$(site_var "$site_norm" "$field")"
    [[ -n "$value" ]] || fail "Site '$site_id' missing field: $field"
  done
}

setup_site_context() {
  local site_id="$1"

  SITE_ID="$site_id"
  SITE_NORM="$(normalize_site_id "$site_id")"

  validate_site "$SITE_ID" "$SITE_NORM"

  SITE_NAME="$(site_var "$SITE_NORM" "NAME")"
  SITE_HOST="$(site_var "$SITE_NORM" "HOST")"
  SITE_USER="$(site_var "$SITE_NORM" "USER")"
  SITE_PORT="$(site_var "$SITE_NORM" "PORT")"
  SITE_KEY="$(eval echo "$(site_var "$SITE_NORM" "KEY")")"
  SITE_WP_CLI="$(site_var "$SITE_NORM" "WP_CLI")"
  SITE_WP_CLI="${SITE_WP_CLI:-wp}"
  SITE_WP_PATH="$(site_var "$SITE_NORM" "WP_PATH")"
  SITE_DOMAIN="$(site_var "$SITE_NORM" "DOMAIN")"
  SITE_CLIENT_EMAIL="$(site_var "$SITE_NORM" "CLIENT_EMAIL")"
  SITE_ALLOW_ROOT="$(site_var "$SITE_NORM" "ALLOW_ROOT")"
  SITE_BACKUP_ENABLED="$(site_var "$SITE_NORM" "BACKUP_ENABLED")"
  SITE_CACHE_CLEAR_ENABLED="$(site_var "$SITE_NORM" "CACHE_CLEAR_ENABLED")"

  [[ -z "$SITE_KEY" || -f "$SITE_KEY" ]] || fail "SSH key not found: $SITE_KEY"

  CURRENT_LOG_FILE="$LOG_DIR/${TIMESTAMP}_${SITE_ID}.log"
  CURRENT_REPORT_HTML="$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_report.html"
  CURRENT_MAIL_FILE="$MAIL_DIR/${TIMESTAMP}_${SITE_ID}_email.txt"

  : > "$CURRENT_LOG_FILE"
}

list_sites() {
  load_config
  printf 'Sites disponibles :\n\n'
  local site_id site_norm name domain host user
  for site_id in "${SITE_IDS[@]}"; do
    site_norm="$(normalize_site_id "$site_id")"
    name="$(site_var "$site_norm" "NAME")"
    domain="$(site_var "$site_norm" "DOMAIN")"
    host="$(site_var "$site_norm" "HOST")"
    user="$(site_var "$site_norm" "USER")"
    printf '  - %s: %s (%s) [%s@%s]\n' "$site_id" "$name" "$domain" "$user" "$host"
  done
}

ssh_base_cmd() {
  printf 'ssh -i %q -p %q -o ConnectTimeout=15 %q' \
    "$SITE_KEY" \
    "$SITE_PORT" \
    "${SITE_USER}@${SITE_HOST}"
}

remote_wp_cmd() {
  local wp_subcommand="${1#wp }"
  local allow_root_flag=""
  if site_bool "$SITE_ALLOW_ROOT"; then
    allow_root_flag=" --allow-root"
  fi

  printf 'cd %q && %s %s%s' "$SITE_WP_PATH" "$SITE_WP_CLI" "$wp_subcommand" "$allow_root_flag"
}

run_ssh() {
  if [[ -n "$SITE_KEY" ]]; then
    ssh \
      -i "$SITE_KEY" \
      -p "$SITE_PORT" \
      -o ConnectTimeout=15 \
      "${SITE_USER}@${SITE_HOST}" \
      "$1"
  else
    ssh \
      -p "$SITE_PORT" \
      -o ConnectTimeout=15 \
      "${SITE_USER}@${SITE_HOST}" \
      "$1"
  fi
}

capture_ssh() {
  local remote_cmd="$1"
  run_ssh "$remote_cmd" 2>>"$CURRENT_LOG_FILE"
}

run_step() {
  local label="$1"
  local remote_cmd="$2"

  log "$label"
  if ! run_ssh "$remote_cmd" >>"$CURRENT_LOG_FILE" 2>&1; then
    log "FAILED: $label"
    return 1
  fi
  log "OK: $label"
}

remote_plugin_installed() {
  local plugin_slug="$1"
  local cmd
  cmd="$(remote_wp_cmd "wp plugin is-installed $plugin_slug")"
  if run_ssh "$cmd" >>"$CURRENT_LOG_FILE" 2>&1; then
    return 0
  fi
  return 1
}

check_connectivity() {
  log "Checking SSH connectivity"
  local probe="echo CONNECTED"
  local result
  result="$(capture_ssh "$probe" | tr -d '\r' | tail -n 1 || true)"
  [[ "$result" == "CONNECTED" ]] || fail "SSH connectivity failed for $SITE_ID"
  log "SSH connectivity OK"
}

check_wordpress() {
  log "Checking WordPress path and WP-CLI availability"
  local cmd
  cmd="$(remote_wp_cmd "wp core version")"
  local version
  version="$(capture_ssh "$cmd" | tr -d '\r' | tail -n 1 || true)"
  [[ -n "$version" ]] || fail "Could not read WordPress version on $SITE_ID"
  log "WordPress detected: version $version"
}

collect_before_state() {
  log "Collecting BEFORE state"

  WP_VERSION_BEFORE="$(capture_ssh "$(remote_wp_cmd "wp core version")" | tr -d '\r' | tail -n 1 || true)"
  PLUGINS_BEFORE_JSON="$(capture_ssh "$(remote_wp_cmd "wp plugin list --format=json")" | tr -d '\r' || true)"
  THEMES_BEFORE_JSON="$(capture_ssh "$(remote_wp_cmd "wp theme list --format=json")" | tr -d '\r' || true)"

  [[ -n "$WP_VERSION_BEFORE" ]] || fail "Failed to collect WordPress version before update"
  [[ -n "$PLUGINS_BEFORE_JSON" ]] || fail "Failed to collect plugins before update"
  [[ -n "$THEMES_BEFORE_JSON" ]] || fail "Failed to collect themes before update"

  printf '%s\n' "$PLUGINS_BEFORE_JSON" > "$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_plugins_before.json"
  printf '%s\n' "$THEMES_BEFORE_JSON" > "$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_themes_before.json"

  log "BEFORE state collected"
}

collect_after_state() {
  log "Collecting AFTER state"

  WP_VERSION_AFTER="$(capture_ssh "$(remote_wp_cmd "wp core version")" | tr -d '\r' | tail -n 1 || true)"
  PLUGINS_AFTER_JSON="$(capture_ssh "$(remote_wp_cmd "wp plugin list --format=json")" | tr -d '\r' || true)"
  THEMES_AFTER_JSON="$(capture_ssh "$(remote_wp_cmd "wp theme list --format=json")" | tr -d '\r' || true)"

  [[ -n "$WP_VERSION_AFTER" ]] || fail "Failed to collect WordPress version after update"
  [[ -n "$PLUGINS_AFTER_JSON" ]] || fail "Failed to collect plugins after update"
  [[ -n "$THEMES_AFTER_JSON" ]] || fail "Failed to collect themes after update"

  printf '%s\n' "$PLUGINS_AFTER_JSON" > "$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_plugins_after.json"
  printf '%s\n' "$THEMES_AFTER_JSON" > "$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_themes_after.json"

  log "AFTER state collected"
}

run_backup_if_available() {
  if ! site_bool "$SITE_BACKUP_ENABLED"; then
    BACKUP_STATUS="SKIPPED"
    log "Backup disabled for this site"
    return 0
  fi

  if remote_plugin_installed "updraftplus"; then
    if run_step "Running UpdraftPlus backup" "$(remote_wp_cmd "wp updraftplus backup")"; then
      BACKUP_STATUS="OK"
    else
      BACKUP_STATUS="FAILED"
      return 1
    fi
  else
    BACKUP_STATUS="SKIPPED (plugin missing)"
    log "UpdraftPlus not installed, skipping backup"
  fi
}

run_updates() {
  run_step "Updating WordPress core" "$(remote_wp_cmd "wp core update")" || log "WARNING: WordPress core update failed, continuing"
  run_step "Updating plugins" "$(remote_wp_cmd "wp plugin update --all")" || log "WARNING: Some plugins failed to update, continuing"
  run_step "Updating themes" "$(remote_wp_cmd "wp theme update --all")" || log "WARNING: Some themes failed to update, continuing"
  run_step "Updating core languages" "$(remote_wp_cmd "wp language core update")" || log "WARNING: Core language update failed, continuing"
  run_step "Updating plugin languages" "$(remote_wp_cmd "wp language plugin update --all")" || log "WARNING: Plugin language update failed, continuing"
  run_step "Updating theme languages" "$(remote_wp_cmd "wp language theme update --all")" || log "WARNING: Theme language update failed, continuing"

  # Anything still listed as needing an update = failed to update
  local plugin_failures_raw theme_failures_raw
  plugin_failures_raw="$(capture_ssh "$(remote_wp_cmd "wp plugin list --update=available --field=name")" | tr -d '\r' || true)"
  theme_failures_raw="$(capture_ssh "$(remote_wp_cmd "wp theme list --update=available --field=name")" | tr -d '\r' || true)"
  PLUGIN_UPDATE_FAILURES="$(printf '%s' "$plugin_failures_raw" | tr '\n' ',' | sed 's/,*$//')"
  THEME_UPDATE_FAILURES="$(printf '%s' "$theme_failures_raw" | tr '\n' ',' | sed 's/,*$//')"
}

run_cache_clear_if_available() {
  if ! site_bool "$SITE_CACHE_CLEAR_ENABLED"; then
    CACHE_STATUS="SKIPPED"
    log "Cache clear disabled for this site"
    return 0
  fi

  if remote_plugin_installed "wp-rocket"; then
    if run_step "Clearing WP Rocket cache" "$(remote_wp_cmd "wp rocket clean --confirm")"; then
      CACHE_STATUS="OK"
    else
      CACHE_STATUS="FAILED"
      return 1
    fi
  else
    CACHE_STATUS="SKIPPED (plugin missing)"
    log "WP Rocket not installed, skipping cache clear"
  fi
}

json_diff_summary() {
  local before_file="$1"
  local after_file="$2"

  python3 - "$before_file" "$after_file" <<'PY'
import json
import sys

before_path, after_path = sys.argv[1], sys.argv[2]

with open(before_path, 'r', encoding='utf-8') as f:
    before = json.load(f)
with open(after_path, 'r', encoding='utf-8') as f:
    after = json.load(f)

def index_by_key(items, key):
    out = {}
    for item in items:
        value = item.get(key)
        if value:
            out[value] = item
    return out

before_idx = index_by_key(before, "name")
after_idx = index_by_key(after, "name")

changes = []
for name, after_item in sorted(after_idx.items()):
    before_item = before_idx.get(name)
    if not before_item:
        continue
    vb = str(before_item.get("version", ""))
    va = str(after_item.get("version", ""))
    title = str(after_item.get("title", name))
    status = str(after_item.get("status", ""))
    if vb != va:
        changes.append({
            "title": title,
            "from": vb,
            "to": va,
            "status": status,
        })

print(json.dumps(changes, ensure_ascii=False))
PY
}

html_escape() {
  python3 -c 'import html,sys; print(html.escape(sys.stdin.read()), end="")'
}

render_changes_html() {
  local changes_json="$1"

  python3 - "$changes_json" <<'PY'
import json
import sys
import html

changes = json.loads(sys.argv[1])

if not changes:
    print("<p class=\"muted\">Aucun changement détecté.</p>")
    raise SystemExit

print("<table>")
print("<thead><tr><th>Élément</th><th>Avant</th><th>Après</th><th>Statut</th></tr></thead>")
print("<tbody>")
for item in changes:
    print(
        "<tr>"
        f"<td>{html.escape(item['title'])}</td>"
        f"<td>{html.escape(item['from'])}</td>"
        f"<td>{html.escape(item['to'])}</td>"
        f"<td>{html.escape(item['status'])}</td>"
        "</tr>"
    )
print("</tbody></table>")
PY
}

failures_to_html() {
  local csv="$1"
  if [[ -z "$csv" ]]; then
    printf '<p class="muted">Aucun échec.</p>'
    return
  fi
  printf '<ul>'
  local IFS=','
  for item in $csv; do
    printf '<li>%s</li>' "$(printf '%s' "$item" | python3 -c 'import html,sys; print(html.escape(sys.stdin.read()), end="")')"
  done
  printf '</ul>'
}

generate_report_html() {
  local plugins_before_file="$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_plugins_before.json"
  local plugins_after_file="$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_plugins_after.json"
  local themes_before_file="$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_themes_before.json"
  local themes_after_file="$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_themes_after.json"

  local plugin_changes_json theme_changes_json
  plugin_changes_json="$(json_diff_summary "$plugins_before_file" "$plugins_after_file" || printf '[]')"
  theme_changes_json="$(json_diff_summary "$themes_before_file" "$themes_after_file" || printf '[]')"

  local plugin_changes_html theme_changes_html plugin_failures_html theme_failures_html
  plugin_changes_html="$(render_changes_html "$plugin_changes_json")"
  theme_changes_html="$(render_changes_html "$theme_changes_json")"
  plugin_failures_html="$(failures_to_html "$PLUGIN_UPDATE_FAILURES")"
  theme_failures_html="$(failures_to_html "$THEME_UPDATE_FAILURES")"

  cat > "$CURRENT_REPORT_HTML" <<EOF
<!DOCTYPE html>
<html lang="fr">
<head>
  <meta charset="UTF-8">
  <title>Rapport de maintenance - $SITE_DOMAIN</title>
  <style>
    body {
      font-family: Arial, sans-serif;
      color: #222;
      margin: 24px;
      line-height: 1.5;
    }
    h1, h2 {
      color: #111;
    }
    .meta, .box {
      background: #f7f7f7;
      border: 1px solid #ddd;
      padding: 16px;
      border-radius: 8px;
      margin-bottom: 20px;
    }
    .label {
      font-weight: bold;
    }
    table {
      border-collapse: collapse;
      width: 100%;
      margin-top: 12px;
    }
    th, td {
      border: 1px solid #ddd;
      padding: 10px;
      text-align: left;
      vertical-align: top;
    }
    th {
      background: #f0f0f0;
    }
    .muted {
      color: #666;
      font-style: italic;
    }
    .footer {
      margin-top: 30px;
      color: #555;
    }
  </style>
</head>
<body>
  <h1>Rapport de maintenance WordPress</h1>

  <div class="meta">
    <p><span class="label">Date :</span> $HUMAN_DATE</p>
    <p><span class="label">Site :</span> $SITE_NAME</p>
    <p><span class="label">Domaine :</span> $SITE_DOMAIN</p>
    <p><span class="label">Client :</span> $SITE_CLIENT_EMAIL</p>
  </div>

  <div class="box">
    <h2>Résumé de l'intervention</h2>
    <p><span class="label">Sauvegarde :</span> $BACKUP_STATUS</p>
    <p><span class="label">Purge du cache :</span> $CACHE_STATUS</p>
    <p><span class="label">Version WordPress :</span> $WP_VERSION_BEFORE → $WP_VERSION_AFTER</p>
  </div>

  <div class="box">
    <h2>Plugins mis à jour</h2>
    $plugin_changes_html
  </div>

  <div class="box">
    <h2>Thèmes mis à jour</h2>
    $theme_changes_html
  </div>

  <div class="box">
    <h2>Mises à jour échouées</h2>
    <p><strong>Plugins :</strong></p>
    $plugin_failures_html
    <p><strong>Thèmes :</strong></p>
    $theme_failures_html
  </div>

  <div class="footer">
    <p>Cordialement,<br>[Ton nom ou ta société]</p>
  </div>
</body>
</html>
EOF

  log "HTML report generated: $CURRENT_REPORT_HTML"
}

generate_email_file() {
  local subject="Rapport de maintenance WordPress - $SITE_NAME - $(date '+%d/%m/%Y')"

  local plugins_before_file="$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_plugins_before.json"
  local plugins_after_file="$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_plugins_after.json"
  local themes_before_file="$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_themes_before.json"
  local themes_after_file="$REPORT_DIR/${TIMESTAMP}_${SITE_ID}_themes_after.json"

  local plugin_changes_json theme_changes_json
  plugin_changes_json="$(json_diff_summary "$plugins_before_file" "$plugins_after_file" || printf '[]')"
  theme_changes_json="$(json_diff_summary "$themes_before_file" "$themes_after_file" || printf '[]')"

  python3 - "$CURRENT_MAIL_FILE" "$subject" "$SITE_CLIENT_EMAIL" "$SITE_NAME" "$SITE_DOMAIN" "$HUMAN_DATE" "$BACKUP_STATUS" "$CACHE_STATUS" "$WP_VERSION_BEFORE" "$WP_VERSION_AFTER" "$plugin_changes_json" "$theme_changes_json" "$PLUGIN_UPDATE_FAILURES" "$THEME_UPDATE_FAILURES" "$CURRENT_REPORT_HTML" <<'PY'
import json
import sys

(
    output_file,
    subject,
    to_email,
    site_name,
    domain,
    human_date,
    backup_status,
    cache_status,
    wp_before,
    wp_after,
    plugin_changes_json,
    theme_changes_json,
    plugin_failures_csv,
    theme_failures_csv,
    report_html_path,
) = sys.argv[1:]

plugin_changes = json.loads(plugin_changes_json)
theme_changes = json.loads(theme_changes_json)
plugin_failures = [s for s in plugin_failures_csv.split(",") if s]
theme_failures = [s for s in theme_failures_csv.split(",") if s]

lines = []
lines.append(f"To: {to_email}")
lines.append(f"Subject: {subject}")
lines.append("")
lines.append("Bonjour,")
lines.append("")
lines.append(f"La maintenance WordPress du site {domain} a été effectuée le {human_date}.")
lines.append("")
lines.append("Résumé de l'intervention :")
lines.append(f"- Sauvegarde avant intervention : {backup_status}")
lines.append(f"- Purge du cache : {cache_status}")
lines.append(f"- Version WordPress : {wp_before} -> {wp_after}")
lines.append("")

if plugin_changes:
    lines.append("Plugins mis à jour :")
    for item in plugin_changes:
        lines.append(f"- {item['title']} : {item['from']} -> {item['to']}")
    lines.append("")
else:
    lines.append("Plugins mis à jour : aucun changement détecté")
    lines.append("")

if theme_changes:
    lines.append("Thèmes mis à jour :")
    for item in theme_changes:
        lines.append(f"- {item['title']} : {item['from']} -> {item['to']}")
    lines.append("")
else:
    lines.append("Thèmes mis à jour : aucun changement détecté")
    lines.append("")

if plugin_failures or theme_failures:
    lines.append("Mises à jour échouées (à vérifier manuellement) :")
    for slug in plugin_failures:
        lines.append(f"- Plugin : {slug}")
    for slug in theme_failures:
        lines.append(f"- Thème : {slug}")
    lines.append("")

lines.append("Merci de faire une passe de contrôle en vérifiant le bon fonctionnement des formulaires et de nous signaler toute anomalie.")
lines.append("")
lines.append("Cordialement,")
lines.append("")
lines.append("[Ton nom ou ta société]")

with open(output_file, "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
PY

  log "Email draft generated: $CURRENT_MAIL_FILE"
}

print_dry_run() {
  cat <<EOF
=== Dry run for $SITE_ID ===

SSH:
$(ssh_base_cmd)

Checks:
$(remote_wp_cmd "wp core version")
$(remote_wp_cmd "wp plugin list --format=json")
$(remote_wp_cmd "wp theme list --format=json")

Backup:
$(remote_wp_cmd "wp updraftplus backup")

Updates:
$(remote_wp_cmd "wp core update")
$(remote_wp_cmd "wp theme update --all")
$(remote_wp_cmd "wp plugin update --all")
$(remote_wp_cmd "wp language core update")
$(remote_wp_cmd "wp language plugin update --all")
$(remote_wp_cmd "wp language theme update --all")

Cache:
$(remote_wp_cmd "wp rocket clean --confirm")
EOF
}

run_maintenance() {
  log "Starting maintenance for $SITE_ID"
  log "Site name: $SITE_NAME"
  log "Domain: $SITE_DOMAIN"
  log "Host: $SITE_HOST"
  log "WordPress path: $SITE_WP_PATH"

  check_connectivity
  check_wordpress
  collect_before_state
  run_backup_if_available
  run_updates
  run_cache_clear_if_available
  collect_after_state
  generate_report_html
  generate_email_file

  log "Maintenance finished successfully"
  printf '\nDone.\nLog: %s\nHTML report: %s\nEmail draft: %s\n' \
    "$CURRENT_LOG_FILE" \
    "$CURRENT_REPORT_HTML" \
    "$CURRENT_MAIL_FILE"
}

interactive_menu() {
  load_config

  printf '\n=== WP Maintenance ===\n\n'
  printf 'Choisis une action :\n'
  printf '  1) Lister les sites\n'
  printf '  2) Run maintenance\n'
  printf '  3) Dry run\n'
  printf '  4) Quitter\n\n'

  read -r -p "Ton choix [1-4] : " action_choice

  case "$action_choice" in
    1)
      list_sites
      ;;
    2|3)
      printf '\nSites disponibles :\n'
      local idx=1
      local site_id
      for site_id in "${SITE_IDS[@]}"; do
        printf '  %d) %s\n' "$idx" "$site_id"
        idx=$((idx + 1))
      done
      printf '\n'
      read -r -p "Numéro du site : " site_choice

      [[ "$site_choice" =~ ^[0-9]+$ ]] || fail "Invalid selection"
      [[ "$site_choice" -ge 1 && "$site_choice" -le "${#SITE_IDS[@]}" ]] || fail "Selection out of range"

      local selected_site="${SITE_IDS[$((site_choice - 1))]}"
      setup_site_context "$selected_site"

      if [[ "$action_choice" == "2" ]]; then
        run_maintenance
      else
        print_dry_run
      fi
      ;;
    4)
      printf 'Bye.\n'
      ;;
    *)
      fail "Choix invalide"
      ;;
  esac
}

main() {
  require_command "ssh"
  require_command "python3"
  load_config

  local cmd="${1:-menu}"

  case "$cmd" in
    menu)
      interactive_menu
      ;;
    list)
      list_sites
      ;;
    run)
      [[ $# -ge 2 ]] || fail "Missing site-id"
      setup_site_context "$2"
      run_maintenance
      ;;
    dry-run)
      [[ $# -ge 2 ]] || fail "Missing site-id"
      setup_site_context "$2"
      print_dry_run
      ;;
    -h|--help|help)
      usage
      ;;
    *)
      usage
      exit 1
      ;;
  esac
}

main "$@"