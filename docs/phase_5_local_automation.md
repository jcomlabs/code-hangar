# Phase 5: local automation and the CLI safety harness

Phase 5 lets an explicitly paired tool inspect the local Code Hangar catalogue
and ask a person to review a cleanup proposal. It is optional, Windows-only and
compiled behind `agent_automation`. The default `core` lane and Code Hangar without
the AI Connector do not contain the automation broker, MCP server or CLI.

The command-line client is `code-hangar.exe`. It ships only with Code Hangar AI
Connector and is a thin client: it contains no catalogue or database access, no
cleanup executor, no model runtime and no network client. A running Code Hangar
AI Connector process is the sole policy and mutation authority.

> **Release status:** this document describes the implemented source contract.
> Installer staging, signing, PATH integration and installed end-to-end
> acceptance are separate release gates; this document is not evidence that
> those gates or the product Definition of Done have passed.

## Authority boundary

The flow is deliberately asymmetric:

1. An AI tool calls the fixed `code-hangar` command surface.
2. The CLI validates the protected live-session descriptor and the exact desktop
   process behind the named pipe.
3. The CLI reads its profile credential from Windows Credential Manager and
   sends one bounded `codehangar-agent/2` request.
4. The desktop authenticates the profile, applies its current project and scope
   grants, and computes all catalogue, plan and risk facts itself.
5. For cleanup, the CLI can inspect and then queue a pending request, or file an
   AI total control v2 request (`ask …`, below). It cannot approve or execute
   either.
6. A person reviews the request in Code Hangar. The desktop revalidates current
   evidence and keeps every existing native confirmation, backup, Protected Zone,
   link, lock, journal and recovery rule in force.

Code Hangar's deterministic plan and risk result is authoritative. Jev, Codex,
the calling model and every other model are advisory only. A model answer cannot
create eligibility, mint an inspection capability, choose a destination, pass a
link hold, approve a request or authorize a mutation. The harness does not call a
model automatically.

The retired `AgentPlanExecute` / `agent_plan_execute` workflow is forbidden.
`codehangar-agent/2` does not deserialize that method, and the CLI has no generic
method or raw-parameter escape hatch. Since the owner decision of 13 Oct 2026
(`docs/ai-as-a-client-v3.md`), `app call <action> --args <json object>` calls one
action of Code Hangar's closed action table. It is not a generic method: an action
outside the table, a wrong or extra argument, a missing scope or a project outside
the profile's grants is refused before anything runs.

Three older protocol-v2 names remain deserializable only for a stable migration
response: `request_backup_protected`, `request_move_to_holding` and
`request_permanent_delete`. The dispatcher refuses all three before parsing
their parameters, resolving a target or filing a database row. The guarded
request writer also rejects their legacy row kinds. Existing pending rows from
an older build remain visible and may be rejected; every new AI cleanup filing
must use `cleanup_inspect` followed by `cleanup_request_review`.

## Edition and dependency boundary

| Surface | Code Hangar | Code Hangar AI Connector |
|---|---:|---:|
| Desktop navigation, review and local mutation UI | Yes | Yes |
| Local named-pipe automation broker | No | Yes, behind `agent_automation` |
| `code-hangar.exe` CLI | No | Yes |
| `code-hangar-mcp` stdio server | No | Yes |
| CLI/MCP transport creates an outbound network connection | No | No |

The CLI crate depends only on the bounded local agent transport, the credential
vault wrapper, JSON serialization and Windows APIs. It does not link
`hangar-api`, `hangar-db`, `hangar-mutation`, `hangar-ai`, the MCP server or an
HTTP/DNS/TLS stack. Code Hangar AI Connector can separately contain explicitly
configured AI provider features; those provider calls are outside the CLI
transport and never become cleanup authority.

## Why the CLI and MCP connector both remain

The two interfaces serve different clients and deliberately expose different
capabilities. The CLI is the canonical automation and cleanup safety harness. It
works with any local tool that can start a command, returns one documented JSON
result, can read an explicitly authorised Markdown body, and owns the
`cleanup inspect` then `cleanup request-review` contract. It requires Code Hangar
AI Connector to be running because that process is the sole plan, policy and mutation
authority.

The MCP server remains an optional compatibility and discovery adapter for apps
that natively understand MCP. It gives those apps a typed, scope-filtered tool
catalogue with JSON Schemas and annotations, and it can serve catalogue reads
while the desktop window is closed. Its dedicated tools are body-free; file
contents are reachable only through the `read_body` scope (granted by one-click
Connect) via `call_app_action` → `file_preview`, with private and protected files
still needing the person's Windows yes and `.ssh` never. It does not expose the CLI
cleanup-inspection capability. Managed MCP
registration also owns the supported host configuration and disconnect lifecycle.

The stdio adapter negotiates `2025-06-18`, `2025-03-26` and `2024-11-05`.
The packaged host-fixture smoke exercises `2025-03-26`; local parser and
negotiation tests cover the other two revisions. Framing is one JSON-RPC message
per line. A top-level batch array is rejected explicitly and no batch capability
is advertised.

Both transports translate their fixed surface into `AgentMethod` and enter the
same `hangar-api` dispatcher, scope/project checks, policy gates and audit log.
MCP is not a second authority and feature parity is not a goal: adding a CLI
capability to MCP requires a separate security decision. Code Hangar without the
AI Connector ships neither interface.

Two limits remain explicit. The MCP host configuration contains that host's
scoped token in plaintext inside the same-Windows-user file boundary; the
catalogue stores only its hash, and disconnect removes the config entry and
revokes the credential. Also, `code-hangar-mcp` currently links
`hangar-api/agent_automation`, which transitively links `hangar-mutation`, even
though the fixed MCP catalogue exposes no cleanup or executor tool. The dependency
graph of Code Hangar without the AI Connector excludes this code, the shared dispatcher keeps the executor
unreachable from MCP, and a future feature split should remove that transitive
mutation dependency before the MCP authority surface is expanded.

## Pairing and discovery

A CLI profile uses the public name syntax `1-32` lowercase ASCII letters,
digits or single hyphens. It must start with a letter and cannot end with a
hyphen. `default` is used when `--profile` is omitted.

The AI Connector's native pairing command:

- shows a native Windows confirmation for the exact profile, scopes and project
  IDs, then rechecks those facts after the confirmation;
- generates the random access token inside the Rust authority boundary;
- stores only the token hash in the encrypted catalogue;
- writes and verifies the token directly in Windows Credential Manager under
  service `code-hangar`; production uses account
  `automation-cli/v1/<profile>`, while an isolated QA build uses
  `automation-cli/v1/qa/<qa-app-identifier>/<profile>`;
- never returns the token to JavaScript, the webview, stdout, a command-line
  argument, an environment variable or stdin;
- revokes the new database identity and removes only the exact just-written
  credential if durable pairing cannot finish.

The source implements this native pairing boundary. A release must separately
prove that its Settings UI exposes the intended flow before claiming installed
CLI readiness.

While the production Code Hangar AI Connector is running, it publishes a no-secret
descriptor at:

```text
%APPDATA%\local.codehangar.desktop\automation-runtime\session-v1.json
```

An isolated QA Connector uses the same relative path below its compile-time QA
application identifier instead:

```text
%APPDATA%\<local.codehangar.qa-...>\automation-runtime\session-v1.json
```

The QA CLI is bound to that exact identifier at compile time. A QA binary without
the binding refuses broker requests, and a runtime environment variable cannot
retarget either production or QA to another descriptor or credential namespace.

Its strict schema is `codehangar/automation-session/1`. The descriptor carries
the protocol and edition plus the pipe endpoint, server PID, process creation
time, Windows session ID, user SID, executable image path, a session nonce and a
publication timestamp. It never contains an access token.

The desktop writes the descriptor in private fixed-local storage, rejects
reparse/cloud/hardlink ambiguity, verifies the write, and holds the exact file
without write or delete sharing for the session. The CLI pins and validates the
descriptor path and DACL, then proves the live pipe server's PID, process creation
time, Windows session, SID and image path before loading the credential. A stale,
replaced or mismatched descriptor fails closed.

## Local transport

The broker uses a launch-specific Windows named pipe. The pipe:

- has a protected DACL for the current user and LocalSystem;
- uses `PIPE_REJECT_REMOTE_CLIENTS` and never opens TCP, HTTP, DNS or another
  network listener;
- claims the first pipe instance before publishing the endpoint;
- proves the other process is in the same Windows user and session on both ends;
- uses message mode, bounded request/response sizes and overlapped I/O deadlines;
- serves at most 16 concurrent clients and refuses excess connections.

Each connection carries one request and one response using
`codehangar-agent/2`. The only unauthenticated broker requests are `status` and
the narrowly bound owner revocation verification described below. The CLI
validates the descriptor and exact live broker first for both. It performs the
status exchange before it reads an authenticated profile's credential.

The transport also has one internal framing acknowledgement outside the JSON
agent protocol. After the client has read the complete response, decoded and
validated it, and matched its request ID, it sends the exact message
`codehangar-response-consumed/1`. The server waits for that message before it
disconnects, because Windows may otherwise discard response bytes that the
client has not consumed yet. A missing, truncated or malformed acknowledgement
changes only that connection: the existing I/O deadline closes it and releases
its client slot, without retrying application dispatch. The client treats its
post-validation acknowledgement write as best effort so it can still accept a
complete response from the immediately preceding server implementation. Both
ends ship together in the AI Connector, so this framing fix does not expand or
version the application methods in `codehangar-agent/2`.

## Fixed CLI surface

The CLI accepts typed commands only. Run `code-hangar help` for the exact list.
The current source surface is:

| CLI command | Purpose | Main gate |
|---|---|---|
| `help`, `version` | Return the fixed command catalogue or CLI version without contacting the broker | Local argument validation only |
| `status` | Prove the local broker is live | Descriptor and process identity; no profile token |
| `whoami` | Show the authenticated profile, scopes, projects and live policy switches | Authentication |
| `capabilities` | Show exact server-computed CLI command names in `cliCommands`, plus broker and human-only boundaries | Authentication and current policy |
| `projects`, `context`, `context-files` | List only granted projects and body-free project context | `read_structure` + project grant |
| `nav`, `folder explain` | Navigate the project tree and explain a folder | `read_structure` + project grant |
| `markdown read` | Return a source preview for one allowed file | `read_body` or a live per-file grant; Protected Zones still block |
| `search` | Search bounded, redacted session evidence in one granted project | `history_search` + project grant |
| `graph`, `relationships` | Read the filtered project graph | `read_graph` + project grant |
| `orphans list/check`, `duplicates list/confirm` | Read deterministic cleanup intelligence | `read_graph` + project grant |
| `git`, `adapters` | Read bounded Git metadata or static adapter capabilities | `read_structure` |
| `comments list/add/edit` | Read comments or write only as the paired app | comment scope; writes also need the global AI-write switch |
| `requests` | List only this profile's own queued/resolved requests | `read_structure` |
| `app list` | List the Code Hangar actions this profile can call, their arguments and the permission each needs | Authentication |
| `app call <action> [--args <json object>]` | Call one action of Code Hangar's closed table, as the person would in the app; arguments (one JSON object, up to 16 KiB) are checked against the action's own types and the profile's projects | The action's scope + project grant; changes also need "make changes" on and Pause off; moves, deletes and private files wait for the person |
| `ai-settings` | Read where AI-requested backups and moves go and how moves and deletes are confirmed (read-only) | `read_structure` |
| `ask add-folder`, `ask folder-change` | File a request to add a folder to the projects, or to propose a different backup or recovery folder for AI requests | `read_structure` + "make changes" on + Pause off |
| `ask backup`, `ask move-to-recovery`, `ask delete-files` | File a request to back up, move to the recovery folder or delete one node's files | `build_plan` + `execute_plan` + project grant + "make changes" on + Pause off |
| `cleanup inspect` | Compute a fresh server-owned plan/risk report and, when eligible, mint a capability | `build_plan` + project grant |
| `cleanup request-review` | Consume that capability and queue one pending human review | `build_plan` + `execute_plan` + current "make changes" policy |
| `revocation verify` | Verify the exact rejected owner QA request after its profile was revoked | Exact request ID + profile-bound 96-bit owner receipt; no profile token |

`help.data.commands` is the complete syntactic allowlist. The authenticated
`capabilities.data.cliCommands` object is its live server-side projection for the
paired profile: `direct` and `queued` contain exact CLI command spellings, and
`conditional` explains `markdown read` when only a short-lived per-file grant
could make one target available. The older top-level `direct`, `queued` and
`humanOnly` fields use the shared broker vocabulary for protocol-v2 clients;
they must not be treated as CLI command text. In particular, the broker's
`plan.preview` method has no CLI parser route. The CLI exposes only the fixed
catalogue spellings: there are no implicit flag aliases, and omitting the command
is a usage error rather than a fallback to `help`. It accepts no arbitrary method
name; the only JSON it accepts is the `--args` object of `app call`, validated
against the closed action table.

Project IDs are explicit. A profile granted project A cannot use a project or
node from project B. Shared-node results are filtered to granted memberships.
Loose sessions are not returned when they cannot be proven to belong to an
allowed project. Read grants never override sensitive-file or Protected Zone
policy.

The following options are rejected across the CLI, including `--flag=value`
spellings:

```text
--yes --force --method --token --access-token --credential --params
--json-params --plan --plan-json --destination --confirmation-token
```

There is no CLI command to approve, resolve or execute a request. Restoring from a
recovery folder and asking for a permanent delete of an item in a recovery folder
or a backup are reached through `app call` (see `docs/ai-as-a-client-v3.md`); a
permanent-delete request waits for the person. Since the owner decision of 12 Oct 2026 (AI total
control v2), `ask delete-files` may FILE a delete request: the person confirms it
with two Windows questions (the second shows the exact list) or in the request
list, and only the running desktop carries it out. The `ask` commands return
`queued`; follow them with `requests`. Destinations always come from the person's
settings. The CLI cannot supply a plan, risk result, destination, link-hold
decision, native confirmation token or model verdict. See SECURITY_INVARIANTS.md,
"AI total control v2", for the full rules.

## Cleanup inspect and request-review

Cleanup automation is a two-step, queue-only protocol.

### 1. Inspect

`cleanup inspect` accepts one target node, a plain action label and exactly one
of these operation classes:

- `backup-protected`
- `move-to-holding`

Inspection is read-only. The desktop resolves the target's granted project,
builds the `OperationPlan` and risk report, and reports deterministic blockers.
It refuses to mint a capability when, among other checks, the profile lacks
request authority, AI changes are paused, "make changes" is off, evidence
is stale/partial/truncated, relationships are incomplete, or retained items are
present.

When eligible, the result schema `codehangar/cleanup-inspection/1` includes an
opaque 64-character `inspectionId` valid for ten minutes. The catalogue stores
only its BLAKE3 hash. The capability is bound to:

- the authenticated profile and its authority epoch;
- current scopes, project grants and global policy switches;
- the operation class, target, project and action label;
- whether protected data was requested;
- native target identity, scan generation and mutation scope;
- exact plan and risk-report digests.

The response explicitly reports `modelAdviceAuthority: "advisory_only"`.

Example shape:

```powershell
code-hangar --profile codex cleanup inspect `
  --target-node-id 123 `
  --operation move-to-holding `
  --action-label "Review generated cache for holding"
```

### 2. Request review

The caller passes the exact opaque inspection value and a caller-chosen stable
idempotency key:

```powershell
code-hangar --profile codex cleanup request-review `
  --inspection-id <64-lowercase-hex-characters> `
  --client-request-id codex:project-42:cleanup-001
```

Before queueing anything, the desktop reauthenticates the profile and recomputes
its authority, scope, project, plan, risk and current target evidence. A change,
expiry, revocation, blocker or mismatch fails closed. It consumes the inspection
and creates the pending request plus audit record in one database transaction.

The inspection is one-use. Retrying the exact same request digest with the same
`clientRequestId` returns the original request instead of creating a duplicate;
reusing that ID for different details is rejected. A successful response uses
schema `codehangar/cleanup-review-request/1`, status `awaiting_human` and
`executed: false`.

Queueing does not copy, move, restore or delete a byte. The person still chooses
the mode and any destination in Code Hangar, handles protected-data and link-hold
decisions, and completes the existing native confirmations. Approval rechecks
live agent authority and cleanup evidence again.

The scope name `execute_plan` is retained for database compatibility; Settings
shows it as **Make changes and ask to delete**. For `cleanup request-review` it
means only “may ask Code Hangar to queue this reviewed cleanup class”. Through
`app call` it also gates the reversible changes (backups, file edits, putting files
back) and asking to move or delete, all only while "Let AI apps make changes" is on.
It never lets the tool approve a request.

### Owner revocation receipt

The owner acceptance helper creates its review idempotency key as
`owner-qa:<profile>:<24-lowercase-hex>`, using 12 cryptographically random
bytes. After the owner rejects that exact request and revokes the profile, the
helper runs:

```powershell
code-hangar --profile <profile> revocation verify `
  --request-id <request-id> `
  --client-request-id <owner-qa-receipt-id>
```

This guest method accepts only that strict, profile-bound receipt shape. In one
database transaction it verifies the exact consumed inspection and request,
their target and digests, the exact atomic `request_rejected` audit for this
request and its human rejection time, a rejected result with no execution
result, the bound agent disabled, its authority epoch advanced exactly once,
zero live read grants, and an allowed revoke audit after the rejection. It also
refuses the old receipt if another row with the same canonical CLI profile is
already enabled or being paired. Success returns only fixed booleans and a count
under `codehangar/cli-revocation-attestation/1`; it returns no agent, profile,
project or target metadata. Automatic expiry cannot satisfy the human-rejection
proof. Every invalid, missing or mismatched proof gets the same refusal.
Replaying a valid proof does not append another successful verification audit
row. MCP has no tool name or method mapping for this CLI-only guest proof.

Run this verification before using **Forget** on the disabled profile, because
Forget removes the bound request and inspection evidence. The helper separately
runs authenticated `whoami` and requires `authentication_required` to show that
the local Credential Manager entry is absent. A missing, changed or rejected
local credential never establishes server-side revocation.

## Machine-readable output

Every invocation writes exactly one JSON document to stdout using schema
`codehangar/cli-response/1` and then exits. The envelope contains:

```text
schema, ok, command, status, requestId, clientRequestId,
data, warnings, error { code, message, retryable }
```

Success uses exit code `0`, including a request whose status is
`awaiting_human`. Callers must inspect both `ok` and `status`; code `0` does not
mean a cleanup ran.

| Exit code | Meaning |
|---:|---|
| `0` | Command succeeded; a cleanup request may still be only `awaiting_human` |
| `2` | Invalid arguments or typed schema |
| `10` | Authentication or pairing failure |
| `11` | Scope or policy rejected the request |
| `12` | Stale, expired, changed, idempotency-conflicting or replayed capability/request |
| `13` | Requested object was not found |
| `20` | Desktop broker unavailable |
| `21` | Descriptor, peer identity, protocol or local transport rejected |
| `22` | Verified broker timed out |
| `70` | Internal or unsupported-platform failure |

The CLI removes credential-, endpoint- and profile-path fields from broker
results, redacts reflected token-shaped data from public errors, bounds
diagnostics, and wipes its token copies after the exchange.

## Audit, revocation and current-policy checks

Authenticated requests follow the same dispatcher as connected-app requests.
The encrypted activity log records the authenticated app, method, allowed/denied
status, bounded diagnostic detail and timestamp. It does not store raw tokens,
request/response bodies, transcript snippets or file bodies.

Revocation disables the profile, increments its authority epoch and invalidates
its read grants and outstanding inspection capabilities. CLI-profile revocation
also removes the exact Credential Manager value it observed; if the credential
changed concurrently, Code Hangar leaves the newer value untouched and reports
that manual review is required. Queue and approval paths recheck live authority,
so a request cannot preserve rights removed after inspection.

The owner QA revocation attestation is the only credential-free data check
beyond `status`. It is bound to the exact high-entropy owner receipt and reveals
no profile metadata. The local `authentication_required` result is recorded as
a separate credential-absence check and is never treated as the revocation
proof.

## Same-user trust boundary

The transport stops remote, cross-user, cross-session, stale-process and
endpoint-squatting attacks. It is not a sandbox between programs already running
as the same Windows user.

A hostile process with that user's rights may be able to read that user's
Credential Manager entries, observe user-owned files, or invoke other operations
the user can invoke. If it obtains a paired CLI credential, it can act within
that profile's current scopes and project grants. It still cannot make the broker
bypass its server-side policy or execute cleanup through this CLI, but this is
not a containment boundary for a compromised Windows account.

Pair only tools you trust to run under the account, grant the fewest projects and
scopes needed, use separate profiles when useful, and revoke a profile when it is
no longer required.

## AI Connector command on the user PATH

The Code Hangar AI Connector installer registers its install directory in the
current user's `PATH` only after verifying that `code-hangar.exe` is present.
Code Hangar installers without the AI Connector do not register the CLI. The ownership receipt distinguishes an absent value,
`REG_SZ` and `REG_EXPAND_SZ` and records the complete prior and owned text plus
both registry types.

An install directory containing `;` or `%` is not registered in `PATH`. A
semicolon would split one owned directory into several components; a percent
marker could expand to a different directory in `REG_EXPAND_SZ`. The application
can still be installed there, but the bare `code-hangar` command is deliberately
left unavailable until the path ambiguity is removed.

An existing `PATH` keeps its exact registry type. A newly created value uses
`REG_EXPAND_SZ`; uninstall restores absence when the value was originally absent.
If no outside edit occurred, uninstall restores the exact prior text, type and
presence. If another tool changed the text or type, Code Hangar removes only one
unambiguous owned component and preserves that current type and presence.
Duplicates, unsupported registry types, incomplete metadata and receipts from
the older text-only format are left untouched for manual repair. Every write is
read back and verified for both text and type before its ownership receipt is
considered complete or removed.

## Development gates

The local automation source lane is exercised with:

```powershell
pwsh -NoProfile -File scripts/local-ci.ps1 -AgentAutomation -SkipTauriBuild
```

Release claims additionally require the repository's locked/offline build,
dependency-boundary, signing, packaging, installer, absence from Code Hangar without the AI Connector and
installed end-to-end acceptance gates. Passing a unit or source gate alone does
not prove those release properties.
