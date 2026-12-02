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

  // ── Dry run ────────────────────────────────────────────

  function handleDryRun(siteId: string, siteName: string, output: string) {
    const run: RunState = {
      siteId,
      siteName,
      mode: "dry-run",
      status: "success",
      logs: [],
      stepIndex: 0,
      stepTotal: 0,
      dryRunOutput: output,
      startedAt: new Date().toISOString(),
    };
    setRuns((prev) => ({ ...prev, [siteId]: run }));
    setActiveRunId(siteId);
    setActiveView("execution");
  }

  // ── Live maintenance ───────────────────────────────────

  async function handleRunMaintenance(siteId: string, siteName: string) {
    // Mark as running immediately
    const initialRun: RunState = {
      siteId,
      siteName,
      mode: "maintenance",
      status: "running",
      logs: [],
      stepIndex: 0,
      stepTotal: 15,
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

    try {
      const result = await invoke<MaintenanceResult>("run_maintenance", {
        siteId,
        onEvent,
      });
      setRuns((prev) => {
        const existing = prev[siteId];
        if (!existing) return prev;
        return {
          ...prev,
          [siteId]: { ...existing, status: result.success ? "success" : "failed" },
        };
      });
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
      const errMsg = String(err);
      const wasCancelled = errMsg.includes("annulée");
      setRuns((prev) => {
        const existing = prev[siteId];
        if (!existing) return prev;
        return {
          ...prev,
          [siteId]: {
            ...existing,
            status: wasCancelled ? "cancelled" : "failed",
          },
        };
      });
    }
  }

  async function handleCancelMaintenance(siteId: string) {
    try {
      await invoke("cancel_maintenance", { siteId });
    } catch {
      // ignore — might already be done
    }
  }

  const runningIds = new Set(
    Object.values(runs)
      .filter((r) => r.status === "running")
      .map((r) => r.siteId)
  );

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
