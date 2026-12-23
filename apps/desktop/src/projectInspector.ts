import type { ProjectView } from "./workspaceRoute";

export interface InspectorContextCopy {
  sectionLabel: string;
  emptyTitle: string;
  emptyBody: string;
  subject: string;
}

export const FILE_INSPECTOR_CONTEXT: InspectorContextCopy = {
  sectionLabel: "File details",
  emptyTitle: "No file open",
  emptyBody: "Open a file to see its details and checks. Projects with project docs open their first doc by itself.",
  subject: "Open a file or folder"
};

export function projectViewUsesFileInspector(view: ProjectView) {
  return view === "context" || view === "files" || view === "connections";
}

export function projectInspectorContext(
  view: ProjectView,
  projectName: string | null | undefined,
  sessionCount = 0
): InspectorContextCopy {
  if (projectViewUsesFileInspector(view)) return FILE_INSPECTOR_CONTEXT;
  if (view === "sessions") {
    const scope = projectName ? `AI conversations in ${projectName}` : "AI conversations in this project";
    return {
      sectionLabel: "Project details",
      emptyTitle: scope,
      emptyBody: sessionCount > 0
        ? `${sessionCount} AI conversation${sessionCount === 1 ? "" : "s"} found. Open one to read it. File details show up in Project docs, Files and File links.`
        : "No AI conversations found for this project yet. Press Find AI conversations to look again, or open Project docs to look at its files.",
      subject: "AI conversations"
    };
  }
  return {
    sectionLabel: "Project details",
    emptyTitle: projectName ? `Disk space of ${projectName}` : "Disk space",
    emptyBody: "See how much space the project uses and whether its scan finished. Open a file from Project docs, Files or File links to see its details.",
    subject: "Disk space"
  };
}
