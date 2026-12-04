import { lazy, Suspense, type ComponentProps } from "react";
import { RefreshCcw } from "lucide-react";
import type { ProjectCenterView as ProjectCenterComponent } from "./ProjectCenterView";

// One stable lazy identity: changing file, project or mode updates the existing
// reader instance. Overview does not load its reader/editor dependency graph.
const ProjectCenterContent = lazy(() => import("./ProjectCenterView").then((module) => ({ default: module.ProjectCenterView })));

export function DeferredProjectCenterView(props: ComponentProps<typeof ProjectCenterComponent>) {
  return <Suspense fallback={
    <section className="project-load-state loading" role="status" aria-live="polite" aria-label="Opening the project view">
      <RefreshCcw className="spin" size={22} aria-hidden="true" />
      <strong>Opening the project view…</strong>
      <p>This takes a moment the first time. Your selected project and unsaved changes stay as they are.</p>
    </section>
  }>
    <ProjectCenterContent {...props} />
  </Suspense>;
}
