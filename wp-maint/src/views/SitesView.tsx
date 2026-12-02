import { useState, useEffect, useCallback } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SiteInfo, RunRecord } from "../types";
import { SiteFormModal } from "../components/SiteFormModal";
import "./SitesView.css";

interface SitesViewProps {
  onDryRun: (siteId: string, siteName: string, output: string) => void;
  onRunMaintenance: (siteId: string, siteName: string) => void;
  runningIds: Set<string>;
  runHistory: Record<string, RunRecord>;
}

export function SitesView({
  onDryRun,
  onRunMaintenance,
  runningIds,
  runHistory,
}: SitesViewProps) {
  const [sites, setSites] = useState<SiteInfo[]>([]);
  const [query, setQuery] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [showAdd, setShowAdd] = useState(false);
  const [editingSite, setEditingSite] = useState<SiteInfo | undefined>();
  const [opError, setOpError] = useState<string | null>(null);
  const [dryRunning, setDryRunning] = useState<string | null>(null);

  const loadSites = useCallback(() => {
    invoke<SiteInfo[]>("list_sites")
      .then(setSites)
      .catch((e) => setError(String(e)));
  }, []);

  useEffect(() => {
    loadSites();
  }, [loadSites]);

  const filtered = sites.filter((site) => {
    const q = query.toLowerCase();
    return (
      site.name.toLowerCase().includes(q) ||
      site.domain.toLowerCase().includes(q)
    );
  });

  async function handleAdd(site: SiteInfo) {
    setOpError(null);
    try {
      await invoke("add_site", { site });
      setShowAdd(false);
      loadSites();
    } catch (e) {
      setOpError(String(e));
      throw e;
    }
  }

  async function handleUpdate(site: SiteInfo) {
    setOpError(null);
    try {
      await invoke("update_site", { siteId: editingSite!.id, site });
      setEditingSite(undefined);
      loadSites();
    } catch (e) {
      setOpError(String(e));
      throw e;
    }
  }

  async function handleDryRun(site: SiteInfo) {
    setDryRunning(site.id);
    setOpError(null);
    try {
      const output = await invoke<string>("dry_run", { siteId: site.id });
      onDryRun(site.id, site.name, output);
    } catch (e) {
      setOpError(String(e));
    } finally {
      setDryRunning(null);
    }
  }

  async function handleDelete(siteId: string, siteName: string) {
    const confirmed = window.confirm(
      `Supprimer le site "${siteName}" ?\n\nCette action est irréversible.`
    );
    if (!confirmed) return;
    setOpError(null);
    try {
      await invoke("delete_site", { siteId });
      loadSites();
    } catch (e) {
      setOpError(String(e));
    }
  }

  return (
    <div className="sites-view">
      <div className="sites-toolbar">
        <h1 className="sites-heading">Sites WordPress</h1>
        <input
          className="sites-search"
          type="search"
          placeholder="Rechercher par nom ou domaine…"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <button
          className="btn btn-primary btn-add"
          onClick={() => setShowAdd(true)}
        >
          + Ajouter
        </button>
      </div>

      {error && <p className="sites-error">Erreur : {error}</p>}
      {opError && <p className="sites-error">{opError}</p>}

      <div className="sites-grid">
        {filtered.map((site) => (
          <SiteCard
            key={site.id}
            site={site}
            onEdit={() => setEditingSite(site)}
            onDelete={() => handleDelete(site.id, site.name)}
            onDryRun={() => handleDryRun(site)}
            onRunMaintenance={() => onRunMaintenance(site.id, site.name)}
            isDryRunning={dryRunning === site.id}
            isMaintenanceRunning={runningIds.has(site.id)}
            lastRun={runHistory[site.id] ?? null}
          />
        ))}
        {filtered.length === 0 && !error && (
          <p className="sites-empty">Aucun site trouvé.</p>
        )}
      </div>

      {showAdd && (
        <SiteFormModal onClose={() => setShowAdd(false)} onSave={handleAdd} />
      )}

      {editingSite && (
        <SiteFormModal
          site={editingSite}
          onClose={() => setEditingSite(undefined)}
          onSave={handleUpdate}
        />
      )}
    </div>
  );
}

// ─────────────────────────────────────────────
// SiteCard
// ─────────────────────────────────────────────

interface SiteCardProps {
  site: SiteInfo;
  onEdit: () => void;
  onDelete: () => void;
  onDryRun: () => void;
  onRunMaintenance: () => void;
  isDryRunning: boolean;
  isMaintenanceRunning: boolean;
  lastRun: RunRecord | null;
}

function SiteCard({
  site,
  onEdit,
  onDelete,
  onDryRun,
  onRunMaintenance,
  isDryRunning,
  isMaintenanceRunning,
  lastRun,
}: SiteCardProps) {
  return (
    <div className={`site-card${isMaintenanceRunning ? " site-card--running" : ""}`}>
      <div className="site-card-header">
        <span className="site-name">{site.name}</span>
        <div className="site-card-header-right">
          {isMaintenanceRunning && (
            <span className="site-running-spinner" title="Maintenance en cours…">
              ⋯
            </span>
          )}
          <span className="site-id">{site.id}</span>
        </div>
      </div>

      <a
        className="site-domain"
        href={site.domain}
        target="_blank"
        rel="noreferrer"
      >
        {site.domain.replace(/^https?:\/\//, "").replace(/\/$/, "")}
      </a>

      <dl className="site-meta">
        <dt>Hôte</dt>
        <dd>
          {site.host}:{site.port}
        </dd>
        <dt>Utilisateur SSH</dt>
        <dd>{site.user}</dd>
        <dt>Chemin WP</dt>
        <dd className="site-path">{site.wp_path}</dd>
      </dl>

      <div className="site-badges">
        {site.backup_enabled && (
          <span className="badge badge-backup">Backup</span>
        )}
        {site.cache_clear_enabled && (
          <span className="badge badge-cache">Cache</span>
        )}
        {site.allow_root && <span className="badge badge-root">Root</span>}
      </div>

      {/* Last run status */}
      {lastRun && (
        <div className={`site-last-run ${lastRun.success ? "site-last-run--ok" : "site-last-run--fail"}`}>
          {lastRun.success ? "✓" : "✗"}{" "}
          {formatTimestamp(lastRun.timestamp)}
        </div>
      )}
      {!lastRun && !isMaintenanceRunning && (
        <div className="site-last-run site-last-run--never">
          Jamais exécuté
        </div>
      )}
      {isMaintenanceRunning && (
        <div className="site-last-run site-last-run--running">
          En cours…
        </div>
      )}

      <div className="site-card-actions">
        <button
          className="btn btn-primary btn-sm"
          onClick={onRunMaintenance}
          disabled={isMaintenanceRunning || isDryRunning}
          title="Lancer la maintenance complète"
        >
          {isMaintenanceRunning ? "En cours…" : "Maintenance"}
        </button>
        <button
          className="btn btn-secondary btn-sm"
          onClick={onDryRun}
          disabled={isDryRunning || isMaintenanceRunning}
          title="Simuler la maintenance sans connexion SSH"
        >
          {isDryRunning ? "…" : "Dry Run"}
        </button>
        <button className="btn btn-secondary btn-sm" onClick={onEdit}>
          Modifier
        </button>
        <button className="btn btn-danger btn-sm" onClick={onDelete}>
          Supprimer
        </button>
      </div>
    </div>
  );
}

function formatTimestamp(ts: string): string {
  // ts format: "2026-04-15_10-30-00"
  const match = ts.match(/^(\d{4})-(\d{2})-(\d{2})_(\d{2})-(\d{2})-(\d{2})$/);
  if (!match) return ts;
  const [, y, mo, d, h, mi] = match;
  return `${d}/${mo}/${y} ${h}:${mi}`;
}
