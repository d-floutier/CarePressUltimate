# PRD — WP Maintenance App (macOS)

> **Statut** : Draft  
> **Auteur** : David Floutier  
> **Date** : 2026-04-15  
> **Stack cible** : Rust · Tauri 2 · React · TypeScript · Serde · ssh2

---

## Problem Statement

Les développeurs WordPress gérant plusieurs sites clients (16 sites aujourd'hui) utilisent un script shell en ligne de commande pour effectuer les maintenances périodiques : mises à jour core, plugins, thèmes, langues, sauvegarde UpdraftPlus, purge de cache WP Rocket, génération d'un rapport HTML et d'un brouillon email client.

Ce flux de travail souffre de plusieurs frictions majeures :

- **Absence de retour visuel** pendant l'exécution (le terminal défile, rien n'indique le statut global)
- **Navigation manuelle** entre le terminal, le Finder, le navigateur et Mail.app pour retrouver logs, rapports et brouillons
- **Aucun parallélisme** : les sites sont traités un par un, en séquence
- **Configuration opaque** : le fichier `sites.conf` doit être édité à la main dans un éditeur de texte
- **Pas d'intégration macOS** : pas de notifications système, pas d'aspect natif, pas de fenêtre dédiée

L'outil en ligne de commande existant (`bin/wp-maintenance.sh`) est fonctionnel mais inadapté à un usage quotidien professionnel.

---

## Solution

Une application macOS native construite avec **Rust** (backend) et **Tauri 2 + React + TypeScript** (frontend), qui remplace intégralement le script shell. La logique SSH et WP-CLI est réimplémentée en Rust natif (crate `ssh2`). L'interface reprend les paradigmes macOS (barre latérale, panneaux, typographie système) et offre :

- Une liste des sites avec statut de dernière exécution
- Le lancement de maintenances en parallèle avec streaming de logs en temps réel
- L'affichage du rapport HTML dans une WebView intégrée
- La préparation du brouillon email avec aperçu et ouverture directe dans Mail.app
- La gestion complète de la configuration des sites depuis l'interface (CRUD)
- Des notifications macOS à la fin de chaque maintenance

---

## User Stories

### Écran Sites

1. As a developer, I want to see a list of all configured WordPress sites, so that I can get an overview of all clients I manage.
2. As a developer, I want each site card to display its name, domain, host, and SSH user, so that I can quickly identify a site without opening its config.
3. As a developer, I want to see the status of the last maintenance for each site (success, failed, never run, in progress), so that I know which sites need attention.
4. As a developer, I want to see the date and time of the last maintenance for each site, so that I can prioritize which sites to update.
5. As a developer, I want to launch a full maintenance on a site with one click, so that I don't have to use the terminal.
6. As a developer, I want to launch a dry-run on a site, so that I can preview the SSH commands that will be executed before committing.
7. As a developer, I want to launch maintenance on multiple sites simultaneously, so that I can save time when updating a batch of clients.
8. As a developer, I want to add a new site from the UI, so that I don't have to manually edit a config file.
9. As a developer, I want to edit an existing site's configuration from the UI, so that I can update SSH credentials or paths without touching the file system.
10. As a developer, I want to delete a site from the UI, with a confirmation dialog, so that I don't accidentally remove a site.
11. As a developer, I want the site list to be searchable/filterable by name or domain, so that I can quickly find a site in a long list.
12. As a developer, I want a visual indicator (spinner, progress badge) on a site card while its maintenance is running, so that I know it's in progress.

### Écran Exécution (Logs)

13. As a developer, I want to see logs streamed in real time, line by line, as maintenance runs, so that I can follow what's happening without waiting for completion.
14. As a developer, I want each log line to be timestamped, so that I can measure how long each step takes.
15. As a developer, I want log lines to be color-coded by severity (info, warning, error, success), so that failures are immediately visible.
16. As a developer, I want to see a progress indicator showing the current step (e.g., "3/8 — Running updates"), so that I know how far along the process is.
17. As a developer, I want the log output to auto-scroll to the latest line, with the option to pause auto-scroll and scroll back up, so that I can review earlier output without losing track.
18. As a developer, I want to be able to cancel a running maintenance, so that I can stop it if something goes wrong.
19. As a developer, I want to switch between logs of different parallel runs without stopping them, so that I can monitor multiple sites at once.
20. As a developer, I want to see a clear success or failure banner at the end of the maintenance, so that I know the final result at a glance.
21. As a developer, I want to access the raw log file from the execution screen, so that I can share it or archive it.
22. As a developer, I want the dry-run output to be displayed in the execution panel with a distinct visual style, so that I can distinguish it from a real run.

### Écran Rapport

23. As a developer, I want to view the generated HTML maintenance report in a WebView inside the app, so that I don't need to open a browser.
24. As a developer, I want the report to show a before/after comparison of plugin and theme versions, so that I can verify what was updated.
25. As a developer, I want the report to display the WordPress core version before and after, so that I can confirm core was updated.
26. As a developer, I want the report to display backup status (OK, SKIPPED, FAILED), so that I can confirm the backup was done before updates.
27. As a developer, I want the report to display cache clear status, so that I know if the cache was purged after updates.
28. As a developer, I want the report to list any plugins or themes that failed to update, so that I can follow up manually.
29. As a developer, I want a button to open the report HTML file in the default browser, so that I can print or share it.
30. As a developer, I want to navigate between reports of past maintenance runs for the same site, so that I can compare over time.
31. As a developer, I want the most recent report to be shown automatically after a maintenance completes, so that I don't have to navigate to it.

### Écran Mail

32. As a developer, I want to see the generated email draft for a maintenance run, so that I can review it before sending.
33. As a developer, I want to copy the email body to the clipboard with one click, so that I can paste it into any mail client.
34. As a developer, I want a button that opens Mail.app with the email pre-populated (To, Subject, Body), so that I can send it in one step.
35. As a developer, I want to edit the email body in the app before sending, so that I can customize the message for a specific client.
36. As a developer, I want to see the recipient email address pre-filled from the site's `CLIENT_EMAIL` config, so that I don't need to look it up.
37. As a developer, I want the mail subject to follow the existing convention ("Rapport de maintenance WordPress — {site_name} — {date}"), so that clients receive consistent communications.
38. As a developer, I want to be able to navigate between mail drafts of past maintenance runs for the same site, so that I can resend or reference them.

### Gestion de la configuration

39. As a developer, I want a form to create a new site with all required fields (name, host, user, port, SSH key, WP path, domain, client email), so that onboarding a new client is fast.
40. As a developer, I want required fields to be validated before saving, so that I can't save an incomplete site configuration.
41. As a developer, I want a file picker for the SSH key field, so that I don't have to type the full path manually.
42. As a developer, I want boolean toggles for `backup_enabled` and `cache_clear_enabled` per site, so that I can configure these features per client.
43. As a developer, I want an optional `allow_root` toggle per site, so that I can support servers that require root WP-CLI invocation.
44. As a developer, I want an optional `wp_cli_path` override per site, so that I can handle non-standard WP-CLI installations.
45. As a developer, I want a "Test connection" button in the site edit form that runs an SSH connectivity check, so that I can validate credentials before saving.
46. As a developer, I want changes to the site config to be persisted back to `sites.conf` in the existing format, so that the script remains usable as a fallback.

### Notifications et intégrations macOS

47. As a developer, I want a macOS notification when a maintenance completes successfully, so that I can do other things while it runs.
48. As a developer, I want a macOS notification when a maintenance fails, with the site name in the notification, so that I can react quickly.
49. As a developer, I want the app to use macOS system fonts and native UI conventions, so that it feels like a first-class Mac application.
50. As a developer, I want the app to appear in the macOS Dock with its own icon, so that I can switch to it quickly.
51. As a developer, I want the app window to remember its last size and position between launches, so that I don't have to resize it every time.

---

## Implementation Decisions

### Architecture générale

- **Backend** : Rust, exposé via commandes Tauri. Pas de sidecar — la logique SSH et WP-CLI est entièrement réimplémentée en Rust.
- **Frontend** : React 18 + TypeScript, bundlé par Vite (stack par défaut de Tauri 2).
- **Communication frontend ↔ backend** :
  - Commandes Tauri (`invoke`) pour les opérations ponctuelles (liste des sites, open report, get mail, CRUD config).
  - **Tauri Channels** pour le streaming de logs en temps réel pendant l'exécution (recommandé par la doc Tauri pour le streaming continu, par opposition aux événements ponctuels).

### Backend Rust — commandes Tauri exposées

```
list_sites() → Vec<SiteInfo>
get_site(site_id: String) → SiteInfo
add_site(site: SiteConfig) → Result<()>
update_site(site_id: String, site: SiteConfig) → Result<()>
delete_site(site_id: String) → Result<()>
test_connection(site_id: String) → Result<ConnectionStatus>
run_maintenance(site_id: String, channel: Channel<LogEvent>) → Result<MaintenanceResult>
dry_run(site_id: String) → Result<String>
get_last_log(site_id: String) → Result<String>
get_last_report(site_id: String) → Result<ReportInfo>
list_reports(site_id: String) → Result<Vec<ReportInfo>>
get_last_mail(site_id: String) → Result<MailDraft>
list_mails(site_id: String) → Result<Vec<MailDraft>>
open_in_mail(to: String, subject: String, body: String) → Result<()>
open_report_in_browser(path: String) → Result<()>
```

### Streaming de logs

- Chaque appel `run_maintenance` reçoit un `Channel<LogEvent>` Tauri.
- `LogEvent` est un struct Rust sérialisé via Serde : `{ timestamp, level, message, step_index, step_total }`.
- Le frontend reçoit les événements et les affiche ligne par ligne avec défilement automatique.
- Le `step_index` / `step_total` alimente une barre de progression.
- Le channel est distinct par `site_id`, ce qui permet le parallélisme : un channel par site en cours d'exécution.

### Connexion SSH en Rust

- Crate `ssh2` (bindings libssh2) pour la connexion SSH.
- Support clé SSH (path optionnel, sinon agent SSH système).
- Timeout de connexion configurable (15s par défaut, comme le script).
- Les commandes WP-CLI sont construites exactement comme dans le script : `cd {wp_path} && {wp_cli} {subcommand} [--allow-root]`.

### Étapes de maintenance (réplique exacte du script)

1. Check SSH connectivity
2. Check WordPress + WP-CLI version
3. Collect BEFORE state (plugins JSON + themes JSON)
4. Backup via UpdraftPlus (si `backup_enabled`)
5. Update WP core
6. Update plugins
7. Update themes
8. Update core languages
9. Update plugin languages
10. Update theme languages
11. Detect remaining update failures
12. Clear cache via WP Rocket (si `cache_clear_enabled`)
13. Collect AFTER state
14. Generate HTML report (diff before/after)
15. Generate email draft

### Persistence de la configuration

- Le fichier `sites.conf` (format bash sourceable) reste le format de persistance, pour maintenir la compatibilité avec le script shell existant.
- Le backend Rust parse et écrit ce fichier.
- Format de lecture : parse les variables bash `SITE_IDS=(...)` et `SITE_{norm}_{FIELD}=...`.
- Format d'écriture : régénération complète du fichier à chaque modification, en respectant le format existant.

### Rapport HTML et mail

- Le rapport HTML est généré par Rust (même structure que le script), écrit dans `reports/`.
- Affiché via un composant `<webview>` Tauri (ou `<iframe>` avec `convertFileSrc`) dans l'écran Rapport.
- Le brouillon email est un `.txt` écrit dans `mails/`, affiché et éditable dans l'écran Mail.
- L'ouverture dans Mail.app se fait via un `mailto:` URI (subject + body encodés) invoqué depuis Rust via `open::that()` ou `tauri::api::shell::open()`.

### Navigation

- Barre latérale macOS (style Finder/Xcode) avec les 4 sections : Sites, Exécution, Rapport, Mail.
- L'écran Exécution est contextuel au site sélectionné, avec des onglets si plusieurs runs parallèles.
- Retour automatique vers l'écran Rapport à la fin d'un run réussi.

### Notifications macOS

- Via le plugin Tauri `tauri-plugin-notification`.
- Déclenchées par Rust à la fin de `run_maintenance` (succès ou échec).

---

## Out of Scope

- **Planification automatique** (cron) : les maintenances sont toujours déclenchées manuellement dans cette v1.
- **Gestion multi-utilisateurs** : l'app est mono-utilisateur (usage personnel/agence solo).
- **Support Windows/Linux** : macOS uniquement pour cette v1.
- **Dashboard de statistiques** : pas de graphiques de tendance, d'historique agrégé, ou de tableaux de bord.
- **Intégration facturation** : pas de lien avec un outil de facturation client.
- **Mise à jour automatique** de l'app elle-même (Tauri Updater) : hors scope v1.
- **Édition du rapport HTML** : le rapport est généré et affiché, pas éditable.
- **Support d'autres CMS** que WordPress.
- **Support SFTP** (seul SSH est supporté).
- **Mode sidecar** : le script shell n'est pas embarqué, la logique est entièrement en Rust.

---

## Further Notes

- Le répertoire de travail (`logs/`, `reports/`, `mails/`, `config/`) reste `~/wp-maintenance` pour la v1. La localisation de ce répertoire peut être rendue configurable dans une v2.
- La crate `ssh2` nécessite `libssh2` en dépendance système. Sur macOS, elle est disponible via Homebrew (`brew install libssh2`) ou peut être compilée statiquement.
- Le script shell `bin/wp-maintenance.sh` peut rester comme fallback CLI pendant la période de transition.
- Les rapports et logs existants (déjà générés par le script) sont lisibles depuis l'app dès le premier lancement si le répertoire `~/wp-maintenance` est le même.
- Nom de l'app suggéré : **WP Maint** ou **Maint** — à confirmer avant création du repo.
