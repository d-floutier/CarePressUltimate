# Plan: WP Maintenance App (macOS)

> Source PRD: `plans/PRD-wp-maintenance-app.md`

## Architectural decisions

- **Navigation** : sidebar macOS fixe avec 4 vues — Sites / Exécution / Rapport / Mail
- **Key models** :
  - `SiteConfig` — id, name, host, user, port, key_path?, wp_path, wp_cli_path?, domain, client_email, allow_root, backup_enabled, cache_clear_enabled
  - `LogEvent` — timestamp, level (Info | Warning | Error | Success), message, step_index, step_total
  - `MaintenanceResult` — site_id, timestamp, success, backup_status, cache_status, wp_version_before, wp_version_after, plugin_failures[], theme_failures[]
  - `ReportInfo` — site_id, timestamp, html_path
  - `MailDraft` — site_id, timestamp, to, subject, body
- **Persistence** : `~/wp-maintenance/config/sites.conf` (format bash sourceable, rétrocompatible avec le script shell)
- **File layout** : `~/wp-maintenance/logs/`, `reports/`, `mails/`, `config/` — répertoire partagé avec le script existant
- **SSH** : crate `ssh2` (libssh2), une tâche Tokio par site — parallélisme natif
- **Streaming** : `Channel<LogEvent>` Tauri, un channel par `run_maintenance()` actif
- **Tauri commands** : `list_sites`, `get_site`, `add_site`, `update_site`, `delete_site`, `test_connection`, `dry_run`, `run_maintenance`, `get_last_log`, `list_reports`, `get_last_report`, `list_mails`, `get_last_mail`, `open_in_mail`, `open_report_in_browser`

---

## Phase 1: Scaffold + Liste des sites

**User stories**: US 1, 2, 11

### What to build

Créer le projet Tauri 2 + React + TypeScript. Rust parse `sites.conf` et expose `list_sites()` retournant `Vec<SiteInfo>`. Le frontend affiche une fenêtre avec une sidebar fixe (4 entrées de navigation) et un panneau principal listant les cartes de sites (nom, domaine, host, user SSH). Un champ de recherche filtre la liste par nom ou domaine. C'est le premier round-trip complet Rust ↔ React.

### Acceptance criteria

- [ ] L'app se lance avec `cargo tauri dev` sans erreur
- [ ] `list_sites()` parse `sites.conf` et retourne les 16 sites configurés
- [ ] Chaque carte affiche : nom du site, domaine, host, user SSH
- [ ] La barre de recherche filtre les cartes en temps réel par nom ou domaine
- [ ] La sidebar affiche les 4 entrées de navigation (Sites, Exécution, Rapport, Mail)
- [ ] Un clic sur une entrée de la sidebar change la vue active

---

## Phase 2: CRUD de la configuration

**User stories**: US 8, 9, 10, 39, 40, 41, 42, 43, 44, 45, 46

### What to build

Formulaires complets pour créer, modifier et supprimer un site. Rust expose `add_site`, `update_site`, `delete_site` et réécrit `sites.conf` à chaque modification dans le format bash existant. Un file picker natif (plugin Tauri Dialog) permet de sélectionner la clé SSH. Les champs requis sont validés côté Rust avant la persistance. Une boîte de confirmation précède la suppression. Les toggles `backup_enabled`, `cache_clear_enabled`, `allow_root` et le champ optionnel `wp_cli_path` sont inclus.

### Acceptance criteria

- [ ] Le formulaire d'ajout expose tous les champs du modèle `SiteConfig`
- [ ] La validation Rust rejette un site avec un champ requis manquant et retourne une erreur lisible
- [ ] Le file picker ouvre le sélecteur de fichiers macOS natif pour `key_path`
- [ ] Après `add_site`, la nouvelle carte apparaît dans la liste sans rechargement manuel
- [ ] Après `update_site`, la carte reflète les nouvelles valeurs
- [ ] La suppression déclenche un dialog de confirmation ; après validation, la carte disparaît
- [ ] `sites.conf` réécrit conserve le format bash et reste sourceable par le script shell

---

## Phase 3: Connexion SSH + Dry Run

**User stories**: US 6, 22, 45

### What to build

Première vraie connexion SSH depuis Rust via la crate `ssh2`. `test_connection()` exécute `echo CONNECTED` sur le serveur et retourne le statut ; ce bouton est présent dans le formulaire d'édition du site. `dry_run()` construit et retourne la liste des commandes SSH qui seraient exécutées (sans les lancer), dans le même format que le script (`=== Dry run for {site_id} ===`). Le panneau Exécution affiche ce texte avec un style visuel distinct (bannière "DRY RUN", fond différencié).

### Acceptance criteria

- [ ] Le bouton "Tester la connexion" dans le formulaire affiche "Connexion OK" ou un message d'erreur SSH
- [ ] Le timeout de connexion est de 15 secondes (comme le script)
- [ ] `dry_run()` retourne le texte des commandes sans établir de session SSH active
- [ ] Le panneau Exécution affiche le résultat du dry run avec un bandeau "DRY RUN" visible
- [ ] Les clés SSH avec chemin et sans chemin (agent SSH système) fonctionnent toutes les deux

---

## Phase 4: Exécution complète + streaming de logs

**User stories**: US 3, 4, 5, 7, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 47, 48

### What to build

`run_maintenance()` exécute les 15 étapes via SSH et envoie chaque ligne de log via un `Channel<LogEvent>` Tauri. Le frontend reçoit les événements et les affiche en temps réel avec auto-scroll, horodatage, et couleur selon le niveau (Info, Warning, Error, Success). Une barre de progression indique l'étape courante (ex. "4/15 — Updating plugins"). Un bouton Cancel interrompt l'exécution. Plusieurs sites peuvent tourner en parallèle : chaque run a son onglet dans le panneau Exécution. La carte du site affiche un spinner pendant l'exécution, puis le statut final et la date du dernier run. Une notification macOS est envoyée à la fin (succès ou échec).

### Acceptance criteria

- [ ] Les logs apparaissent ligne par ligne pendant l'exécution, sans attendre la fin
- [ ] Chaque log line affiche son horodatage et sa couleur selon le niveau
- [ ] La barre de progression avance à chaque étape (step_index / step_total)
- [ ] L'auto-scroll peut être mis en pause en scrollant vers le haut, et reprend sur un clic "↓"
- [ ] Le bouton Cancel arrête l'exécution SSH proprement
- [ ] Deux sites peuvent tourner simultanément avec un onglet par run dans le panneau
- [ ] La carte du site affiche le statut (en cours / succès / échec) et la date du dernier run
- [ ] Une notification macOS apparaît à la fin avec le nom du site et le résultat
- [ ] Le log est persisté dans `logs/{timestamp}_{site_id}.log`
- [ ] Les fichiers `plugins_before.json`, `themes_before.json`, `plugins_after.json`, `themes_after.json` sont générés dans `reports/`

---

## Phase 5: Écran Rapport

**User stories**: US 23, 24, 25, 26, 27, 28, 29, 30, 31

### What to build

Le rapport HTML généré par Rust (comparaison before/after plugins, thèmes, version WP, statut backup et cache) est affiché dans une WebView Tauri intégrée à l'écran Rapport. Un sélecteur permet de naviguer entre les rapports des runs passés pour un même site. Un bouton "Ouvrir dans le navigateur" ouvre le fichier HTML dans Safari. À la fin d'un run réussi, l'app navigue automatiquement vers l'écran Rapport et affiche le rapport du run qui vient de se terminer.

### Acceptance criteria

- [ ] Le rapport HTML du dernier run s'affiche dans la WebView sans ouvrir de navigateur externe
- [ ] Le rapport présente : version WP avant/après, statut backup, statut cache, plugins mis à jour, thèmes mis à jour, échecs
- [ ] Le sélecteur liste les runs passés pour le site sélectionné (par date/heure)
- [ ] Le bouton "Ouvrir dans le navigateur" lance Safari avec le fichier local
- [ ] Après un run réussi, la vue bascule automatiquement sur l'écran Rapport
- [ ] `list_reports()` retourne les rapports triés du plus récent au plus ancien

---

## Phase 6: Écran Mail

**User stories**: US 32, 33, 34, 35, 36, 37, 38

### What to build

L'écran Mail affiche le brouillon email du dernier run (champs To, Subject, Body). Le corps est éditable directement dans l'app. Un bouton "Copier" met le corps dans le presse-papiers. Un bouton "Ouvrir dans Mail.app" construit un URI `mailto:` avec To, Subject et Body encodés et l'ouvre via le shell Tauri. Un sélecteur permet de naviguer entre les brouillons des runs passés.

### Acceptance criteria

- [ ] Le champ To est pré-rempli avec `CLIENT_EMAIL` du site
- [ ] Le champ Subject suit le format "Rapport de maintenance WordPress — {site_name} — {date}"
- [ ] Le corps du mail est éditable dans l'app
- [ ] Le bouton "Copier" copie le corps dans le presse-papiers macOS
- [ ] Le bouton "Ouvrir dans Mail.app" ouvre Mail.app avec To, Subject et Body pré-remplis
- [ ] Le sélecteur liste les brouillons passés pour le site sélectionné
- [ ] Les modifications du corps ne sont pas persistées (l'édition est éphémère, le `.txt` reste intact)

---

## Phase 7: Polish macOS

**User stories**: US 49, 50, 51

### What to build

Peaufinage de l'intégration macOS native : la fenêtre mémorise sa taille et position entre les lancements. L'app dispose d'une icône dans le Dock. La typographie et les espacements respectent les conventions macOS (SF Pro, tailles de texte système). Vérification globale de l'aspect natif (couleurs, ombres, bordures, focus states).

### Acceptance criteria

- [ ] La fenêtre retrouve sa dernière taille et position au relancement
- [ ] L'app a une icône distincte dans le Dock (pas l'icône Tauri par défaut)
- [ ] La typographie utilise SF Pro ou la police système macOS
- [ ] L'app passe la vérification visuelle sur macOS Sonoma et Sequoia
- [ ] Aucune régression fonctionnelle sur les phases précédentes
