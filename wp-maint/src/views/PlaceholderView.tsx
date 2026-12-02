import type { View } from "../types";
import "./PlaceholderView.css";

const VIEW_LABELS: Record<View, string> = {
  sites: "Sites",
  execution: "Exécution",
  report: "Rapport",
  mail: "Mail",
};

interface PlaceholderViewProps {
  view: View;
}

export function PlaceholderView({ view }: PlaceholderViewProps) {
  return (
    <div className="placeholder-view">
      <span className="placeholder-label">{VIEW_LABELS[view]}</span>
      <p className="placeholder-sub">À implémenter dans une phase future.</p>
    </div>
  );
}
