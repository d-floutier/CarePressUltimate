use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SiteInfo {
    pub id: String,
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: String,
    pub key_path: Option<String>,
    pub wp_path: String,
    pub wp_cli_path: Option<String>,
    pub domain: String,
    pub client_email: String,
    pub allow_root: bool,
    pub backup_enabled: bool,
    pub cache_clear_enabled: bool,
}

/// Returns the root working directory (~/wp-maintenance or $WP_MAINT_DIR).
pub fn wp_maint_base_dir() -> PathBuf {
    if let Ok(base) = std::env::var("WP_MAINT_DIR") {
        return PathBuf::from(base);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join("wp-maintenance")
}

/// Returns the path to sites.conf.
/// Uses WP_MAINT_DIR env var if set, otherwise ~/wp-maintenance/config/sites.conf.
pub fn sites_conf_path() -> PathBuf {
    wp_maint_base_dir().join("config").join("sites.conf")
}

/// Parse sites.conf and return all configured sites.
pub fn parse_sites_conf() -> Result<Vec<SiteInfo>, String> {
    let path = sites_conf_path();
    let content = std::fs::read_to_string(&path)
        .map_err(|e| format!("Cannot read {}: {}", path.display(), e))?;

    let mut site_ids: Vec<String> = Vec::new();
    let mut vars: HashMap<String, String> = HashMap::new();

    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }

        if line.starts_with("SITE_IDS=(") {
            // Parse bash array: SITE_IDS=("client-a" "client-b" ...)
            let inner = line
                .trim_start_matches("SITE_IDS=(")
                .trim_end_matches(')');
            for token in inner.split_whitespace() {
                let id = token.trim_matches('"');
                if !id.is_empty() {
                    site_ids.push(id.to_string());
                }
            }
        } else if let Some(eq_pos) = line.find('=') {
            let key = line[..eq_pos].to_string();
            let raw_value = &line[eq_pos + 1..];
            // Strip surrounding quotes if present
            let value = raw_value
                .trim_matches('"')
                .to_string();
            vars.insert(key, value);
        }
    }

    let mut sites = Vec::new();
    for id in &site_ids {
        let norm = id.replace('-', "_");

        let get = |field: &str| -> String {
            vars.get(&format!("SITE_{}_{}", norm, field))
                .cloned()
                .unwrap_or_default()
        };
        let get_opt = |field: &str| -> Option<String> {
            vars.get(&format!("SITE_{}_{}", norm, field))
                .filter(|v| !v.is_empty())
                .cloned()
        };
        let get_bool = |field: &str| -> bool {
            vars.get(&format!("SITE_{}_{}", norm, field))
                .map(|v| v.as_str() == "true")
                .unwrap_or(false)
        };

        sites.push(SiteInfo {
            id: id.clone(),
            name: get("NAME"),
            host: get("HOST"),
            user: get("USER"),
            port: get("PORT"),
            key_path: get_opt("KEY"),
            wp_path: get("WP_PATH"),
            wp_cli_path: get_opt("WP_CLI"),
            domain: get("DOMAIN"),
            client_email: get("CLIENT_EMAIL"),
            allow_root: get_bool("ALLOW_ROOT"),
            backup_enabled: get_bool("BACKUP_ENABLED"),
            cache_clear_enabled: get_bool("CACHE_CLEAR_ENABLED"),
        });
    }

    Ok(sites)
}

/// Validate required fields of a SiteInfo.
pub fn validate_site(site: &SiteInfo) -> Result<(), String> {
    if site.id.trim().is_empty() {
        return Err("L'identifiant (id) est requis.".into());
    }
    if site.name.trim().is_empty() {
        return Err("Le nom du site est requis.".into());
    }
    if site.host.trim().is_empty() {
        return Err("L'hôte SSH est requis.".into());
    }
    if site.user.trim().is_empty() {
        return Err("L'utilisateur SSH est requis.".into());
    }
    if site.port.trim().is_empty() {
        return Err("Le port SSH est requis.".into());
    }
    if site.wp_path.trim().is_empty() {
        return Err("Le chemin WordPress est requis.".into());
    }
    if site.domain.trim().is_empty() {
        return Err("Le domaine est requis.".into());
    }
    if site.client_email.trim().is_empty() {
        return Err("L'email client est requis.".into());
    }
    Ok(())
}

/// Regenerate sites.conf from the given list of sites.
/// Preserves the bash-sourceable format compatible with the shell script.
pub fn write_sites_conf(sites: &[SiteInfo]) -> Result<(), String> {
    let path = sites_conf_path();

    // Ensure parent directory exists
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Impossible de créer le dossier config : {}", e))?;
    }

    let mut out = String::from("# shellcheck shell=bash\n\n");

    // Write SITE_IDS array
    out.push_str("SITE_IDS=(");
    for (i, site) in sites.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push('"');
        out.push_str(&site.id);
        out.push('"');
    }
    out.push_str(")\n");

    // Write each site's variables
    for site in sites {
        let norm = site.id.replace('-', "_");
        out.push('\n');
        out.push_str(&format!("SITE_{}_NAME=\"{}\"\n", norm, site.name));
        out.push_str(&format!("SITE_{}_HOST=\"{}\"\n", norm, site.host));
        out.push_str(&format!("SITE_{}_USER=\"{}\"\n", norm, site.user));
        out.push_str(&format!("SITE_{}_PORT=\"{}\"\n", norm, site.port));
        out.push_str(&format!(
            "SITE_{}_KEY=\"{}\"\n",
            norm,
            site.key_path.as_deref().unwrap_or("")
        ));
        if let Some(wp_cli) = &site.wp_cli_path {
            if !wp_cli.is_empty() {
                out.push_str(&format!("SITE_{}_WP_CLI=\"{}\"\n", norm, wp_cli));
            }
        }
        out.push_str(&format!("SITE_{}_WP_PATH=\"{}\"\n", norm, site.wp_path));
        out.push_str(&format!("SITE_{}_DOMAIN=\"{}\"\n", norm, site.domain));
        out.push_str(&format!(
            "SITE_{}_CLIENT_EMAIL=\"{}\"\n",
            norm, site.client_email
        ));
        out.push_str(&format!(
            "SITE_{}_ALLOW_ROOT=\"{}\"\n",
            norm, site.allow_root
        ));
        out.push_str(&format!(
            "SITE_{}_BACKUP_ENABLED=\"{}\"\n",
            norm, site.backup_enabled
        ));
        out.push_str(&format!(
            "SITE_{}_CACHE_CLEAR_ENABLED=\"{}\"\n",
            norm, site.cache_clear_enabled
        ));
    }

    std::fs::write(&path, &out)
        .map_err(|e| format!("Impossible d'écrire {} : {}", path.display(), e))
}

/// Add a new site. Fails if the id already exists.
pub fn add_site(site: SiteInfo) -> Result<(), String> {
    validate_site(&site)?;
    let mut sites = parse_sites_conf()?;
    if sites.iter().any(|s| s.id == site.id) {
        return Err(format!("Un site avec l'id '{}' existe déjà.", site.id));
    }
    sites.push(site);
    write_sites_conf(&sites)
}

/// Update an existing site by id. Fails if the id is not found.
pub fn update_site(site_id: &str, site: SiteInfo) -> Result<(), String> {
    validate_site(&site)?;
    let mut sites = parse_sites_conf()?;
    let pos = sites
        .iter()
        .position(|s| s.id == site_id)
        .ok_or_else(|| format!("Site '{}' introuvable.", site_id))?;
    sites[pos] = site;
    write_sites_conf(&sites)
}

/// Delete a site by id. Fails if the id is not found.
pub fn delete_site(site_id: &str) -> Result<(), String> {
    let mut sites = parse_sites_conf()?;
    let before = sites.len();
    sites.retain(|s| s.id != site_id);
    if sites.len() == before {
        return Err(format!("Site '{}' introuvable.", site_id));
    }
    write_sites_conf(&sites)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Serialize all tests that touch the env var + file system.
    static TEST_MUTEX: Mutex<()> = Mutex::new(());

    fn make_test_site(id: &str) -> SiteInfo {
        SiteInfo {
            id: id.to_string(),
            name: format!("Site {}", id),
            host: "example.com".into(),
            user: "admin".into(),
            port: "22".into(),
            key_path: None,
            wp_path: "/var/www/html".into(),
            wp_cli_path: None,
            domain: "https://example.com/".into(),
            client_email: "test@example.com".into(),
            allow_root: false,
            backup_enabled: true,
            cache_clear_enabled: false,
        }
    }

    /// Create a temp dir with a config subdir, set WP_MAINT_DIR, return the dir path.
    fn setup_temp_dir(suffix: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("wp-maint-test-{}", suffix));
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::env::set_var("WP_MAINT_DIR", dir.to_str().unwrap());
        dir
    }

    #[test]
    fn test_parse_sites_conf() {
        let _guard = TEST_MUTEX.lock().unwrap();
        // Fictitious fixture, a copy of config/sites.conf.example
        std::env::set_var(
            "WP_MAINT_DIR",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures"),
        );
        let sites = parse_sites_conf().expect("should parse sites.conf");
        assert_eq!(sites.len(), 3, "should parse all 3 sites");

        let first = &sites[0];
        assert_eq!(first.id, "client-a");
        assert_eq!(first.name, "Studio Exemple");
        assert_eq!(first.host, "ssh.example.com");
        assert_eq!(first.user, "studio-exemple");
        assert_eq!(first.port, "22");
        assert!(first.backup_enabled);
        assert!(!first.cache_clear_enabled);

        // client-d has a custom WP_CLI path
        let client_d = sites.iter().find(|s| s.id == "client-d").unwrap();
        assert_eq!(client_d.wp_cli_path, Some("/home/asso/bin/wp".to_string()));
    }

    #[test]
    fn test_write_and_read_roundtrip() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let tmpdir = setup_temp_dir("write-read");

        let sites = vec![
            make_test_site("site-a"),
            SiteInfo {
                id: "site-b".into(),
                name: "Site B".into(),
                host: "b.example.com".into(),
                user: "user-b".into(),
                port: "2222".into(),
                key_path: Some("/home/user/.ssh/id_rsa".into()),
                wp_path: "/var/www/b".into(),
                wp_cli_path: Some("/usr/local/bin/wp".into()),
                domain: "https://b.example.com/".into(),
                client_email: "b@example.com".into(),
                allow_root: true,
                backup_enabled: false,
                cache_clear_enabled: true,
            },
        ];

        write_sites_conf(&sites).expect("write should succeed");
        let parsed = parse_sites_conf().expect("read should succeed");

        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, "site-a");
        assert_eq!(parsed[0].name, "Site site-a");
        assert_eq!(parsed[1].id, "site-b");
        assert_eq!(parsed[1].key_path, Some("/home/user/.ssh/id_rsa".into()));
        assert_eq!(parsed[1].wp_cli_path, Some("/usr/local/bin/wp".into()));
        assert!(parsed[1].allow_root);
        assert!(!parsed[1].backup_enabled);
        assert!(parsed[1].cache_clear_enabled);

        std::fs::remove_dir_all(tmpdir).ok();
    }

    #[test]
    fn test_add_site() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let tmpdir = setup_temp_dir("add-site");

        // Write an initial empty config
        write_sites_conf(&[]).expect("initial write");

        let site = make_test_site("new-site");
        add_site(site).expect("add_site should succeed");

        let sites = parse_sites_conf().unwrap();
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].id, "new-site");

        std::fs::remove_dir_all(tmpdir).ok();
    }

    #[test]
    fn test_add_site_duplicate_id_fails() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let tmpdir = setup_temp_dir("add-dup");

        write_sites_conf(&[make_test_site("dup-site")]).unwrap();

        let err = add_site(make_test_site("dup-site")).unwrap_err();
        assert!(err.contains("dup-site"), "error should mention the id");

        std::fs::remove_dir_all(tmpdir).ok();
    }

    #[test]
    fn test_update_site() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let tmpdir = setup_temp_dir("update-site");

        write_sites_conf(&[make_test_site("my-site")]).unwrap();

        let mut updated = make_test_site("my-site");
        updated.name = "Updated Name".into();
        updated.host = "updated.example.com".into();

        update_site("my-site", updated).expect("update_site should succeed");

        let sites = parse_sites_conf().unwrap();
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].name, "Updated Name");
        assert_eq!(sites[0].host, "updated.example.com");

        std::fs::remove_dir_all(tmpdir).ok();
    }

    #[test]
    fn test_update_site_not_found() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let tmpdir = setup_temp_dir("update-notfound");

        write_sites_conf(&[make_test_site("existing")]).unwrap();

        let err = update_site("ghost-site", make_test_site("ghost-site")).unwrap_err();
        assert!(err.contains("ghost-site"));

        std::fs::remove_dir_all(tmpdir).ok();
    }

    #[test]
    fn test_delete_site() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let tmpdir = setup_temp_dir("delete-site");

        write_sites_conf(&[make_test_site("keep"), make_test_site("remove")]).unwrap();

        delete_site("remove").expect("delete should succeed");

        let sites = parse_sites_conf().unwrap();
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].id, "keep");

        std::fs::remove_dir_all(tmpdir).ok();
    }

    #[test]
    fn test_delete_site_not_found() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let tmpdir = setup_temp_dir("delete-notfound");

        write_sites_conf(&[make_test_site("existing")]).unwrap();

        let err = delete_site("ghost").unwrap_err();
        assert!(err.contains("ghost"));

        std::fs::remove_dir_all(tmpdir).ok();
    }

    #[test]
    fn test_validate_required_fields() {
        let mut site = make_test_site("valid");

        assert!(validate_site(&site).is_ok());

        site.id = "".into();
        assert!(validate_site(&site).is_err());
        site.id = "valid".into();

        site.name = "".into();
        assert!(validate_site(&site).is_err());
        site.name = "Name".into();

        site.host = "".into();
        assert!(validate_site(&site).is_err());
        site.host = "host.com".into();

        site.wp_path = "".into();
        assert!(validate_site(&site).is_err());
        site.wp_path = "/var/www".into();

        site.domain = "".into();
        assert!(validate_site(&site).is_err());
        site.domain = "https://example.com/".into();

        site.client_email = "".into();
        assert!(validate_site(&site).is_err());
    }
}
