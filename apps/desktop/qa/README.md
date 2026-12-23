# Native Markdown reader QA (development only)

This is a separate Vite HTML entry, **not the product entry**. It renders the
static artifact `target/qa/markdown-renderer/native-corpus.json` using the real
`ProjectCenterView`, `PreviewPane`, Find, outline and Source components. It never
re-renders corpus Markdown with the TypeScript Markdown parser.

Generate the actual native corpus artifact first. Missing/invalid artifacts are
an error, not permission to fabricate native output or substitute browser HTML.

With the existing desktop development server running, open:

`/qa/native-markdown.html`

The controls switch the supplied synthetic documents and local visual settings.
Only Files, Rendered, Source, Find, tree/tab selection and same-document fragment
navigation are exercised. Other controls are inert and show a QA-only status.
Cross-document/local-file destinations are blocked in this page's capture
handler: it does not exercise the resolver, native IPC or filesystem access.

The visible header/disclosure identify native execution, source hashes, revision,
assertions and evidence boundaries. Preview readiness and limit fields are
synthetic scaffolding, **not** file admission, truncation or disk-read evidence.
The page refuses execution inside a native Tauri host or a production build.

Type-check explicitly from `apps/desktop`, after generating the artifact:

```text
npm exec -- tsc --noEmit -p tsconfig.qa.json
```

`index.html`, `src/main.tsx` and the Vite build configuration are untouched. A
normal product build retains Vite's default `index.html` entry and never imports
this QA page or its native corpus artifact.
