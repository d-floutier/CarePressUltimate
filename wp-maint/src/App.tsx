import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Channel } from "@tauri-apps/api/core";
import { Sidebar } from "./components/Sidebar";
import { SitesView } from "./views/SitesView";
import { ExecutionView } from "./views/ExecutionView";
import { ReportView } from "./views/ReportView";
import { MailView } from "./views/MailView";
import type {
  View,
  RunState,
  RunRecord,
  LogEvent,
  MaintenanceResult,
  Outcome,
} from "./types";
import "./App.css";

function App() {
  const [activeView, setActiveView] = useState<View>("sites");
  // One RunState per siteId (keyed by siteId)
  const [runs, setRuns] = useState<Record<string, RunState>>({});
  // Run history loaded from disk (timestamp + success per site)
  const [runHistory, setRunHistory] = useState<Record<string, RunRecord>>({});
  // Which tab is active in the ExecutionView
  const [activeRunId, setActiveRunId] = useState<string | null>(null);
  // Path of the most recent report (set after a successful maintenance run)
  const [lastReportPath, setLastReportPath] = useState<string | null>(null);
  // Path of the most recent mail draft (set after a successful maintenance run)
  const [lastMailPath, setLastMailPath] = useState<string | null>(null);

  // Load run history on mount
  useEffect(() => {
    invoke<Record<string, RunRecord>>("list_run_history")
      .then(setRunHistory)
      .catch(() => {});
  }, []);

  function updateRunHistory(siteId: string, record: RunRecord) {
    setRunHistory((prev) => ({ ...prev, [siteId]: record }));
  }

  // ── Runs (live maintenance and Dry run) ────────────────

  function updateRun(siteId: string, ended: Partial<RunState>) {
    setRuns((prev) => {
      const existing = prev[siteId];
      if (!existing) return prev;
      return { ...prev, [siteId]: { ...existing, ...ended } };
    });
  }

  /** Show how a run ended, from its Outcome alone. */
  function endRun(siteId: string, outcome: Outcome<unknown>) {
    switch (outcome.kind) {
      case "succeeded":
        updateRun(siteId, {
          status: outcome.warnings.length > 0 ? "warnings" : "succeeded",
          warnings: outcome.warnings,
        });
        break;
      case "failed":
        updateRun(siteId, { status: "failed", failedStep: outcome.step });
        break;
      case "cancelled":
        updateRun(siteId, { status: "cancelled" });
        break;
    }
  }

  /** The command was rejected before any Step ran (unknown Site, no log file…). */
  function runNotStarted(siteId: string) {
    updateRun(siteId, { status: "failed", failedStep: null });
  }

  /** Show a new run in the Execution screen and stream its log events into it. */
  function startRun(siteId: string, siteName: string, mode: RunState["mode"]) {
    const initialRun: RunState = {
      siteId,
      siteName,
      mode,
      status: "running",
      failedStep: null,
      warnings: [],
      logs: [],
      stepIndex: 0,
      // The real total comes from the plan, inside the first log event.
      stepTotal: 0,
      startedAt: new Date().toISOString(),
    };
    setRuns((prev) => ({ ...prev, [siteId]: initialRun }));
    setActiveRunId(siteId);
    setActiveView("execution");

    const onEvent = new Channel<LogEvent>();
    onEvent.onmessage = (event: LogEvent) => {
      setRuns((prev) => {
        const existing = prev[siteId];
        if (!existing) return prev;
        return {
          ...prev,
          [siteId]: {
            ...existing,
            logs: [...existing.logs, event],
            stepIndex: event.step_index,
            stepTotal: event.step_total,
          },
        };
      });
    };
    return onEvent;
  }

  async function handleDryRun(siteId: string, siteName: string) {
    const onEvent = startRun(siteId, siteName, "dry-run");
    try {
      endRun(siteId, await invoke<Outcome>("dry_run", { siteId, onEvent }));
    } catch {
      runNotStarted(siteId);
    }
  }

  async function handleRunMaintenance(siteId: string, siteName: string) {
    const onEvent = startRun(siteId, siteName, "maintenance");
    let outcome: Outcome<MaintenanceResult>;
    try {
      outcome = await invoke<Outcome<MaintenanceResult>>("run_maintenance", {
        siteId,
        onEvent,
      });
    } catch {
      runNotStarted(siteId);
      return;
    }
    endRun(siteId, outcome);
    if (outcome.kind !== "succeeded") return;
    const result = outcome.summary;
    updateRunHistory(siteId, { timestamp: result.timestamp, success: true });
    // Auto-navigate to the Report of a succeeded run
    setLastReportPath(result.report_path);
    setLastMailPath(result.mail_path);
    setActiveView("report");
  }

  async function handleCancelMaintenance(siteId: string) {
    try {
      await invoke("cancel_maintenance", { siteId });
    } catch {
      // ignore — might already be done
    }
  }

  const runningIdsIn = (mode: RunState["mode"]) =>
    new Set(
      Object.values(runs)
        .filter((r) => r.status === "running" && r.mode === mode)
        .map((r) => r.siteId)
    );
  const runningIds = runningIdsIn("maintenance");
  const dryRunningIds = runningIdsIn("dry-run");

  return (
    <div className="app-layout">
      <Sidebar activeView={activeView} onViewChange={setActiveView} />
      <main className="app-main">
        <div className="app-drag-region" data-tauri-drag-region />
        {activeView === "sites" && (
          <SitesView
            onDryRun={handleDryRun}
            onRunMaintenance={handleRunMaintenance}
            runningIds={runningIds}
            dryRunningIds={dryRunningIds}
            runHistory={runHistory}
          />
        )}
        {activeView === "execution" && (
          <ExecutionView
            runs={runs}
            activeRunId={activeRunId}
            onSelectRun={setActiveRunId}
            onCancelMaintenance={handleCancelMaintenance}
          />
        )}
        {activeView === "report" && (
          <ReportView activeReportPath={lastReportPath} />
        )}
        {activeView === "mail" && (
          <MailView activeMailPath={lastMailPath} />
        )}
      </main>
    </div>
  );
}

export default App;
