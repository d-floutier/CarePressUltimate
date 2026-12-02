use ssh2::Session;
use std::io::Read;
use std::net::ToSocketAddrs;
use std::net::TcpStream;
use std::time::Duration;

use crate::run::{RemoteWp, WpOutput};
use crate::sites::SiteInfo;

/// Shell-quote a string using single quotes.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Build the remote WP-CLI command for a given subcommand string (without leading "wp ").
pub fn build_wp_cmd(site: &SiteInfo, subcommand: &str) -> String {
    let wp_cli = site.wp_cli_path.as_deref().unwrap_or("wp");
    let allow_root = if site.allow_root { " --allow-root" } else { "" };
    format!(
        "cd {} && {} {}{}",
        shell_quote(&site.wp_path),
        wp_cli,
        subcommand,
        allow_root
    )
}

/// Generate the dry-run text listing all SSH commands that would be executed.
/// No SSH connection is made.
pub fn dry_run_output(site: &SiteInfo) -> String {
    let ssh_cmd = match &site.key_path {
        Some(key) => format!(
            "ssh -i {} -p {} -o ConnectTimeout=15 {}@{}",
            key, site.port, site.user, site.host
        ),
        None => format!(
            "ssh -p {} -o ConnectTimeout=15 {}@{}",
            site.port, site.user, site.host
        ),
    };

    let mut lines: Vec<String> = vec![
        format!("=== Dry run for {} ===", site.id),
        String::new(),
        "SSH:".into(),
        ssh_cmd,
        String::new(),
        "Checks:".into(),
        build_wp_cmd(site, "core version"),
        build_wp_cmd(site, "plugin list --format=json"),
        build_wp_cmd(site, "theme list --format=json"),
        String::new(),
    ];

    if site.backup_enabled {
        lines.push("Backup:".into());
        lines.push(build_wp_cmd(site, "updraftplus backup"));
        lines.push(String::new());
    }

    lines.push("Updates:".into());
    lines.push(build_wp_cmd(site, "core update"));
    lines.push(build_wp_cmd(site, "plugin update --all"));
    lines.push(build_wp_cmd(site, "theme update --all"));
    lines.push(build_wp_cmd(site, "language core update"));
    lines.push(build_wp_cmd(site, "language plugin update --all"));
    lines.push(build_wp_cmd(site, "language theme update --all"));
    lines.push(String::new());

    if site.cache_clear_enabled {
        lines.push("Cache:".into());
        lines.push(build_wp_cmd(site, "rocket clean --confirm"));
        lines.push(String::new());
    }

    lines.join("\n")
}

/// Establish an authenticated SSH session for the given site.
/// Returns the session ready for use.
fn connect(site: &SiteInfo) -> Result<Session, String> {
    let addr_str = format!("{}:{}", site.host, site.port);

    let sock_addr = addr_str
        .to_socket_addrs()
        .map_err(|e| format!("Impossible de résoudre {} : {}", addr_str, e))?
        .next()
        .ok_or_else(|| format!("Aucune adresse trouvée pour {}", addr_str))?;

    let tcp = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(15))
        .map_err(|e| format!("Échec de connexion TCP vers {} : {}", addr_str, e))?;

    tcp.set_read_timeout(Some(Duration::from_secs(120)))
        .map_err(|e| format!("Impossible de configurer le timeout de lecture : {}", e))?;

    let mut sess =
        Session::new().map_err(|e| format!("Impossible de créer la session SSH : {}", e))?;

    sess.set_tcp_stream(tcp);
    sess.handshake()
        .map_err(|e| format!("Échec du handshake SSH : {}", e))?;

    if let Some(key_path) = &site.key_path {
        sess.userauth_pubkey_file(&site.user, None, std::path::Path::new(key_path), None)
            .map_err(|e| format!("Authentification par clé SSH échouée : {}", e))?;
    } else {
        let mut agent = sess
            .agent()
            .map_err(|e| format!("Erreur agent SSH : {}", e))?;
        agent
            .connect()
            .map_err(|e| format!("Impossible de se connecter à l'agent SSH : {}", e))?;
        agent
            .list_identities()
            .map_err(|e| format!("Impossible de lister les identités SSH : {}", e))?;

        let identities: Vec<_> = agent
            .identities()
            .map_err(|e| format!("Erreur de lecture des identités SSH : {}", e))?
            .into_iter()
            .collect();

        if identities.is_empty() {
            return Err(
                "Aucune identité dans l'agent SSH. Lancez ssh-add pour ajouter votre clé.".into(),
            );
        }

        let mut authenticated = false;
        for identity in &identities {
            if agent.userauth(&site.user, identity).is_ok() {
                authenticated = true;
                break;
            }
        }

        if !authenticated {
            return Err(
                "Authentification SSH (agent) échouée : aucune clé acceptée par le serveur."
                    .into(),
            );
        }
    }

    if !sess.authenticated() {
        return Err("Authentification SSH échouée.".into());
    }

    Ok(sess)
}

/// Execute a command on an already-authenticated SSH session.
/// Returns (stdout, exit_status).
fn exec_remote(sess: &Session, cmd: &str) -> Result<(String, i32), String> {
    let mut channel = sess
        .channel_session()
        .map_err(|e| format!("Impossible de créer le canal SSH : {}", e))?;

    channel
        .exec(cmd)
        .map_err(|e| format!("Impossible d'exécuter la commande SSH : {}", e))?;

    let mut output = String::new();
    channel
        .read_to_string(&mut output)
        .map_err(|e| format!("Impossible de lire la sortie SSH : {}", e))?;

    channel.wait_close().ok();

    let exit_status = channel
        .exit_status()
        .map_err(|e| format!("Impossible d'obtenir le code retour SSH : {}", e))?;

    Ok((output, exit_status))
}

/// The SSH adapter of `RemoteWp`: WP-CLI on the Site's server, run in its
/// WordPress directory with its WP-CLI binary and `--allow-root` setting.
pub struct SshWp {
    site: SiteInfo,
    session: Option<Session>,
}

impl SshWp {
    pub fn new(site: SiteInfo) -> Self {
        SshWp { site, session: None }
    }
}

impl RemoteWp for SshWp {
    /// Supports both key-file authentication and SSH agent authentication,
    /// then checks the server answers `echo CONNECTED`.
    fn connect(&mut self) -> Result<(), String> {
        let sess = connect(&self.site)?;
        let (output, _) = exec_remote(&sess, "echo CONNECTED")
            .map_err(|e| format!("Échec du test SSH : {}", e))?;
        let trimmed = output.trim();
        if !trimmed.ends_with("CONNECTED") {
            return Err(format!("Réponse SSH inattendue : {:?}", trimmed));
        }
        self.session = Some(sess);
        Ok(())
    }

    fn wp(&mut self, subcommand: &str) -> Result<WpOutput, String> {
        let sess = self
            .session
            .as_ref()
            .ok_or_else(|| "Aucune connexion SSH ouverte.".to_string())?;
        let (stdout, code) = exec_remote(sess, &build_wp_cmd(&self.site, subcommand))?;
        Ok(WpOutput { stdout, code })
    }
}

/// Check the given site credentials, for the site form's "Tester" button.
pub fn test_connection(site: &SiteInfo) -> Result<String, String> {
    SshWp::new(site.clone()).connect()?;
    Ok("Connexion SSH OK".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sites::SiteInfo;

    fn make_site(backup: bool, cache: bool, allow_root: bool, wp_cli: Option<&str>) -> SiteInfo {
        SiteInfo {
            id: "test-site".into(),
            name: "Test Site".into(),
            host: "ssh.example.com".into(),
            user: "admin".into(),
            port: "22".into(),
            key_path: Some("/home/user/.ssh/id_rsa".into()),
            wp_path: "/var/www/html".into(),
            wp_cli_path: wp_cli.map(String::from),
            domain: "https://example.com/".into(),
            client_email: "test@example.com".into(),
            allow_root,
            backup_enabled: backup,
            cache_clear_enabled: cache,
        }
    }

    #[test]
    fn dry_run_contains_site_id() {
        let site = make_site(true, true, false, None);
        let output = dry_run_output(&site);
        assert!(output.contains("=== Dry run for test-site ==="));
    }

    #[test]
    fn dry_run_contains_ssh_command() {
        let site = make_site(false, false, false, None);
        let output = dry_run_output(&site);
        assert!(output.contains("ssh -i /home/user/.ssh/id_rsa"));
        assert!(output.contains("ssh.example.com"));
    }

    #[test]
    fn dry_run_no_key_uses_agent() {
        let mut site = make_site(false, false, false, None);
        site.key_path = None;
        let output = dry_run_output(&site);
        // Should not have -i flag
        assert!(!output.contains("ssh -i "));
        assert!(output.contains("ssh -p"));
    }

    #[test]
    fn dry_run_includes_backup_when_enabled() {
        let site = make_site(true, false, false, None);
        let output = dry_run_output(&site);
        assert!(output.contains("updraftplus backup"));
    }

    #[test]
    fn dry_run_omits_backup_when_disabled() {
        let site = make_site(false, false, false, None);
        let output = dry_run_output(&site);
        assert!(!output.contains("updraftplus backup"));
    }

    #[test]
    fn dry_run_includes_cache_when_enabled() {
        let site = make_site(false, true, false, None);
        let output = dry_run_output(&site);
        assert!(output.contains("rocket clean --confirm"));
    }

    #[test]
    fn dry_run_omits_cache_when_disabled() {
        let site = make_site(false, false, false, None);
        let output = dry_run_output(&site);
        assert!(!output.contains("rocket clean"));
    }

    #[test]
    fn dry_run_allow_root_appends_flag() {
        let site = make_site(false, false, true, None);
        let output = dry_run_output(&site);
        // Every wp command should have --allow-root
        assert!(output.contains("--allow-root"));
    }

    #[test]
    fn dry_run_custom_wp_cli_path() {
        let site = make_site(false, false, false, Some("/home/user/bin/wp"));
        let output = dry_run_output(&site);
        assert!(output.contains("/home/user/bin/wp"));
    }

    #[test]
    fn build_wp_cmd_shell_quotes_path() {
        let site = make_site(false, false, false, None);
        let cmd = build_wp_cmd(&site, "core version");
        assert!(cmd.contains("'/var/www/html'"));
        assert!(cmd.contains("wp core version"));
    }

    #[test]
    fn build_wp_cmd_with_allow_root() {
        let site = make_site(false, false, true, None);
        let cmd = build_wp_cmd(&site, "plugin update --all");
        assert!(cmd.ends_with("--allow-root"));
    }
}
