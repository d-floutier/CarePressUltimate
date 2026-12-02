import { useEffect, useRef, useState } from "react";
import type { RunState, LogLevel } from "../types";
import "./ExecutionView.css";

interface ExecutionViewProps {
  runs: Record<string, RunState>;
  activeRunId: string | null;
  onSelectRun: (siteId: string) => void;
  onCancelMaintenance: (siteId: string) => void;
}

export function ExecutionView({
  runs,
  activeRunId,
  onSelectRun,
  onCancelMaintenance,
}: ExecutionViewProps) {
  const runList = Object.values(runs);

  if (runList.length === 0) {
    return (
      <div className="execution-view execution-empty">
        <p className="execution-empty-text">
          Sélectionnez un site et lancez un <strong>Dry Run</strong> ou une{" "}
          <strong>Maintenance</strong> pour voir les logs ici.
        </p>
      </div>
    );
  }

  const currentRun =
    (activeRunId && runs[activeRunId]) || runList[runList.length - 1];
  const isDryRun = currentRun.mode === "dry-run";

  return (
    <div className="execution-view">
      {/* Tab bar */}
      {runList.length > 1 && (
        <div className="exec-tabs" role="tablist">
          {runList.map((run) => (
            <button
              key={run.siteId}
              role="tab"
              aria-selected={run.siteId === currentRun.siteId}
              className={[
                "exec-tab",
                run.siteId === currentRun.siteId ? "exec-tab--active" : "",
              ]
                .filter(Boolean)
                .join(" ")}
              onClick={() => onSelectRun(run.siteId)}
            >
              <StatusDot status={run.status} />
              <span className="exec-tab-name">{run.siteName}</span>
              {run.mode === "dry-run" && (
                <span className="exec-tab-badge">DR</span>
              )}
            </button>
          ))}
        </div>
      )}

      {/* Toolbar */}
      <div className="execution-toolbar">
        <div className="execution-site-info">
          <span className="execution-site-name">{currentRun.siteName}</span>
          <span className="execution-site-id">{currentRun.siteId}</span>
        </div>
        <div className="execution-toolbar-right">
          {isDryRun && (
            <span className="execution-badge dry-run-badge">DRY RUN</span>
          )}
          {currentRun.status === "running" && (
            <button
              className="btn btn-cancel"
              onClick={() => onCancelMaintenance(currentRun.siteId)}
            >
              Annuler
            </button>
          )}
          {currentRun.status === "succeeded" && (
            <span className="execution-badge succeeded-badge">✓ Succès</span>
          )}
          {currentRun.status === "warnings" && (
            <span className="execution-badge warnings-badge">
              ⚠ Succès avec avertissements
            </span>
          )}
          {currentRun.status === "failed" && (
            <span className="execution-badge failed-badge">✗ Échec</span>
          )}
          {currentRun.status === "cancelled" && (
            <span className="execution-badge cancelled-badge">— Annulée</span>
          )}
        </div>
      </div>

      {/* Dry-run info banner */}
      {isDryRun && (
        <div className="dry-run-banner">
          Lecture seule — les lectures s'exécutent sur le site, les commandes
          d'écriture sont seulement journalisées.
        </div>
      )}

      {/* Progress bar: the total comes from the first log event */}
      {currentRun.stepTotal > 0 && (
        <ProgressBar
          index={currentRun.stepIndex}
          total={currentRun.stepTotal}
          status={currentRun.status}
        />
      )}

      {/* Result banners */}
      {currentRun.status === "succeeded" && (
        <div className="result-banner result-banner--succeeded">
          {isDryRun
            ? "✓ Dry run terminé — aucune modification envoyée"
            : "✓ Maintenance terminée avec succès"}
        </div>
      )}
      {currentRun.status === "warnings" && (
        <div className="result-banner result-banner--warnings">
          {isDryRun
            ? "⚠ Dry run terminé avec des avertissements — aucune modification envoyée"
            : "⚠ Maintenance terminée avec des avertissements"}
          <ul className="result-banner-warnings">
            {currentRun.warnings.map((warning, i) => (
              <li key={i}>{warning}</li>
            ))}
          </ul>
        </div>
      )}
      {currentRun.status === "failed" && (
        <div className="result-banner result-banner--failed">
          {isDryRun ? "✗ Le dry run a échoué" : "✗ La maintenance a échoué"}
          {currentRun.failedStep
            ? ` à l'étape « ${currentRun.failedStep} »`
            : " avant de démarrer"}
          {" — consultez les logs ci-dessous"}
        </div>
      )}
      {currentRun.status === "cancelled" && (
        <div className="result-banner result-banner--cancelled">
          {isDryRun
            ? "— Dry run annulé par l'utilisateur"
            : "— Maintenance annulée par l'utilisateur"}
        </div>
      )}

      {/* Output pane */}
      <LogPane logs={currentRun.logs} isRunning={currentRun.status === "running"} />
    </div>
  );
}

// ─────────────────────────────────────────────
// Sub-components
// ─────────────────────────────────────────────

function StatusDot({ status }: { status: RunState["status"] }) {
  return <span className={`status-dot status-dot--${status}`} />;
}

function ProgressBar({
  index,
  total,
  status,
}: {
  index: number;
  total: number;
  status: RunState["status"];
}) {
  const pct = total > 0 ? Math.round((index / total) * 100) : 0;
  const label = `Étape ${index} / ${total}`;
  return (
    <div className="progress-bar-wrap" title={label}>
      <div
        className={[
          "progress-bar-fill",
          status === "succeeded" ? "progress-bar-fill--succeeded" : "",
          status === "warnings" ? "progress-bar-fill--warnings" : "",
          status === "failed" ? "progress-bar-fill--failed" : "",
        ]
          .filter(Boolean)
          .join(" ")}
        style={{ width: `${pct}%` }}
      />
      <span className="progress-bar-label">{label}</span>
    </div>
  );
}

const LEVEL_CLASS: Record<LogLevel, string> = {
  info: "log-info",
  warning: "log-warning",
  error: "log-error",
  success: "log-success",
};

function LogPane({
  logs,
  isRunning,
}: {
  logs: import("../types").LogEvent[];
  isRunning: boolean;
}) {
  const bottomRef = useRef<HTMLDivElement>(null);
  const containerRef = useRef<HTMLDivElement>(null);
  const [autoScroll, setAutoScroll] = useState(true);

  // Auto-scroll when new logs arrive and autoScroll is on
  useEffect(() => {
    if (autoScroll && bottomRef.current) {
      bottomRef.current.scrollIntoView({ behavior: "instant" });
    }
  }, [logs, autoScroll]);

  function handleScroll() {
    const el = containerRef.current;
    if (!el) return;
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
    if (atBottom) setAutoScroll(true);
    else setAutoScroll(false);
  }

  return (
    <div className="log-pane-wrap">
      <div
        ref={containerRef}
        className="log-pane"
        onScroll={handleScroll}
      >
        {logs.map((entry, i) => (
          <div key={i} className={`log-line ${LEVEL_CLASS[entry.level]}`}>
            <span className="log-ts">{entry.timestamp}</span>
            <span className="log-msg">{entry.message}</span>
          </div>
        ))}
        {isRunning && (
          <div className="log-line log-running">
            <span className="log-spinner">⋯</span>
          </div>
        )}
        <div ref={bottomRef} />
      </div>
      {!autoScroll && (
        <button
          className="scroll-to-bottom"
          onClick={() => {
            setAutoScroll(true);
            bottomRef.current?.scrollIntoView({ behavior: "smooth" });
          }}
        >
          ↓ Aller en bas
        </button>
      )}
    </div>
  );
}
