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

  function setRunStatus(siteId: string, status: RunState["status"]) {
    setRuns((prev) => {
      const existing = prev[siteId];
      if (!existing) return prev;
      return { ...prev, [siteId]: { ...existing, status } };
    });
  }

  /** Show a new run in the Execution screen and stream its log events into it. */
  function startRun(siteId: string, siteName: string, mode: RunState["mode"]) {
    const initialRun: RunState = {
      siteId,
      siteName,
      mode,
      status: "running",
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

  function failedOrCancelled(err: unknown): RunState["status"] {
    return String(err).includes("annulée") ? "cancelled" : "failed";
  }

  async function handleDryRun(siteId: string, siteName: string) {
    const onEvent = startRun(siteId, siteName, "dry-run");
    try {
      await invoke("dry_run", { siteId, onEvent });
      setRunStatus(siteId, "success");
    } catch (err) {
      setRunStatus(siteId, failedOrCancelled(err));
    }
  }

  async function handleRunMaintenance(siteId: string, siteName: string) {
    const onEvent = startRun(siteId, siteName, "maintenance");
    try {
      const result = await invoke<MaintenanceResult>("run_maintenance", {
        siteId,
        onEvent,
      });
      setRunStatus(siteId, result.success ? "success" : "failed");
      updateRunHistory(siteId, {
        timestamp: result.timestamp,
        success: result.success,
      });
      // Auto-navigate to report screen on success
      if (result.success && result.report_path) {
        setLastReportPath(result.report_path);
        if (result.mail_path) setLastMailPath(result.mail_path);
        setActiveView("report");
      }
    } catch (err) {
      setRunStatus(siteId, failedOrCancelled(err));
    }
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
