import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { ReportInfo, SiteInfo } from "../types";
import "./ReportView.css";

interface ReportViewProps {
  /** If set (after a maintenance run), jump straight to this report. */
  activeReportPath?: string | null;
}

export function ReportView({ activeReportPath }: ReportViewProps) {
  const [sites, setSites] = useState<SiteInfo[]>([]);
  const [selectedSiteId, setSelectedSiteId] = useState<string>("");
  const [reports, setReports] = useState<ReportInfo[]>([]);
  const [selectedReport, setSelectedReport] = useState<ReportInfo | null>(null);
  const [htmlContent, setHtmlContent] = useState<string | null>(null);

  // Load site list on mount
  useEffect(() => {
    invoke<SiteInfo[]>("list_sites")
      .then((s) => {
        setSites(s);
        if (s.length > 0) setSelectedSiteId(s[0].id);
      })
      .catch(() => {});
  }, []);

  // When activeReportPath is set, find and select its site
  useEffect(() => {
    if (!activeReportPath) return;
    invoke<SiteInfo[]>("list_sites").then((allSites) => {
      for (const site of allSites) {
        if (activeReportPath.includes(`_${site.id}_report.html`)) {
          setSelectedSiteId(site.id);
          break;
        }
      }
    });
  }, [activeReportPath]);

  // Load report list when site changes
  useEffect(() => {
    if (!selectedSiteId) return;
    invoke<ReportInfo[]>("list_reports", { siteId: selectedSiteId })
      .then((rpts) => {
        setReports(rpts);
        if (rpts.length > 0) {
          const match = activeReportPath
            ? (rpts.find((r) => r.html_path === activeReportPath) ?? rpts[0])
            : rpts[0];
          setSelectedReport(match);
        } else {
          setSelectedReport(null);
        }
      })
      .catch(() => {
        setReports([]);
        setSelectedReport(null);
      });
  }, [selectedSiteId, activeReportPath]);

  // Load HTML content whenever the selected report changes
  useEffect(() => {
    if (!selectedReport) {
      setHtmlContent(null);
      return;
    }
    invoke<string>("read_report_content", { path: selectedReport.html_path })
      .then(setHtmlContent)
      .catch(() => setHtmlContent("<p>Impossible de charger le rapport.</p>"));
  }, [selectedReport]);

  function handleOpenInBrowser() {
    if (!selectedReport) return;
    invoke("open_report_in_browser", { path: selectedReport.html_path }).catch(
      (err) => console.error("open_report_in_browser:", err)
    );
  }

  return (
    <div className="report-view">
      {/* Toolbar */}
      <div className="report-toolbar">
        <div className="report-toolbar-left">
          <label className="report-label" htmlFor="report-site-select">
            Site
          </label>
          <select
            id="report-site-select"
            className="report-select"
            value={selectedSiteId}
            onChange={(e) => setSelectedSiteId(e.target.value)}
          >
            {sites.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </select>

          {reports.length > 0 && (
            <>
              <label className="report-label" htmlFor="report-run-select">
                Rapport
              </label>
              <select
                id="report-run-select"
                className="report-select"
                value={selectedReport?.html_path ?? ""}
                onChange={(e) => {
                  const rpt = reports.find((r) => r.html_path === e.target.value);
                  if (rpt) setSelectedReport(rpt);
                }}
              >
                {reports.map((r) => (
                  <option key={r.html_path} value={r.html_path}>
                    {formatTimestamp(r.timestamp)}
                  </option>
                ))}
              </select>
            </>
          )}
        </div>

        <div className="report-toolbar-right">
          <button
            className="btn btn-secondary"
            disabled={!selectedReport}
            onClick={handleOpenInBrowser}
          >
            Ouvrir dans Safari
          </button>
        </div>
      </div>

      {/* Content */}
      {!selectedReport && (
        <div className="report-empty">
          <p>
            {reports.length === 0 && selectedSiteId
              ? "Aucun rapport disponible pour ce site."
              : "Sélectionnez un site pour afficher ses rapports."}
          </p>
        </div>
      )}

      {htmlContent && (
        <iframe
          key={selectedReport?.html_path}
          className="report-frame"
          srcDoc={htmlContent}
          title="Rapport de maintenance"
        />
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
