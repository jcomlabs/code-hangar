import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import nativeCorpus from "../../../target/qa/markdown-renderer/native-corpus.json";
import { NativeMarkdownHarness } from "./NativeMarkdownHarness";
import { readNativeMarkdownArtifact } from "./nativeMarkdownModel";
import "../src/styles.css";
import "./native-markdown.css";

const root = createRoot(document.getElementById("qa-root")!);
try {
  if (!import.meta.env.DEV || "__TAURI_INTERNALS__" in window) throw new Error("This QA entry is development-browser-only; it must not run inside the native app or a release build.");
  const artifact = readNativeMarkdownArtifact(nativeCorpus);
  root.render(<StrictMode><NativeMarkdownHarness artifact={artifact} /></StrictMode>);
} catch (error) {
  root.render(<main className="qa-artifact-error" role="alert"><h1>Native Markdown QA unavailable</h1><p>{error instanceof Error ? error.message : String(error)}</p><p>No browser renderer fallback or invented native output is used.</p></main>);
}
