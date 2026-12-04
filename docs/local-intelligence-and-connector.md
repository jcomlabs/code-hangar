# Local evidence and the two AI Connector entries

Embedded experimental model profiles are not included. Projects, Review & clean, Recovery and Explorer entry are available independently of the optional AI connections. No model package is required for release.

| Capability | Local | AI Connector |
|---|---|---|
| Projects, local evidence, review, recovery | Yes | Yes |
| Embedded model, worker or model-pack selection | No | No |
| Jev structured removal advice | No | Optional, explicit cloud request |
| General AI learning and code explanation | No | Existing separately configured gateway |
| Deeper integration through a connected application | No | Local MCP or the paired CLI, project scopes, audit; moves and deletes wait for the person |
| Automatic fallback, model download, telemetry | No | No |

## 1. Jev structured decisions

Uses TypeSafe **Choice**, rather than Score (ordered rubric) or Noul (binary proposition), because the intended outcomes are three distinct choices: yes, no, needs user review. Code Hangar asks for the latest Jev, so a new Jev release (1.14 and later) keeps working without a new Code Hangar. TypeSafe must return the concrete Jev revision that answered. OpenRouter may return either a permitted concrete Jev revision or the exact requested latest alias; Code Hangar shows the identifier the provider returned (for example, "Answered by Jev · jev-1.13.0"). The release live smoke is stricter and requires a concrete revision. Every other check of the answer (the question, the three labels, the scores, the matching choice and the confidence) applies unchanged.

In Settings › AI assistance › **Second opinion**, **Who answers?** selects Off, Jev or General AI. Choosing Jev reveals **Where Jev runs** and the connection for the selected destination. General AI uses the service configured for Explain with AI. Jev runs at TypeSafe (fixed `https://api.typesafe.ai/v1/systemone`, asks for `jev-latest`; an answer must name a Jev revision: `jev-` then dot-separated numbers, optionally followed by a dated build `-YYYYMMDD`, such as `jev-1.13.0` or `jev-1.14`), at OpenRouter (fixed `https://openrouter.ai/api/alpha/decisions`, asks for `~typesafe/jev-latest`; an answer must name a Jev revision, bare or under `typesafe/`, such as `typesafe/jev-1.13` or `typesafe/jev-1.13-20260917`, or that alias exactly) or at another address (a System One-compatible server; with no model name typed it asks for `jev-latest`). Each place has its own Windows credential-vault account; the OpenRouter key for Jev is stored for `https://openrouter.ai` only and is never used by General AI, even when General AI also uses OpenRouter. Keys never cross entries: a key given only for cheap Jev calls is never charged for general AI, and General AI's key is never used by Jev, so a person who wants both types an OpenRouter key twice. General AI reads only its own accounts (`ai-provider-api-key`, and the legacy `anthropic-api-key`); Jev reads only `jev-decision-api-key`, `jev-openrouter-decision-api-key` and `jev-compatible-decision-api-key`. A test pins that neither entry can read the other's. Second opinion asks the entry saved as its default (`second_opinion_v3`: `off`, `jev` or `general`), and the person can pick the other entry for one ask. Settings saved in `jev_decision_provider_v2` are migrated on read without guessing (`jev` → Jev at TypeSafe, `jev_compatible` → Jev at another address, `explain_ai` → General AI, anything else → off), and every save also writes a v2 projection an earlier build can read (Jev at OpenRouter projects to off), with a check of that projection: if an earlier build changes the v2 record afterwards, that newer v2 choice wins, and a v3 record this build can't read loads as off. Old Von/SystemOne settings and local model selections are not reinterpreted. Saving settings sends nothing.

From Review & clean, preview the destination and exact evidence, then explicitly send. The host builds evidence from a completed plan and rebuilds it before preview/send and after the response. Facts, coverage, blockers and omissions are supplied; credentials, absolute paths, internal project IDs and file bodies are excluded. Secret checks apply to the complete evidence. Redirects are disabled, the response is bounded to 64 KiB, and the request times out after 30 seconds. There is no fallback.

Responses must contain the exact question and three labels, normalized finite scores, a matching top choice, finite confidence and the expected model identity. Invalid or stale results are rejected. A yes never creates executor eligibility or a mutation token. The current evidence builder does not attest positive execution eligibility, so yes remains explicitly qualified by the host's unresolved checks. No confidence cutoff is claimed to certify safe deletion.

The UI shows advice and limitations, not a percentage called safety. Results expire after five minutes and disappear when the review identity changes. Dismissing an already-sent request ignores its eventual response; it cannot recall data already delivered to TypeSafe. File changes still use existing local confirmation, protection, backup and recovery checks.

### Second opinion the first time

The first time a person reaches one of the four removal decisions (Delete and Move in Review & clean, Delete permanently in Recovery, removing a project from AI apps' lists) while Second opinion was never set, a small card asks: "Want a second opinion before removing files? It's advice only." with **Use Jev**, **Use General AI** and **Not now**. Use Jev or Use General AI saves that entry as the default (or opens its setup and saves it once it is set up); Not now means the question isn't asked again, and **Offer a second opinion again** in Settings › AI assistance › Second opinion brings it back. Choosing a default in Settings answers the question too. The answer is remembered on this PC (browser storage of the app window) and never changes, blocks or enables the removal itself. The Help guide "AI and second opinions while you clean up" shows both ways.

### Keys set up by an AI (AI Connector only)

An AI working for the person may set Code Hangar up in one of two ways. Neither exists in Code Hangar (Local). The key is never shown, logged or sent anywhere, and nothing is used until the person says so.

**A. Windows Credential Manager.** The AI saves the key as a generic credential (any user name) under one of these agreed names:

| Credential Manager name | Entry it fills |
|---|---|
| `code-hangar-import/jev-typesafe` | Jev at TypeSafe (the TypeSafe key) |
| `code-hangar-import/jev-openrouter` | Jev at OpenRouter (an OpenRouter key used only for Jev) |
| `code-hangar-import/general-ai` | General AI (its online service's API key) |

For example: `cmdkey /generic:code-hangar-import/jev-openrouter /user:code-hangar /pass:<key>`. Settings › AI assistance then says "A key for Jev at OpenRouter was found in Windows Credential Manager. Use it?" with **Use this key**, **Not now** and **Remove it**. Use this key checks the key by the entry's own rules, saves it into that entry's own slot (Jev's OpenRouter key bound to `https://openrouter.ai` as when typed in Settings) and deletes the waiting credential; a key the rules refuse stays where it was and nothing is saved. When the entry already has a key, the offer says "This replaces the key already saved for …" and Use this key asks a second time before replacing it. A General AI key names General AI's saved online service (for example api.openai.com), whichever General AI option is in use: while the local AI model on your PC or the Codex app is in use it says "Saved for api.openai.com, used when you choose Online AI service." It is saved bound to that service's origin, it can't be used while no online service address is saved yet, and it is refused if General AI's online service changes before the click. Remove it deletes the waiting credential without using it. Each move is recorded in the connected-app activity log (without the key). Jev at another address has no agreed name, because its key is bound to an address the person types.

**B. Connected AI apps.** A connected app never sends or sees a key. When it needs one, it asks with the `request_key_entry` app action, naming only the entry (General AI, Jev at TypeSafe or Jev at OpenRouter). For General AI the online service address saved at that moment is recorded with the request, and the key is saved for that address. Code Hangar then opens Windows' own key window (CredUI), naming the app and exactly where the key will be sent; the person types the key there and it goes straight into Code Hangar's key store, never through the web page or the app. If the window is closed, the request waits in Settings › AI assistance › Connected AI apps under "Keys AI apps asked you to type", with a button that opens the same window again. Once a key is saved for what was asked, the request closes and the app learns only that a key is now saved. The older `request_key_save`, which let an app send a key that Code Hangar held in memory until the person confirmed twice, was retired on 31 Oct 2026; an old request of that kind still waiting is closed as no longer supported, without saving anything.

## 2. General AI: learning and deeper integration

Keep the existing explanation, walkthrough, follow-up and selected-content gateway with request preview, secret protection and its own provider/key. A local AI model on your PC remains an option for this general capability; Code Hangar does not bundle that model. Existing general settings are preserved.

**Options side by side.** General AI's three options (a local AI model on your PC: address and model; an online AI service: address, request format, model and key; ChatGPT through the Codex app: Codex path and model) each keep their own saved settings (`general_ai_options_v1`). Settings › AI assistance › General AI lists them under **Your options**, and **Use** makes one the option in use with one click, with its saved details: no key or address is typed again and nothing is sent. Choosing an option under Where answers come from shows its saved details. Explain with AI and Second opinion's "General AI" use the option in use; a switch while a Second opinion is prepared or on its way voids it. The online service's key stays saved while another option is in use, bound to the origin (scheme, host and port) of the address it was saved for, and is sent only there. Saving another online address never sends the old key to it: Settings says "The saved key is for api.openai.com, so it isn't sent to openrouter.ai", and the person types the new service's key or confirms twice that the saved key is for it. A database from an earlier build loads its single option losslessly as that option, still in use; its key (which recorded no service) is bound to the online service when that was the option in use, and otherwise waits for the person's confirmation.

**Codex with ChatGPT OAuth** is an additional general provider. In Settings → AI
assistance → Set up Explain with AI, select **ChatGPT sign-in through the Codex app** and the
absolute path to a trusted installed `codex.exe`. Sign in through Codex itself;
Code Hangar never asks for or copies OAuth tokens. Leave Model blank to use the
model configured in Codex, or select an explicit supported model. Save does not
send project text. **Test and save** sends a fixed ping; an explanation requires the
existing content preview and separate send action.

This option sends approved content to OpenAI through the installed Codex App
Server; it is not offline AI. It uses one ephemeral explanation at a time, with
inherited tools and connected integrations disabled. It does not turn Codex into
a managing application or grant file-change permissions. No API-key fallback is
attempted. Stop Codex request terminates the owned request; already transmitted
content cannot be recalled. The usage meter is an estimate, not a Codex account
quota or an enforced output limit. An outdated executable, missing login or
incompatible inherited configuration reports an error. After a Codex update,
select its current executable if the previous path no longer exists.

Connected applications use local MCP or the paired CLI, project scopes and the audit log. One-click Connect grants every scope for the projects the person chose, so file contents are reachable through the `read_body` scope via `call_app_action` → `file_preview`; private and protected files still need the person's Windows yes, and `.ssh` never. Reversible changes run only while "Let AI apps make changes" is on and "Pause all AI changes" is off; moves and deletes always wait for the person's confirmation (see [AI tools as clients](ai-as-a-client-v3.md)). These guarantees apply to Code Hangar's tools, not independent tools another application may have. Web tunnels/public MCP hosting remain out of scope.

## Distribution and validation

Shipping feature sets are `mutation` for Local and `agent_automation` for Connector. Research-only `local_intelligence` source remains available for reproducing historical results, but is not enabled in either installer. No worker, ONNX runtime or `.chmodel` is included. Signing evidence records retirement; model qualification is no longer a packaging prerequisite. Signing, artifact identity and installer acceptance remain mandatory.

Sources: [TypeSafe primitives](https://docs.typesafe.ai/introduction), [HTTP API](https://docs.typesafe.ai/api), [confidence semantics](https://docs.typesafe.ai/confidence).
