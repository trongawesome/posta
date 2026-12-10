// Separate workspaces (Additions 0.17). Same shapes as posta_core::workspace.

export type WorkspaceColor = "gray" | "blue" | "green" | "amber" | "orange" | "red";

export interface Workspace {
  id: string;
  name: string;
  color?: WorkspaceColor | null;
  emoji?: string | null;
  createdAt?: string | null;
  /** The workspace this window shows. */
  current: boolean;
  /** The Default workspace: Posta's original data folder; can't be deleted. */
  isDefault: boolean;
  path: string;
}

export interface WorkspaceInput {
  name: string;
  color: WorkspaceColor | null;
  emoji: string | null;
}

/** Colour names and the token class that paints each (status colours, so both themes are covered). */
export const WORKSPACE_COLORS: { id: WorkspaceColor; label: string; dot: string }[] = [
  { id: "gray", label: "Gray", dot: "bg-st-draft" },
  { id: "blue", label: "Blue", dot: "bg-st-scheduled" },
  { id: "green", label: "Green", dot: "bg-st-published" },
  { id: "amber", label: "Amber", dot: "bg-st-publishing" },
  { id: "orange", label: "Orange", dot: "bg-st-review" },
  { id: "red", label: "Red", dot: "bg-st-failed" },
];

export const colorDot = (c?: WorkspaceColor | null) => WORKSPACE_COLORS.find((x) => x.id === c)?.dot ?? "bg-st-draft";
