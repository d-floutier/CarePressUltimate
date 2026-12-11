use russh::client;
use russh::keys::agent::client::AgentClient;
use russh::keys::{self, known_hosts, ssh_key, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::ChannelMsg;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::runtime::Runtime;

use crate::run::{RemoteWp, WpOutput, Written};
use crate::sites::SiteInfo;

/// Shell-quote a string using single quotes.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Build the remote WP-CLI command for a given subcommand string (without leading "wp ").
fn build_wp_cmd(site: &SiteInfo, subcommand: &str) -> String {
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

/// How long to wait for the TCP connection and SSH handshake.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a command may stay silent before it is abandoned.
const READ_TIMEOUT: Duration = Duration::from_secs(120);

/// Check the server's host key against a `known_hosts` file, as OpenSSH
/// does with `StrictHostKeyChecking yes`: an unknown host or a changed key
/// is refused.
fn verify_host_key(
    host: &str,
    port: u16,
    key: &ssh_key::PublicKey,
    known_hosts: &Path,
) -> Result<(), String> {
    let first_connect_hint = if port == 22 {
        format!("ssh {}", host)
    } else {
        format!("ssh -p {} {}", port, host)
    };
    match known_hosts::check_known_hosts_path(host, port, key, known_hosts) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!(
            "Serveur inconnu : {} n'est pas dans {}. Connectez-vous une première fois \
             depuis le Terminal ({}) pour vérifier et enregistrer son empreinte.",
            host,
            known_hosts.display(),
            first_connect_hint
        )),
        Err(russh::keys::Error::KeyChanged { line }) => Err(format!(
            "ALERTE : la clé du serveur {} ne correspond pas à celle enregistrée \
             ({}, ligne {}). Connexion refusée. Vérifiez auprès de l'hébergeur \
             avant de mettre à jour known_hosts.",
            host,
            known_hosts.display(),
            line
        )),
        Err(e) => Err(format!(
            "Impossible de lire {} : {}",
            known_hosts.display(),
            e
        )),
    }
}

fn default_known_hosts() -> Result<PathBuf, String> {
    std::env::home_dir()
        .map(|home| home.join(".ssh").join("known_hosts"))
        .ok_or_else(|| "Dossier personnel introuvable : impossible de lire known_hosts.".into())
}

/// The russh client handler: it only decides whether to trust the server.
/// A refusal's reason is kept, since russh only reports "unknown key".
struct HostKeyCheck {
    host: String,
    port: u16,
    known_hosts: PathBuf,
    refusal: Arc<Mutex<Option<String>>>,
}

impl client::Handler for HostKeyCheck {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let verdict = match server_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                verify_host_key(&self.host, self.port, key, &self.known_hosts)
            }
            PublicKeyOrCertificate::Certificate(_) => {
                Err("Le serveur présente un certificat d'hôte, non pris en charge.".into())
            }
        };
        match verdict {
            Ok(()) => Ok(true),
            Err(reason) => {
                *self.refusal.lock().unwrap() = Some(reason);
                Ok(false)
            }
        }
    }
}

type Session = client::Handle<HostKeyCheck>;

fn parse_port(port: &str) -> Result<u16, String> {
    port.trim()
        .parse()
        .map_err(|_| format!("Port SSH invalide : {:?}", port))
}

/// Establish an authenticated SSH session for the given site. The key
/// exchange prefers mlkem768x25519-sha256 (post-quantum hybrid), then
/// curve25519-sha256.
async fn connect(site: &SiteInfo) -> Result<Session, String> {
    let port = parse_port(&site.port)?;
    let addr_str = format!("{}:{}", site.host, port);
    let refusal = Arc::new(Mutex::new(None));
    let handler = HostKeyCheck {
        host: site.host.clone(),
        port,
        known_hosts: default_known_hosts()?,
        refusal: refusal.clone(),
    };

    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr_str))
        .await
        .map_err(|_| format!("Délai dépassé pour la connexion TCP vers {}", addr_str))?
        .map_err(|e| format!("Échec de connexion TCP vers {} : {}", addr_str, e))?;
    tcp.set_nodelay(true).ok();

    let config = Arc::new(client::Config::default());
    let mut sess = tokio::time::timeout(CONNECT_TIMEOUT, client::connect_stream(config, tcp, handler))
        .await
        .map_err(|_| "Échec du handshake SSH : délai dépassé".to_string())?
        .map_err(|e| match refusal.lock().unwrap().take() {
            Some(reason) => reason,
            None => format!("Échec du handshake SSH : {}", e),
        })?;

    // RSA keys need the server's preferred signature hash; others ignore it.
    let rsa_hash = sess
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten();

    if let Some(key_path) = &site.key_path {
        let key = keys::load_secret_key(key_path, None).map_err(|e| match e {
            keys::Error::KeyIsEncrypted => format!(
                "La clé {} est protégée par une phrase de passe. Ajoutez-la à l'agent SSH \
                 (ssh-add --apple-use-keychain {}) et videz le champ « Clé SSH » du site.",
                key_path, key_path
            ),
            e => format!("Impossible de lire la clé SSH {} : {}", key_path, e),
        })?;
        let auth = sess
            .authenticate_publickey(
                &site.user,
                PrivateKeyWithHashAlg::new(Arc::new(key), rsa_hash),
            )
            .await
            .map_err(|e| format!("Authentification par clé SSH échouée : {}", e))?;
        if !auth.success() {
            return Err("Authentification par clé SSH échouée : clé refusée par le serveur.".into());
        }
    } else {
        let mut agent = AgentClient::connect_env()
            .await
            .map_err(|e| format!("Impossible de se connecter à l'agent SSH : {}", e))?;
        let identities = agent
            .request_identities()
            .await
            .map_err(|e| format!("Impossible de lister les identités SSH : {}", e))?;

        if identities.is_empty() {
            return Err(
                "Aucune identité dans l'agent SSH. Lancez ssh-add pour ajouter votre clé.".into(),
            );
        }

        let mut authenticated = false;
        for identity in &identities {
            let key = identity.public_key().into_owned();
            let auth = sess
                .authenticate_publickey_with(&site.user, key, rsa_hash, &mut agent)
                .await;
            if matches!(auth, Ok(ref r) if r.success()) {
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

    Ok(sess)
}

/// Execute a command on an already-authenticated SSH session.
/// Returns (stdout, exit_status); exit_status is -1 when the server sent none.
async fn exec_remote(sess: &Session, cmd: &str) -> Result<(String, i32), String> {
    let mut channel = sess
        .channel_open_session()
        .await
        .map_err(|e| format!("Impossible de créer le canal SSH : {}", e))?;

    channel
        .exec(true, cmd)
        .await
        .map_err(|e| format!("Impossible d'exécuter la commande SSH : {}", e))?;

    let mut stdout = Vec::new();
    let mut exit_status = -1;
    loop {
        let msg = tokio::time::timeout(READ_TIMEOUT, channel.wait())
            .await
            .map_err(|_| "Impossible de lire la sortie SSH : délai dépassé".to_string())?;
        match msg {
            Some(ChannelMsg::Data { data }) => stdout.extend_from_slice(&data),
            Some(ChannelMsg::ExitStatus { exit_status: code }) => exit_status = code as i32,
            Some(_) => {}
            None => break,
        }
    }

    Ok((String::from_utf8_lossy(&stdout).into_owned(), exit_status))
}

/// The SSH adapter of `RemoteWp`: WP-CLI on the Site's server, run in its
/// WordPress directory with its WP-CLI binary and `--allow-root` setting.
/// Callers are synchronous (blocking threads), so it drives russh on its
/// own single-threaded runtime.
pub struct SshWp {
    site: SiteInfo,
    runtime: Runtime,
    session: Option<Session>,
}

impl SshWp {
    pub fn new(site: SiteInfo) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime tokio pour SSH");
        SshWp {
            site,
            runtime,
            session: None,
        }
    }
}

impl RemoteWp for SshWp {
    /// Supports both key-file authentication and SSH agent authentication,
    /// then checks the server answers `echo CONNECTED`.
    fn connect(&mut self) -> Result<(), String> {
        let site = &self.site;
        let sess = self.runtime.block_on(async {
            let sess = connect(site).await?;
            let (output, _) = exec_remote(&sess, "echo CONNECTED")
                .await
                .map_err(|e| format!("Échec du test SSH : {}", e))?;
            let trimmed = output.trim();
            if !trimmed.ends_with("CONNECTED") {
                return Err(format!("Réponse SSH inattendue : {:?}", trimmed));
            }
            Ok(sess)
        })?;
        self.session = Some(sess);
        Ok(())
    }

    fn read(&mut self, subcommand: &str) -> Result<WpOutput, String> {
        self.wp(subcommand)
    }

    fn write(&mut self, subcommand: &str) -> Result<Written, String> {
        self.wp(subcommand).map(Written::Sent)
    }
}

impl SshWp {
    fn wp(&self, subcommand: &str) -> Result<WpOutput, String> {
        let sess = self
            .session
            .as_ref()
            .ok_or_else(|| "Aucune connexion SSH ouverte.".to_string())?;
        let cmd = build_wp_cmd(&self.site, subcommand);
        let (stdout, code) = self.runtime.block_on(exec_remote(sess, &cmd))?;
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
    fn build_wp_cmd_shell_quotes_path() {
        let site = make_site(false, false, false, None);
        let cmd = build_wp_cmd(&site, "core version");
        assert!(cmd.contains("'/var/www/html'"));
        assert!(cmd.contains("wp core version"));
    }

    const KEY_A: &str =
        "AAAAC3NzaC1lZDI1NTE5AAAAIFZpgNsd/0gUJc1eXalQojDP7f+7lkj8GL+XDTevxb29";
    const KEY_B: &str =
        "AAAAC3NzaC1lZDI1NTE5AAAAIPDk9RyrrSvomwyTSvRBly1mLxTDPsrpWgt6SCxXCnF0";

    fn ed25519(b64: &str) -> ssh_key::PublicKey {
        ssh_key::PublicKey::from_openssh(&format!("ssh-ed25519 {}", b64)).unwrap()
    }

    /// A known_hosts file with the given content, in its own temp folder.
    fn known_hosts(name: &str, content: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("carepress-ssh-{}-{}", name, std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("known_hosts");
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn host_key_recorded_is_accepted() {
        let kh = known_hosts("ok", &format!("ssh.example.com ssh-ed25519 {}\n", KEY_A));
        assert!(verify_host_key("ssh.example.com", 22, &ed25519(KEY_A), &kh).is_ok());
    }

    #[test]
    fn host_key_on_custom_port_is_matched_with_brackets() {
        let kh = known_hosts("port", &format!("[ssh.example.com]:2222 ssh-ed25519 {}\n", KEY_A));
        assert!(verify_host_key("ssh.example.com", 2222, &ed25519(KEY_A), &kh).is_ok());
        assert!(verify_host_key("ssh.example.com", 22, &ed25519(KEY_A), &kh).is_err());
    }

    #[test]
    fn unknown_host_is_refused_with_first_connect_hint() {
        let kh = known_hosts("unknown", &format!("other.example.com ssh-ed25519 {}\n", KEY_A));
        let err = verify_host_key("ssh.example.com", 2222, &ed25519(KEY_A), &kh).unwrap_err();
        assert!(err.contains("Serveur inconnu"));
        assert!(err.contains("ssh -p 2222 ssh.example.com"));
    }

    #[test]
    fn changed_host_key_is_refused() {
        let kh = known_hosts("changed", &format!("ssh.example.com ssh-ed25519 {}\n", KEY_A));
        let err = verify_host_key("ssh.example.com", 22, &ed25519(KEY_B), &kh).unwrap_err();
        assert!(err.contains("ALERTE"));
        assert!(err.contains("ligne 1"));
    }

    #[test]
    fn missing_known_hosts_means_unknown_host() {
        let kh = std::env::temp_dir().join("carepress-ssh-absent/known_hosts");
        let err = verify_host_key("ssh.example.com", 22, &ed25519(KEY_A), &kh).unwrap_err();
        assert!(err.contains("Serveur inconnu"));
    }

    /// End-to-end check against a real sshd, e.g. one limited to
    /// `KexAlgorithms mlkem768x25519-sha256`. Run with:
    /// `CAREPRESS_E2E_PORT=2299 CAREPRESS_E2E_KEY=/path/key HOME=/dir/with/.ssh/known_hosts
    ///  cargo test e2e -- --ignored`
    #[test]
    #[ignore]
    fn e2e_connect_and_exec() {
        let port = std::env::var("CAREPRESS_E2E_PORT").expect("CAREPRESS_E2E_PORT");
        let mut site = make_site(false, false, false, None);
        site.host = std::env::var("CAREPRESS_E2E_HOST").unwrap_or("127.0.0.1".into());
        site.port = port;
        site.user = std::env::var("USER").unwrap();
        site.key_path = std::env::var("CAREPRESS_E2E_KEY").ok();

        let mut remote = SshWp::new(site);
        remote.connect().expect("connexion SSH");
        let session = remote.session.as_ref().unwrap();
        let (out, code) = remote
            .runtime
            .block_on(exec_remote(session, "echo hello; echo err >&2; exit 3"))
            .unwrap();
        assert_eq!(out, "hello\n");
        assert_eq!(code, 3);
    }

    #[test]
    fn port_must_be_a_number() {
        assert_eq!(parse_port(" 22 "), Ok(22));
        assert!(parse_port("ssh").is_err());
    }

    #[test]
    fn build_wp_cmd_with_allow_root() {
        let site = make_site(false, false, true, None);
        let cmd = build_wp_cmd(&site, "plugin update --all");
        assert!(cmd.ends_with("--allow-root"));
    }
}
