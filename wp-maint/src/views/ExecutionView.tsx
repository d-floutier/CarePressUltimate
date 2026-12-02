import { useEffect, useRef, useState } from "react";
import type { RunState, RunMode, LogLevel, OutcomeKind } from "../types";
import "./ExecutionView.css";

interface ExecutionViewProps {
  runs: Record<string, RunState>;
  activeRunId: string | null;
  onSelectRun: (siteId: string) => void;
  onCancelMaintenance: (siteId: string, mode: RunMode) => void;
}

/** The banner each Outcome ends a run with, per mode. */
const ENDING_BANNERS: Record<RunMode, Record<OutcomeKind, string>> = {
  "dry-run": {
    succeeded: "✓ Dry run terminé — aucune modification envoyée",
    warnings:
      "⚠ Dry run terminé avec des avertissements — aucune modification envoyée",
    failed: "✗ Le dry run a échoué",
    cancelled: "— Dry run annulé par l'utilisateur",
  },
  maintenance: {
    succeeded: "✓ Maintenance terminée avec succès",
    warnings: "⚠ Maintenance terminée avec des avertissements",
    failed: "✗ La maintenance a échoué",
    cancelled: "— Maintenance annulée par l'utilisateur",
  },
};

/** The toolbar badge of each Outcome. */
const OUTCOME_BADGES: Record<OutcomeKind, string> = {
  succeeded: "✓ Succès",
  warnings: "⚠ Succès avec avertissements",
  failed: "✗ Échec",
  cancelled: "— Annulée",
};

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
  const outcome = currentRun.outcome;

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
              <OutcomeDot outcome={run.outcome} />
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
          {outcome === null ? (
            <button
              className="btn btn-cancel"
              onClick={() =>
                onCancelMaintenance(currentRun.siteId, currentRun.mode)
              }
            >
              Annuler
            </button>
          ) : (
            <span className={`execution-badge ${outcome}-badge`}>
              {OUTCOME_BADGES[outcome]}
            </span>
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
          outcome={outcome}
        />
      )}

      {/* Ending banner */}
      {outcome !== null && (
        <div className={`result-banner result-banner--${outcome}`}>
          {ENDING_BANNERS[currentRun.mode][outcome]}
          {outcome === "warnings" && (
            <ul className="result-banner-warnings">
              {currentRun.warnings.map((warning, i) => (
                <li key={i}>{warning}</li>
              ))}
            </ul>
          )}
          {outcome === "failed" &&
            (currentRun.failedStep
              ? ` à l'étape « ${currentRun.failedStep} »`
              : " avant de démarrer") + " — consultez les logs ci-dessous"}
        </div>
      )}

      {/* Output pane */}
      <LogPane logs={currentRun.logs} isRunning={outcome === null} />
    </div>
  );
}

// ─────────────────────────────────────────────
// Sub-components
// ─────────────────────────────────────────────

function OutcomeDot({ outcome }: { outcome: OutcomeKind | null }) {
  return <span className={`outcome-dot outcome-dot--${outcome ?? "running"}`} />;
}

function ProgressBar({
  index,
  total,
  outcome,
}: {
  index: number;
  total: number;
  outcome: OutcomeKind | null;
}) {
  const pct = total > 0 ? Math.round((index / total) * 100) : 0;
  const label = `Étape ${index} / ${total}`;
  const fill =
    outcome === null || outcome === "cancelled"
      ? ""
      : `progress-bar-fill--${outcome}`;
  return (
    <div className="progress-bar-wrap" title={label}>
      <div
        className={["progress-bar-fill", fill].filter(Boolean).join(" ")}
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
