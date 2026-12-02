import { useState, useEffect } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import type { SiteInfo } from "../types";
import "./SiteFormModal.css";

interface Props {
  site?: SiteInfo;
  onClose: () => void;
  onSave: (site: SiteInfo) => void;
}

const EMPTY: SiteInfo = {
  id: "",
  name: "",
  host: "",
  user: "",
  port: "22",
  key_path: null,
  wp_path: "",
  wp_cli_path: null,
  domain: "",
  client_email: "",
  allow_root: false,
  backup_enabled: true,
  cache_clear_enabled: false,
};

export function SiteFormModal({ site, onClose, onSave }: Props) {
  const isEdit = site !== undefined;
  const [form, setForm] = useState<SiteInfo>(site ?? EMPTY);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [testStatus, setTestStatus] = useState<{ ok: boolean; message: string } | null>(null);
  const [testing, setTesting] = useState(false);

  // Keep the form in sync if the site prop changes
  useEffect(() => {
    setForm(site ?? EMPTY);
    setError(null);
    setTestStatus(null);
  }, [site]);

  function set<K extends keyof SiteInfo>(key: K, value: SiteInfo[K]) {
    setForm((prev) => ({ ...prev, [key]: value }));
  }

  async function handleTestConnection() {
    setTesting(true);
    setTestStatus(null);
    try {
      const msg = await invoke<string>("test_connection", { site: form });
      setTestStatus({ ok: true, message: msg });
    } catch (e) {
      setTestStatus({ ok: false, message: String(e) });
    } finally {
      setTesting(false);
    }
  }

  async function handlePickKey() {
    const selected = await open({
      title: "Sélectionner la clé SSH",
      multiple: false,
      directory: false,
    });
    if (typeof selected === "string" && selected) {
      set("key_path", selected);
    }
  }

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    setSaving(true);
    setError(null);
    try {
      // Normalize: empty strings → null for optional fields
      const payload: SiteInfo = {
        ...form,
        id: form.id.trim(),
        name: form.name.trim(),
        host: form.host.trim(),
        user: form.user.trim(),
        port: form.port.trim(),
        wp_path: form.wp_path.trim(),
        domain: form.domain.trim(),
        client_email: form.client_email.trim(),
        key_path: form.key_path?.trim() || null,
        wp_cli_path: form.wp_cli_path?.trim() || null,
      };
      onSave(payload);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="modal-backdrop" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal" role="dialog" aria-modal="true">
        <div className="modal-header">
          <h2 className="modal-title">
            {isEdit ? `Modifier — ${site!.name}` : "Ajouter un site"}
          </h2>
          <button className="modal-close" onClick={onClose} aria-label="Fermer">
            ×
          </button>
        </div>

        <form className="modal-body" onSubmit={handleSubmit}>
          {error && <p className="form-error">{error}</p>}

          <section className="form-section">
            <h3 className="form-section-title">Identification</h3>

            <div className="form-row">
              <label className="form-label" htmlFor="f-id">
                Identifiant <span className="required">*</span>
              </label>
              <input
                id="f-id"
                className="form-input"
                type="text"
                value={form.id}
                onChange={(e) => set("id", e.target.value)}
                disabled={isEdit}
                placeholder="client-a"
                required
              />
              {isEdit && (
                <p className="form-hint">L'identifiant ne peut pas être modifié.</p>
              )}
            </div>

            <div className="form-row">
              <label className="form-label" htmlFor="f-name">
                Nom <span className="required">*</span>
              </label>
              <input
                id="f-name"
                className="form-input"
                type="text"
                value={form.name}
                onChange={(e) => set("name", e.target.value)}
                placeholder="Mon Client"
                required
              />
            </div>

            <div className="form-row">
              <label className="form-label" htmlFor="f-domain">
                Domaine <span className="required">*</span>
              </label>
              <input
                id="f-domain"
                className="form-input"
                type="url"
                value={form.domain}
                onChange={(e) => set("domain", e.target.value)}
                placeholder="https://example.com/"
                required
              />
            </div>

            <div className="form-row">
              <label className="form-label" htmlFor="f-email">
                Email client <span className="required">*</span>
              </label>
              <input
                id="f-email"
                className="form-input"
                type="email"
                value={form.client_email}
                onChange={(e) => set("client_email", e.target.value)}
                placeholder="client@example.com"
                required
              />
            </div>
          </section>

          <section className="form-section">
            <h3 className="form-section-title">Connexion SSH</h3>

            <div className="form-row">
              <label className="form-label" htmlFor="f-host">
                Hôte <span className="required">*</span>
              </label>
              <input
                id="f-host"
                className="form-input"
                type="text"
                value={form.host}
                onChange={(e) => set("host", e.target.value)}
                placeholder="ssh.example.com"
                required
              />
            </div>

            <div className="form-row form-row-split">
              <div className="form-col">
                <label className="form-label" htmlFor="f-user">
                  Utilisateur <span className="required">*</span>
                </label>
                <input
                  id="f-user"
                  className="form-input"
                  type="text"
                  value={form.user}
                  onChange={(e) => set("user", e.target.value)}
                  placeholder="username"
                  required
                />
              </div>
              <div className="form-col form-col-small">
                <label className="form-label" htmlFor="f-port">
                  Port <span className="required">*</span>
                </label>
                <input
                  id="f-port"
                  className="form-input"
                  type="text"
                  value={form.port}
                  onChange={(e) => set("port", e.target.value)}
                  placeholder="22"
                  required
                />
              </div>
            </div>

            <div className="form-row">
              <label className="form-label" htmlFor="f-key">
                Clé SSH <span className="optional">(optionnel)</span>
              </label>
              <div className="form-file-row">
                <input
                  id="f-key"
                  className="form-input"
                  type="text"
                  value={form.key_path ?? ""}
                  onChange={(e) => set("key_path", e.target.value || null)}
                  placeholder="/home/user/.ssh/id_rsa"
                />
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={handlePickKey}
                >
                  Parcourir…
                </button>
              </div>
              <p className="form-hint">Laisser vide pour utiliser l'agent SSH système.</p>
            </div>

            <div className="form-row form-row-toggle">
              <label className="form-label" htmlFor="f-allow-root">
                Autoriser root
              </label>
              <input
                id="f-allow-root"
                type="checkbox"
                className="form-toggle"
                checked={form.allow_root}
                onChange={(e) => set("allow_root", e.target.checked)}
              />
            </div>

            <div className="form-row form-test-connection">
              <button
                type="button"
                className="btn btn-secondary"
                onClick={handleTestConnection}
                disabled={testing || !form.host || !form.user || !form.port}
              >
                {testing ? "Test en cours…" : "Tester la connexion"}
              </button>
              {testStatus && (
                <span className={`test-status ${testStatus.ok ? "test-ok" : "test-fail"}`}>
                  {testStatus.message}
                </span>
              )}
            </div>
          </section>

          <section className="form-section">
            <h3 className="form-section-title">WordPress</h3>

            <div className="form-row">
              <label className="form-label" htmlFor="f-wp-path">
                Chemin WP <span className="required">*</span>
              </label>
              <input
                id="f-wp-path"
                className="form-input"
                type="text"
                value={form.wp_path}
                onChange={(e) => set("wp_path", e.target.value)}
                placeholder="/var/www/html"
                required
              />
            </div>

            <div className="form-row">
              <label className="form-label" htmlFor="f-wp-cli">
                Chemin WP-CLI <span className="optional">(optionnel)</span>
              </label>
              <input
                id="f-wp-cli"
                className="form-input"
                type="text"
                value={form.wp_cli_path ?? ""}
                onChange={(e) => set("wp_cli_path", e.target.value || null)}
                placeholder="/usr/local/bin/wp"
              />
              <p className="form-hint">Laisser vide pour utiliser `wp` depuis le PATH.</p>
            </div>
          </section>

          <section className="form-section">
            <h3 className="form-section-title">Options</h3>

            <div className="form-row form-row-toggle">
              <label className="form-label" htmlFor="f-backup">
                Sauvegarde UpdraftPlus
              </label>
              <input
                id="f-backup"
                type="checkbox"
                className="form-toggle"
                checked={form.backup_enabled}
                onChange={(e) => set("backup_enabled", e.target.checked)}
              />
            </div>

            <div className="form-row form-row-toggle">
              <label className="form-label" htmlFor="f-cache">
                Purge cache WP Rocket
              </label>
              <input
                id="f-cache"
                type="checkbox"
                className="form-toggle"
                checked={form.cache_clear_enabled}
                onChange={(e) => set("cache_clear_enabled", e.target.checked)}
              />
            </div>
          </section>

          <div className="modal-footer">
            <button type="button" className="btn btn-secondary" onClick={onClose}>
              Annuler
            </button>
            <button type="submit" className="btn btn-primary" disabled={saving}>
              {saving ? "Enregistrement…" : isEdit ? "Mettre à jour" : "Ajouter"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
