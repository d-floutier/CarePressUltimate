import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { MailDraft, SiteInfo } from "../types";
import "./MailView.css";

interface MailViewProps {
  /** If set (after a maintenance run), jump straight to this mail. */
  activeMailPath?: string | null;
}

export function MailView({ activeMailPath }: MailViewProps) {
  const [sites, setSites] = useState<SiteInfo[]>([]);
  const [selectedSiteId, setSelectedSiteId] = useState<string>("");
  const [mails, setMails] = useState<MailDraft[]>([]);
  const [selectedMail, setSelectedMail] = useState<MailDraft | null>(null);
  /** Ephemeral editable body — reset whenever selectedMail changes */
  const [editableBody, setEditableBody] = useState<string>("");
  const [copyLabel, setCopyLabel] = useState<"Copier" | "Copié !">("Copier");

  // Load site list on mount
  useEffect(() => {
    invoke<SiteInfo[]>("list_sites")
      .then((s) => {
        setSites(s);
        if (s.length > 0) setSelectedSiteId(s[0].id);
      })
      .catch(() => {});
  }, []);

  // When activeMailPath is set, find its site
  useEffect(() => {
    if (!activeMailPath) return;
    invoke<SiteInfo[]>("list_sites").then((allSites) => {
      for (const site of allSites) {
        if (activeMailPath.includes(`_${site.id}_email.txt`)) {
          setSelectedSiteId(site.id);
          break;
        }
      }
    });
  }, [activeMailPath]);

  // Load mail list when site changes
  useEffect(() => {
    if (!selectedSiteId) return;
    invoke<MailDraft[]>("list_mails", { siteId: selectedSiteId })
      .then((drafts) => {
        setMails(drafts);
        if (drafts.length > 0) {
          const match = activeMailPath
            ? (drafts.find((m) => m.txt_path === activeMailPath) ?? drafts[0])
            : drafts[0];
          setSelectedMail(match);
        } else {
          setSelectedMail(null);
        }
      })
      .catch(() => {
        setMails([]);
        setSelectedMail(null);
      });
  }, [selectedSiteId, activeMailPath]);

  // Sync editable body whenever the selected mail changes
  useEffect(() => {
    setEditableBody(selectedMail?.body ?? "");
  }, [selectedMail]);

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(editableBody);
      setCopyLabel("Copié !");
      setTimeout(() => setCopyLabel("Copier"), 2000);
    } catch (err) {
      console.error("clipboard write failed:", err);
    }
  }

  function handleOpenInMail() {
    if (!selectedMail) return;
    invoke("open_in_mail", {
      to: selectedMail.to,
      subject: selectedMail.subject,
      body: editableBody,
    }).catch((err) => console.error("open_in_mail:", err));
  }

  return (
    <div className="mail-view">
      {/* Toolbar */}
      <div className="mail-toolbar">
        <div className="mail-toolbar-left">
          <label className="mail-label" htmlFor="mail-site-select">
            Site
          </label>
          <select
            id="mail-site-select"
            className="mail-select"
            value={selectedSiteId}
            onChange={(e) => setSelectedSiteId(e.target.value)}
          >
            {sites.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </select>

          {mails.length > 0 && (
            <>
              <label className="mail-label" htmlFor="mail-run-select">
                Brouillon
              </label>
              <select
                id="mail-run-select"
                className="mail-select"
                value={selectedMail?.txt_path ?? ""}
                onChange={(e) => {
                  const draft = mails.find((m) => m.txt_path === e.target.value);
                  if (draft) setSelectedMail(draft);
                }}
              >
                {mails.map((m) => (
                  <option key={m.txt_path} value={m.txt_path}>
                    {formatTimestamp(m.timestamp)}
                  </option>
                ))}
              </select>
            </>
          )}
        </div>

        <div className="mail-toolbar-right">
          <button
            className="btn btn-secondary"
            disabled={!selectedMail}
            onClick={handleCopy}
          >
            {copyLabel}
          </button>
          <button
            className="btn btn-primary"
            disabled={!selectedMail}
            onClick={handleOpenInMail}
          >
            Ouvrir dans Mail.app
          </button>
        </div>
      </div>

      {/* Content */}
      {!selectedMail ? (
        <div className="mail-empty">
          <p>
            {mails.length === 0 && selectedSiteId
              ? "Aucun brouillon disponible pour ce site."
              : "Sélectionnez un site pour afficher ses brouillons."}
          </p>
        </div>
      ) : (
        <div className="mail-content">
          <div className="mail-fields">
            <div className="mail-field-row">
              <span className="mail-field-label">À</span>
              <span className="mail-field-value">{selectedMail.to}</span>
            </div>
            <div className="mail-field-row">
              <span className="mail-field-label">Objet</span>
              <span className="mail-field-value">{selectedMail.subject}</span>
            </div>
          </div>
          <textarea
            className="mail-body"
            value={editableBody}
            onChange={(e) => setEditableBody(e.target.value)}
            spellCheck={false}
          />
        </div>
      )}
    </div>
  );
}

/** Convert "YYYY-MM-DD_HH-MM-SS" to "15/03/2025 14:30" */
function formatTimestamp(ts: string): string {
  const m = ts.match(/^(\d{4})-(\d{2})-(\d{2})_(\d{2})-(\d{2})/);
  if (!m) return ts;
  return `${m[3]}/${m[2]}/${m[1]} ${m[4]}:${m[5]}`;
}
