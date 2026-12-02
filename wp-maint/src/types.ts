export interface SiteInfo {
  id: string;
  name: string;
  host: string;
  user: string;
  port: string;
  key_path: string | null;
  wp_path: string;
  wp_cli_path: string | null;
  domain: string;
  client_email: string;
  allow_root: boolean;
  backup_enabled: boolean;
  cache_clear_enabled: boolean;
}

export type View = "sites" | "execution" | "report" | "mail";

export type LogLevel = "info" | "warning" | "error" | "success";

export interface LogEvent {
  timestamp: string;
  level: LogLevel;
  message: string;
  step_index: number;
  step_total: number;
}

/** A run in progress, or the Outcome it ended with. */
export type RunStatus =
  | "running"
  | "succeeded"
  | "warnings"
  | "failed"
  | "cancelled";

export interface RunState {
  siteId: string;
  siteName: string;
  mode: "dry-run" | "maintenance";
  status: RunStatus;
  /** The Step a failed run stopped at; null when it could not even start. */
  failedStep: string | null;
  warnings: string[];
  logs: LogEvent[];
  stepIndex: number;
  stepTotal: number;
  startedAt: string;
}

/** Mirrors `run::RunSummary`: what the remote Steps found and did. */
export interface RunSummary {
  wp_version_before: string;
  wp_version_after: string;
  backup_status: string;
  cache_status: string;
  plugin_failures: string[];
  theme_failures: string[];
  plugins_before_json: string;
  plugins_after_json: string;
  themes_before_json: string;
  themes_after_json: string;
  /** An update Step past the Backup has started: the Site has changed. */
  updates_started: boolean;
  /** The updates WP-CLI reported as done, in order, as logged. */
  updates_done: string[];
}

/** Mirrors `run::Outcome`: how a Maintenance run or a Dry run ended. */
export type Outcome<S = RunSummary> =
  | { kind: "succeeded"; summary: S; warnings: string[] }
  | { kind: "failed"; step: string; reason: string; summary: RunSummary }
  | { kind: "cancelled"; step: string; summary: RunSummary };

export interface MaintenanceResult {
  site_id: string;
  timestamp: string;
  backup_status: string;
  cache_status: string;
  wp_version_before: string;
  wp_version_after: string;
  plugin_failures: string[];
  theme_failures: string[];
  log_path: string;
  report_path: string;
  mail_path: string;
}

/** The four Outcomes as the run history stores them. */
export type OutcomeKind = "succeeded" | "warnings" | "failed" | "cancelled";

/** Mirrors `maintenance::RunRecord`: the last Maintenance run of a Site. */
export interface RunRecord {
  timestamp: string;
  outcome: OutcomeKind;
}

export interface ReportInfo {
  site_id: string;
  timestamp: string;
  html_path: string;
}

export interface MailDraft {
  site_id: string;
  timestamp: string;
  to: string;
  subject: string;
  body: string;
  txt_path: string;
}
