import { GlobeAltIcon, PlayIcon, DocumentTextIcon, EnvelopeIcon } from "@heroicons/react/24/outline";
import type { ComponentType, SVGProps } from "react";
import type { View } from "../types";
import "./Sidebar.css";

interface SidebarProps {
  activeView: View;
  onViewChange: (view: View) => void;
}

type HeroIcon = ComponentType<SVGProps<SVGSVGElement>>;

const NAV_ITEMS: { view: View; label: string; icon: HeroIcon }[] = [
  { view: "sites", label: "Sites", icon: GlobeAltIcon },
  { view: "execution", label: "Exécution", icon: PlayIcon },
  { view: "report", label: "Rapport", icon: DocumentTextIcon },
  { view: "mail", label: "Mail", icon: EnvelopeIcon },
];

export function Sidebar({ activeView, onViewChange }: SidebarProps) {
  return (
    <nav className="sidebar">
      {/* Safe zone for macOS traffic-light window controls */}
      <div className="sidebar-traffic-zone" data-tauri-drag-region />
      <div className="sidebar-header" data-tauri-drag-region>
        <img src="/appicon.png" alt="CarePress" className="sidebar-logo" />
        <div className="sidebar-brand">
          <span className="sidebar-title">CarePress</span>
          <span className="sidebar-subtitle">WordPress management and update</span>
        </div>
      </div>
      <ul className="sidebar-nav">
        {NAV_ITEMS.map(({ view, label, icon: Icon }) => (
          <li key={view}>
            <button
              className={`sidebar-item ${activeView === view ? "active" : ""}`}
              onClick={() => onViewChange(view)}
            >
              <span className="sidebar-item-icon"><Icon width={16} height={16} /></span>
              <span className="sidebar-item-label">{label}</span>
            </button>
          </li>
        ))}
      </ul>
    </nav>
  );
}
