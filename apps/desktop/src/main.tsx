import React from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import { ErrorBoundary, keepCaughtErrorsOutOfLogs } from "./ErrorBoundary";
import { readVisualAcceptanceState } from "./visualAcceptance";
import "./styles.css";
import "./views/settings-readability.css";

const storedTheme = window.localStorage.getItem("codehangar:theme-mode");
document.documentElement.setAttribute("data-theme", storedTheme === "oled" ? "oled" : "light");
const visualAcceptanceState = readVisualAcceptanceState();
if (visualAcceptanceState !== "default") {
  document.documentElement.setAttribute("data-acceptance-state", visualAcceptanceState);
}

// By default React logs every error a boundary catches with its raw message,
// which can hold absolute paths or document text. Each boundary's
// componentDidCatch already logs a line without raw details, so a release build
// leaves React's raw copy out; only a development build logs it.
ReactDOM.createRoot(document.getElementById("root") as HTMLElement, { onCaughtError: keepCaughtErrorsOutOfLogs }).render(
  <React.StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </React.StrictMode>
);
