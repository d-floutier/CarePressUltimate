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

export type RunStatus = "running" | "success" | "failed" | "cancelled";

export interface RunState {
  siteId: string;
  siteName: string;
  mode: "dry-run" | "maintenance";
  status: RunStatus;
  logs: LogEvent[];
  stepIndex: number;
  stepTotal: number;
  /** dry-run plain text output */
  dryRunOutput?: string;
  startedAt: string;
}

export interface MaintenanceResult {
  site_id: string;
  timestamp: string;
  success: boolean;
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

export interface RunRecord {
  timestamp: string;
  success: boolean;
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
