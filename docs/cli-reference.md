# Command-line reference

`code-hangar` is the command-line client of **Code Hangar AI Connector**. Any AI tool, script or person that can run a terminal command on this PC can use it to read projects, call Code Hangar's actions and ask for file changes. Code Hangar without the AI Connector doesn't include it.

The command holds no project list, no database code, no file-changing code and no network client. It sends one request to the running Code Hangar over a local Windows named pipe, prints one JSON document and exits. Code Hangar must be running: with its window open or minimized, or closed to the notification area.

What an action may do, and what Windows asks the person, is the same for this command and for apps connected through MCP. See [What a connected AI app can do](ai-apps-reference.md).

## Pair a profile

A profile is one named access. Pair it in **Settings › AI assistance › Use Code Hangar from the command line › Pair a CLI profile**:

1. Type a profile name, choose its permissions and choose at least one project.
2. Windows shows a question with the exact profile, permissions and projects. Code Hangar checks them again after you say Yes.
3. The profile works from that moment. There is no key to copy.

A profile name has 1 to 32 characters: lowercase letters, digits and single hyphens. It starts with a letter and doesn't end with a hyphen. A command without `--profile` uses the profile named `default`.

To change a profile's permissions or projects, use **Remove access** and pair it again. Pairing a name that is already paired is refused.

The installer adds its own folder to the current account's `PATH`, never to the machine's. When it can't change that `PATH` safely, for example because it is very long, it keeps your entries, finishes installing and names the folder to add by hand (a silent install names nothing). A terminal that was already open has to be opened again to find the command. Uninstalling removes only the entry the installer owns.

## Where the credential is kept

- Code Hangar creates the profile's access token as 32 random bytes. The token never reaches the app's window, the command line, an environment variable or the output.
- The token is stored in Windows Credential Manager, under the service `code-hangar` and the account `automation-cli/v1/<profile>`.
- Code Hangar's encrypted project list keeps only a hash of the token.
- **Remove access** asks Windows first, stops the profile and then deletes the credential. If Windows can't delete it, Code Hangar names the account so you can remove it yourself. The profile stays stopped either way.

Any program running under the same Windows account can read that account's Credential Manager. A stolen token is still limited to the profile's permissions and projects.

## How a request travels

While it runs, Code Hangar publishes a small description of its session in its data folder, at `automation-runtime\session-v1.json`. It names the pipe and the exact Code Hangar process, and holds no secret. The command:

1. reads and validates that file;
2. proves that the pipe belongs to that exact process, in the same Windows account and session;
3. only then reads the credential and sends one request.

The pipe accepts only the current account and Windows itself (LocalSystem), and refuses connections from other computers. The protocol is `codehangar-agent/2`.

## How to call it

```text
code-hangar [--profile <name>] <command> [options]
```

- `--profile` goes before the command.
- An option is written `--name value`. `--name=value` is refused, and so is an option given twice.
- Numbers are plain decimal digits. IDs are greater than zero.
- At most 128 arguments, and 16 KiB in one argument.
- `--help` and `--version` don't exist: use `code-hangar help` and `code-hangar version`.
- These options are refused wherever they appear, so no command can carry an approval, a key or a hand-made plan: `--yes`, `--force`, `--method`, `--token`, `--access-token`, `--credential`, `--params`, `--json-params`, `--plan`, `--plan-json`, `--destination`, `--confirmation-token`.

## Commands

The last column names the permission the profile needs. [Permissions](ai-apps-reference.md#permissions) says what each one gives.

### About the command and the profile

| Command | What it returns | Permission |
|---|---|---|
| `help` | Every command with its options, as JSON. Works without Code Hangar running | none |
| `version` | The version of the command. Works without Code Hangar running | none |
| `status` | Whether Code Hangar is running and answering. Reads no credential | none |
| `whoami` | The profile, its permissions and projects, and whether AI changes are on or paused | paired |
| `capabilities` | What this profile can use now, and which commands ask the person | paired |
| `requests` | This profile's own requests and their state | `read_structure` |
| `ai-settings` | The folders for AI requests and how moves and deletes are confirmed | `read_structure` |
| `adapters` | The AI apps and tools Code Hangar knows how to read | `read_structure` |
| `revocation verify --request-id <id> --client-request-id owner-qa:<profile>:<24 hex digits>` | A receipt that a test profile's access was removed. Used by Code Hangar's own test tools | none |

### Reading projects

| Command | What it returns | Permission |
|---|---|---|
| `projects` | The profile's projects | `read_structure` |
| `context --project-id <id>` | The project and the names of its context files, without contents | `read_structure` |
| `context-files --project-id <id>` | Its context files, such as AGENTS.md | `read_structure` |
| `nav --project-id <id> [--parent-nav-id <id>] [--limit <1-500>] [--offset <0-1000000>]` | One folder's contents, page by page | `read_structure` |
| `folder explain --nav-id <id>` | What a folder holds and what depends on it | `read_structure` |
| `git --project-id <id>` | The project's Git state | `read_structure` |
| `markdown read --node-id <id>` | A Markdown file's text | `read_body`, or the person's permission for that file |
| `search --project-id <id> --query <3-512 characters> [--limit <1-50>]` | Matches in the project's AI conversations | `history_search` |
| `graph --project-id <id> [--limit <25-1000>]` | The project's map of files and links | `read_graph` |
| `relationships --project-id <id> --node-id <id>` | What an item links to and what links to it | `read_graph` |
| `orphans list --project-id <id> [--min-size-bytes <n>] [--asset-kind <kind>] [--min-confidence low\|medium\|high] [--include-partial] [--limit <1-200>]` | Files nothing seems to use | `read_graph` |
| `orphans check --project-id <id> --node-id <id>` | Whether one item seems unused, and why | `read_graph` |
| `duplicates list --project-id <id> [--min-size-bytes <n>] [--file-kind <kind>] [--limit <1-100>]` | Files that look like duplicates | `read_graph` |
| `duplicates confirm --node-id <id>` | Whether a file's look-alikes have the same content | `read_graph` |

`markdown read` refuses a file with more than one name on disk (a hard link), and a file that also belongs to a project the profile wasn't given. The text quoted from a linking file in `graph` answers is left out without `read_body`.

### Comments

| Command | What it does | Permission |
|---|---|---|
| `comments list --project-id <id> --node-id <id>` | Lists an item's comments | `comments_read` |
| `comments add --project-id <id> --node-id <id> --body <1-8192 characters>` | Adds a comment | `comments_write` |
| `comments edit --comment-id <id> --body <1-8192 characters>` | Edits a comment this profile wrote | `comments_write` |

Writing also needs **Let AI apps write comments** on.

### Code Hangar's own actions

| Command | What it does | Permission |
|---|---|---|
| `app list` | Lists every action an AI app can call, with its arguments and permission | paired |
| `app call <action> [--args <JSON object>]` | Calls one action | the action's own |

`app call` reaches the same closed list of actions as a connected app's `call_app_action`. An unknown action, an unknown or wrong argument, a missing permission or a project outside the profile is refused before anything runs. The JSON object is at most 16,384 characters. For example, in PowerShell 7:

```powershell
code-hangar app call file_preview --args '{"nodeId": 42}'
```

### Asking for file changes

All of these need **Let AI apps make changes** on and **Pause all AI changes** off. The command only files the request and returns at once: Code Hangar carries it out, after the person confirms where the table says so. Follow it with `requests`. One app can have at most 10 requests open.

| Command | What happens | Permission |
|---|---|---|
| `ask add-folder --path <folder>` | Adds and scans a folder. No question: it changes no file, and a folder that is too broad or already in Code Hangar is refused | `read_structure` |
| `ask backup --node-id <id>` | Copies the files to the backup folder for AI requests. No question: the files stay where they are | `build_plan` and `execute_plan` |
| `ask move-to-recovery --node-id <id>` | Backs the files up and moves them to the recovery folder. The person confirms | `build_plan` and `execute_plan` |
| `ask delete-files --node-id <id> --way backup-then-delete\|recycle-bin\|delete-permanently` | Deletes the files. The person confirms, twice when Windows asks | `build_plan` and `execute_plan` |
| `ask folder-change --setting backup-folder\|recovery-folder --folder <folder>` | Changes a folder for AI requests. Windows asks | `read_structure` |

Paths have at most 1,024 characters.

### Cleanup check with a review

| Command | What it does | Permission |
|---|---|---|
| `cleanup inspect --target-node-id <id> --operation backup-protected\|move-to-holding --action-label <1-160 characters> [--include-protected]` | Builds a fresh cleanup check and says whether it can be queued. Changes nothing | `build_plan` |
| `cleanup request-review --inspection-id <64 hex digits> --client-request-id <1-128 characters>` | Puts that exact inspection in the person's list | `build_plan` and `execute_plan` |

- An inspection is valid for 10 minutes and works once. `queueBlockers` in its answer says why it can't be queued, when it can't.
- `request-review` also needs **Let AI apps make changes** on and Pause off. The request expires after 30 minutes.
- Sending the same `--client-request-id` with the same details returns the first request instead of a second one. It accepts letters, digits, `.`, `_`, `-` and `:`.
- The command never approves or carries out a cleanup. The person reviews it in Code Hangar, which checks everything again.

## Output

Standard output carries exactly one JSON document on one line, whether the command worked or not:

```json
{"schema":"codehangar/cli-response/1","ok":true,"command":"projects","status":"ok","requestId":"cli-…","clientRequestId":null,"data":{},"warnings":[],"error":null}
```

- `status` is `ok`, `awaiting_human`, `processing`, `approved` or `rejected` when the command worked, and `failed` when it didn't.
- When it worked, `data` can still be `null`: the answer is that there is nothing, for example a project you never marked as reviewed.
- When it failed, `data` is `null` and `error` holds `code`, `message` and `retryable`.
- `requestId` identifies this call. `clientRequestId` is the one the caller sent, if any.
- Fields that could hold a token, a key, a password or the session's own address are removed from every answer.

`help` returns the commands and their options under `data`, in the schema `codehangar/cli-help/1`.

## Exit codes

| Code | `error.code` | Meaning |
|---:|---|---|
| 0 | | It worked |
| 2 | `invalid_arguments` | The command or an option is wrong |
| 10 | `authentication_required`, `authentication_rejected` | The profile isn't paired, or its access was removed |
| 11 | `policy_rejected` | A permission, a project, a switch or a safety rule refused it |
| 12 | `stale_or_replayed` | The inspection or request expired, was already used, or something changed |
| 13 | `not_found` | There is no such item |
| 20 | `broker_unavailable` | Code Hangar isn't running. Retryable |
| 21 | `session_descriptor_rejected`, `peer_identity_rejected`, `protocol_error`, `transport_error` | The connection couldn't be trusted or broke. Only `transport_error` is retryable |
| 22 | `broker_timeout` | No answer in time. Code Hangar may still be doing it: read the next section before you ask again |
| 70 | `internal_error`, `unsupported_platform` | The command itself failed, or it couldn't write its output |

Codes 10 to 13 are chosen from the words of Code Hangar's refusal, so a refusal can sometimes get a neighbouring code. Read `error.message` for the exact reason.

## Limits

- **Waiting.** The command waits at most 15 seconds for each step of reaching Code Hangar and at most 90 seconds for its answer. An `app call` that runs a project check, waits for the person to answer Windows, waits for an AI or reads a long history of AI conversations can take longer. The command then exits with 22 while Code Hangar may still carry the action out. Check the result (`requests`, or read the item again) before you call it again.
- A request is at most 1 MiB and an answer at most 4 MiB.
- Code Hangar serves at most 16 local connections at once and closes any more.
- An answer that says a request is waiting is not an approval. Follow it with `requests`.
- Every authenticated request is recorded in Code Hangar's activity log. The log never holds file contents.
