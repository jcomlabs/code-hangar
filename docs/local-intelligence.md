# Retired research design: local interpretation and decision providers

> Historical design, superseded on 2026-09-23. Neither shipped edition includes
> the inference worker, model packs or model settings described below. The
> embedded and SystemOne/Von configuration below is not the current Connector
> contract. Current behavior is documented in
> [Jev Choice and general AI](local-intelligence-and-connector.md); release
> acceptance is governed by the [release checklist](../RELEASE_CHECKLIST.md).
> Commands and qualification blocks below document the retired experiment,
> not steps required to build or release the current product.

The product has two editions, Local and AI Connector. `core` remains a technical
test configuration, not a third product. Product UI stays in English.

The `local_intelligence` feature is independent of `agent_automation`. It adds
host-owned evidence, bounded analysis jobs, model-pack settings and an advisory
policy. It does not authorize mutation or link the outbound provider gateway.
The native `code-hangar-local-model` executable links CPU ONNX/tokenizer support;
the desktop host itself does not need those inference libraries.

## Trust and operation boundaries

- Review facts come from a completed host-owned `OperationPlan`, not a submitted
  frontend/model document. No arbitrary file bodies or absolute paths go to the
  embedded classifier. Names are bounded untrusted clues and token markers are removed.
- Protected/sensitive names are omitted; incomplete/truncated inventory remains
  explicit. Current interpretation offers keep/inspect until executor eligibility
  is attested by the host. Existing reversible-operation controls retain their
  own backup, approval, object binding and execution-time validation.
- `EvidenceBundle`, `DecisionBackend`, `DecisionAssessment` and
  `ModelPackManifest` live in `hangar-intelligence`. TypeScript consumes camelCase
  assessment DTOs. Closed question IDs and policy versions bind results to the
  evidence fingerprint. Unknown, malformed, stale, contradictory or cancelled
  answers cannot become operation authorization.
- One analysis is admitted at a time. A private stdio child loads one model;
  cancellation/timeout kills that child, not the app. Retention is capped at 20
  jobs, results expire after five minutes, and changing profiles cancels results.
  The worker limits itself to one process and 3 GiB committed memory, restricts
  DLL search and explicitly disables ONNX telemetry before creating its session.
- The installed host requires a build-time SHA-256 binding for the worker.
  DLL and model resources have pinned hashes. Signing receipt v3 now binds the
  worker, runtime, licenses and bundled Basic pack. See the
  [release packaging workflow](PACKAGING.md).

## Model packs

Settings → Local analysis → Import model pack → validation → profile selection.
There is no first-run model question or in-app download. Basic/Balanced/Extended
are the only authorized profiles. More parameters are not a quality promise.

`.chmodel` version 1 is a data-only length-delimited container:
`CHMODEL1\n`, little-endian u32 manifest byte count, UTF-8 JSON manifest, then the
exact concatenation of files in manifest order. The compiled catalog must match
the complete manifest. Allowed entries are model.onnx, tokenizer.json,
config.json, LICENSE and evaluation.json. Executables, DLLs, scripts, archive
paths, unknown revisions, extra bytes and mismatched sizes/hashes are rejected.

Import streams into a temporary directory beside the shared catalog's model
store and verifies all bytes before a same-volume rename. The installed directory
includes a fingerprint of the manifest, so a new calibration does not overwrite
an older pack. Import never selects a model. Selection requires qualification and
an atomic configuration write. Failure keeps the previous pack and manual review.

All three initial configurations are currently unqualified. The generated packs
under `.local/model-packs` are development artifacts, not public releases. The
pilot evaluation remains in the private engineering QA record.

## Connector

Decision settings use the additive encrypted `decision_provider_v1` setting.
Existing generative settings are unchanged; their migration never turns on a
decision provider. Embedded is the default. A separately chosen SystemOne
endpoint can be loopback or explicitly remote; redirects and proxies are disabled.

The UI previews the exact JSON and destination before a send. The host rebuilds
the disclosure from its evidence and current configuration, applies the existing
secret gate, checks equality and audits the attempt without storing snippets.
No fallback, automatic discovery or startup request is added. The initial
transport supports unauthenticated endpoints; independent decision credentials
and live OptionMarker quality validation remain unfinished.

For the pinned Von source, configure `VON_BACKEND=option-marker` in the user's
server. The adapter requests `von-latest` and requires the backend to identify as
`von-option-marker`; merely echoing a requested model name is insufficient. It
validates all question IDs, labels, normalized scores and choice consistency.
Transport compatibility alone does not qualify results as advice.

Code explanation continues through the existing generative disclosure gateway.
MCP retains project scopes, metadata-only reads, audit and in-app approvals.
Code Hangar cannot constrain independent tools possessed by another application.
Web tunnels and Internet-exposed MCP servers remain outside this delivery.

## Reproduce development checks

```powershell
cargo test --offline -p hangar-intelligence
cargo test --offline -p hangar-api --features local_intelligence decision_jobs::tests
cargo test --offline -p hangar-ai decision::tests
cargo run --offline -p hangar-intelligence --features onnx --example qualify -- Basic <resources> <runtime-directory>
cargo run --offline -p hangar-intelligence --example pack -- Basic <resources> <new-output.chmodel>
npm run check:security
node scripts/check-local-model-release.mjs
```

The last command currently blocks release by design. Qualification must improve
interpretation over the existing heuristics without increasing false regeneration
signals on an independent test set. Native UI, privacy observation and clean
installation/upgrade/coexistence/uninstall acceptance must identify exact binaries.
