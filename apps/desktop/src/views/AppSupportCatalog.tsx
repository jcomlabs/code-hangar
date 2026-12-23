import { useId, useState } from "react";
import { APP_SUPPORT_PC_NOTICE, appSupportValidationCopy, matchingAppSupport } from "../app-support";
import "./AppSupportCatalog.css";

// Compile-time edition gate (same test as App.tsx): the Local bundle drops the connection row.
const connectorFrontendBuild = import.meta.env.MODE === "test" || import.meta.env.MODE === "connector";

/** Can be placed in Add Projects and Help without coupling either view to discovery. */
export function AppSupportCatalog({ connectorBuild: connectorRequested = false }: { connectorBuild?: boolean }) {
  const connectorBuild = connectorFrontendBuild && connectorRequested;
  const searchId = useId();
  const [query, setQuery] = useState("");
  const apps = matchingAppSupport(query);
  return (
    <details className="app-support-catalog">
      <summary data-help="Lists the AI apps Code Hangar understands and what it can read from each; this does not scan, install or connect an app.">Which AI apps Code Hangar understands</summary>
      <div className="app-support-content">
        <p>{APP_SUPPORT_PC_NOTICE}</p>
        <label htmlFor={searchId}>Find an app</label>
        <input id={searchId} type="search" value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Cursor, Claude, rules, conversations…" data-help="Filters this list by app name or feature. It searches these descriptions, not your files." />
        <p className="muted" role="status">{apps.length} {apps.length === 1 ? "app matches" : "apps match"}</p>
        <div className="app-support-list">
          {apps.map((app) => (
            <article className="app-support-card" key={app.id}>
              <h4>{app.label}</h4>
              <dl>
                <dt data-help="Which doc and instruction files Code Hangar recognizes for this app. This is separate from reading its conversations.">Project docs and rules</dt><dd>{app.context}</dd>
                <dt data-help="Where Code Hangar looks for this app's projects. Detection does not prove the app is installed, running or using a project.">How projects are found</dt><dd>{app.discovery}</dd>
                <dt data-help="Which saved conversations Code Hangar can read, and the limits. Finding none doesn't prove the app wasn't used.">AI conversations</dt><dd>{app.sessions}</dd>
                <dt data-help="Whether this app was tested on a real install with real data. This row doesn't mean the app is installed on your PC.">Tested on a real install?</dt><dd>{appSupportValidationCopy(app.id)}</dd>
                {connectorBuild && <><dt data-help="Whether Code Hangar can set up a connection to this app for you. A connection is optional and separate from finding its project files or conversations.">Connection</dt><dd>{app.managedConnection ? "Connect this app in Settings › AI assistance." : "Not available. Everything above works without it."}</dd></>}
              </dl>
            </article>
          ))}
        </div>
        {apps.length === 0 && <p>No app matches. You can still add its project folder and read its docs; Code Hangar just won't recognize the app itself.</p>}
        <p className="muted">Apps in unusual places, portable apps and newer versions may be missed: use Search a folder or drive in Add projects. Finding nothing doesn't prove the app wasn't used.</p>
      </div>
    </details>
  );
}
