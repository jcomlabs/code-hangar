# AI total control, v2 (design)

Owner decisions of 13 Oct 2026. Connected AI apps (MCP) and command-line AI tools
(the CLI) can ask Code Hangar to do what a person can do in the app, with the same
guard rails. The AI never executes anything itself and never approves its own
request; the running desktop app executes, as the person, after a confirmation the
AI can't answer.

## What an AI can ask for

| Request | Confirmation | Executed by |
|---|---|---|
| Add a folder to the projects and scan it | in the AI app (MCP elicitation); otherwise a Windows question | desktop |
| Back up files of a project | in the AI app (MCP elicitation); otherwise a Windows question | desktop |
| Move files to the recovery folder | the person's choice in Settings: Windows question (default) or the app's request list | desktop |
| Delete (back up then delete, Recycle Bin, delete permanently) | same as move | desktop |
| Change one of its allowed settings (backup folder, recovery folder) | always a Windows question showing old and new | desktop |

Never, not even as a request: the AI's own permissions and projects, Pause all AI
changes, Let AI apps make changes, the confirmation modes, the internet
permission.

"In the AI app" means MCP `elicitation/create`: Code Hangar asks the client app to
show a form to the person. The model doesn't see or answer it. The CLI has no such
channel, so its index and backup requests use the Windows question. An elicitation
answer is accepted only for indexing and backup, which the owner judged harmless
(reading a folder, copying files); it is never accepted for move, delete or settings.

## Fixed rules (kept from v1)

- Destinations come from Settings, chosen by the person: "Backup folder for AI
  requests" and "Recovery folder for AI requests". The AI reads where they are and
  can only propose a change. With none set, the request goes to the request list.
- Every request is bound to the requesting AI tool, its scopes and projects, and its
  authority epoch; revoking the tool kills its pending requests.
- Pause all AI changes refuses filing and approval.
- Only folders added to the projects can be backed up, moved or deleted (the guard
  rail of b193977). A folder the AI asked to add is granted to that AI tool only
  when the person approves the add.
- Private and protected files always stay (Keep policy); an AI request can't include
  them.
- A link hold can't be passed by an AI request: the request goes to the request list
  with the reason, for the person to decide in Review & clean.
- The plan is built fresh by the desktop at execution time, the question shows the
  exact counts, sizes and destination, and the existing native grants, re-reads,
  journal and executors run unchanged.

## How it flows

1. The AI tool files a request (MCP tool or CLI command). Filing changes nothing.
2. For elicitation kinds on MCP: the MCP process asks the client app; Accept marks
   the row `confirmed_in_ai_app`; Decline or Cancel rejects it.
3. The desktop's AI request worker (a background thread in the running app) picks up
   rows every second:
   - `confirmed_in_ai_app` (index, backup only): executes.
   - Windows-question mode: shows the Windows question; Yes executes, No rejects.
   - Request-list mode: leaves it for Settings › Requests waiting for your approval.
4. The result (done, refused with reason, waiting) is written to the row; the MCP
   tool or CLI command waits up to 2 minutes for it and otherwise answers
   `awaiting_human` with how to follow it (`list_my_requests` / `code-hangar requests`).
5. If Code Hangar isn't open, the request waits and the AI is told so.

## Invariants that change (SECURITY_INVARIANTS.md)

The CLI/MCP may now file add-folder, backup, move, delete and setting requests;
execution and approval stay in the desktop. Lines to update: 476-486 (CLI may not
file cleanup beyond review), 593-594 and 610-615 (MCP stops before cleanup),
669-678 (executors unreachable from MCP: still true, MCP only files), 800-802
(Review & clean delete modes only by a person in the app: now also on a person's
confirmation of an AI request). Kept: 430-456, 467-475, 487-492, 506-510, 650-653,
735-789, 916-935, 968-969, 81, 85.

## Proof

- An AI that answers its own question can't get anything executed: the MCP tool has
  no "confirm" argument, the CLI has no `--yes`, and an elicitation answer is only
  read from the client's JSON-RPC response to the server's own request id.
- Tests per kind: filed, confirmed, executed as the user, audited; declined; revoked
  mid-way; paused; link hold; private files kept; destination from Settings only.
- Adversarial review by an independent agent before release.
