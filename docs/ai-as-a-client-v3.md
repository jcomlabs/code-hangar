# AI tools as clients of Code Hangar (v3)

Owner decision of 13 Oct 2026. Supersedes the request-only model of
`docs/ai-total-control-v2.md` for everything except irreversible actions.

## The rule

A connected AI tool (MCP app or paired CLI profile) gets the same functionality as
the person using Code Hangar. It is a client of the app, like the window is.

| Rule | What | How the person decides |
|---|---|---|
| **Free** | Everything reversible: reading, searching, analysing, adding folders, scanning, backups, restoring, editing files (old copies are kept), notes, comments, cleanup checks, What changed, the app's own AI (Explain, Review, second opinion, Jev), settings | Nothing to confirm |
| **Run** | Running a program: project checks (tests, build), opening a command-line tool, opening a file with its default app | Windows asks the first time per command and project, and again when the program changes, with the warning that Code Hangar can't watch or undo what the program does |
| **Private** | Reading what's inside a private or protected file | Like the person's own reveal, plus the app's name and where the contents go (see below) |
| **Authorise** | Everything irreversible: moving files (without a copy), deleting files, and deleting Code Hangar's own data (notes, comments, old versions, backups, the project list, Start over) | The person confirms in the app, in the confirmation mode they chose (Windows question or request list). A delete is asked twice. |
| **Never** | The tool's own permissions: scopes, projects, other apps' access, Pause, "Let AI apps make changes", the comment-write switch, and approving or rejecting requests | Only the person, in the app |

Settings the AI may change (owner choice "everything except its own permissions"):
appearance, lists, watching, startup, shell integration, internet permission, AI
providers and keys, the AI backup and recovery folders and the move/delete
confirmation mode. Both confirmation modes still require the person.

## Architecture

1. **One closed table** (`crates/hangar-api/src/ai_client_surface.rs`) names every
   action an AI tool may call, its rule from the table above, and its typed
   arguments, the same Rust types the window uses. An action not in the table, or an
   extra or wrong argument, is refused. This replaces the hand-written method list;
   it is the deliberate replacement for the "no generic method" rule, kept closed by
   a test that every desktop command is either in the table or listed as window-only
   plumbing (startup, resident window, shell hand-off).
2. **Reads work as today; actions run in the desktop.** Free reads keep working with
   the window closed (the MCP server reads the shared catalogue, as now). Everything
   that changes something, asks a Windows question or runs a scan or program is
   carried out by the running desktop, so it behaves exactly as in the window; with
   the desktop closed, the AI tool gets "Open Code Hangar first".
3. **MCP reaches the table through two tools**, `list_app_actions` and
   `call_app_action`. The CLI gets `code-hangar app list` and
   `code-hangar app call <action> [--args <json object>]`, validated against the
   same table, next to its existing typed commands.
4. Every call is audited (app, action, outcome; never file contents or keys).

## Private files

The person's own model today: three session-only modes (Keep contents hidden, Let
me show individual files with a Windows question per file, Show allowed files
automatically), reset when Code Hangar closes; files in `.ssh` are never shown.

For an AI tool, the same model per app:

- By default it sees names, folders and sizes. To read one private file it asks;
  Windows shows: the app's name, the file, "Its contents, passwords included, go to
  <app> and may be sent to its online service." Yes reveals that file once, for that
  call. Nothing revealed is stored, searched or written to the audit.
- The person may instead allow "<app> may read private files in <project> until
  Code Hangar closes" with one Windows question (the "automatically" mode, per app
  and project). It resets on close and is listed in Settings with a Stop button.
- `.ssh` and the strongest zones: never, as for the person.
- Every AI-caused question uses the quick-Yes guard.

Improvements over the person's own flow, proposed: name where the contents go, and
list live session grants with Stop.

## Phases

1. Table, bridge in the desktop, MCP forwarding, free reads.
2. Free writes: folders, scans, backups, restore, edits, notes, comments, settings,
   the app's AI.
3. Private reads.
4. Running programs.
5. Irreversible actions through the existing request flow (v2), widened to every
   delete-like action.
6. SECURITY_INVARIANTS, README, connector docs, adversarial review, local-ci, live test.

### Where it stands (15 Oct 2026)

Built and covered by tests: phases 1–4; phase 5 for moves and deletes (v2 request
flow) and for deleting Code Hangar's own data (version history, notes, removing a
project from the list: a Windows question each); graph, cleanup checks, file edits,
old copies (compare, put back, undo an AI Assist session), settings values and
restores; the app's own AI (explain, review, rewrite proposals, walkthroughs,
follow-ups, notes, project summaries), which the AI app's server hands to the window
because it has no network; opening a file in its program and showing it in File
Explorer; finding files by name and recent changes. Seven adversarial review rounds
found no way around the protections; everything they found is fixed.

Added 5 Nov 2026 (owner: wire the peaceful ones), each kept to the app's projects:

- finding projects not in Code Hangar (Find all, folder search with Stop and its step, lost
  folders and their saved filters, folder investigations): the answer holds only folders an
  app could add itself (the `roots_add` checks, which include `discovered_folder_needs_question`),
  no count of what was left out, and only conversations of the app's projects alone (titles
  need `read_body`); a folder search's root passes the `roots_add` checks; an app's Stop stops
  only the Find all runs it started (the person's Stop stops all); an investigation is known by
  its own `investigationId` (never by a root id, which can come back for another folder) and
  its report and scan belong to the app that started it; adding a found folder is `roots_add`;
- the folder rules of `roots_add`, a folder search's root and `investigate_folder` refuse, besides
  drives and the user's broad folders: credential folders (`.ssh`, `.aws`, `.gnupg`, `.azure`,
  `.kube`, `.docker`) and anything inside them, and Windows' own folders and everything in them
  (Windows, Program Files, ProgramData, any user's AppData); the one exception inside AppData is
  a folder inside the temporary folder (not the temporary folder itself);
- What changed of a project (Git, its own conversations, Recap, the review ledger) through the
  same filtered copy the app's AI uses (no private, protected or heavy file; no project with a
  project inside it the app wasn't given; a conversation that also concerns another project
  is refused, as in history search), review marks (marking asks the person in Windows),
  review summaries and risk reports as new files (Windows asks, with the quick-Yes guard and
  the app's name; only the window's own kind of file, `.html` for a review summary and `.json`
  for a risk report, never into a Startup folder, a `.git` or key folder, or Windows' own
  folders), previous-version and removal summaries, unused files, quick checks, the watcher,
  scans (stop and resume) and background cleanup checks;
- the app's AI on What changed, applying an AI rewrite the app itself asked for (an old copy is
  kept; another app's or the person's proposal is refused), testing and listing AI providers
  (listing and local discovery keep the person's Windows question), the second opinion
  (settings without keys; preview, send, stop and Jev's local assessment only on the app's own
  cleanup checks; a key's status only for the address it is set to now; each send asks the
  person in Windows, as the window's Send does, through the desktop program); stopping a Codex
  answer only when the app started it; a first internet use still needs the person;
- restoring to another folder of the app's projects (never a private or protected item, by its
  name or from `.git`/`.ssh`: the person's), the backup folder and Recycle Bin in Explorer,
  unfinished actions (the app's own listed), permanent-delete progress (counts) and Stop for
  deletes started for the app's own request, whether a file is open, Start with Windows and
  File Explorer integration (the person's Windows question, through the desktop program's
  hook), and opening Windows' Default apps (no question of its own: only with "Let AI apps
  make changes" on and Pause off).

Added 5 Nov 2026 (owner decisions A and B):

- **Files outside the projects (the Viewer).** An app can do what the person can there, with
  the person's rules: `standalone_show` opens a file in the Viewer window for the person (the
  same hand-off as "Open with Code Hangar"; only with "Let AI apps make changes" on and Pause
  off), `standalone_read` and `open_local_file_preview` read a file as the Viewer shows it,
  and list_folder, resolve_link, project_suggestion, review, save, versions (summary, compare,
  restore), old copies (compare, restore), drafts (read, save, continue an older one),
  keeping a file after an unfinished save, the viewer settings and "keep the old copy next to
  the file". All run in the desktop program (its hook), which must be open, with the switch
  on and Pause off. Windows asks the person the first time an app reads a file or a folder,
  naming the app and saying the app gets to read it (a folder stays allowed while Code Hangar is open, as for the person); those
  permissions are per app, never shared with the person's window or another app. Every save
  and put-back keeps the person's own Windows question (naming the app) and its old copy.
  Text needs `read_body`. Refused, by the written path and again as Windows resolves it
  (junctions, links, short names): anything in or around a folder in Code Hangar (a project's
  files go through the project actions, which keep an app to its projects), Code Hangar's own
  data, backups, recovery folders and kept notes, the AI request folders, credential folders
  and the strongest zones, Windows' own folders (Windows, Program Files, ProgramData,
  AppData, except inside the temporary folder) and a whole drive. Private and protected files
  are never read, compared, drafted or changed (the Viewer never shows their contents to the
  person either, so there is no per-file question to offer). A file with other names (hard
  links) is not handed over: another name may be in a project the app wasn't given. Deleting
  the Viewer's versions and drafts stays Authorise (not offered).
- **AI conversations.** `sessions_visible` lists exactly what the person's conversation list
  shows now: the window tells Code Hangar which extra kinds it includes (ones without a
  project, agents' chats; `session_view_options_set`, the person's alone), and an app sees
  those and nothing more; titles need `read_body`. `session_preview` (`read_body`) is the
  person's ordinary preview of a listed conversation: the newest part, with secrets masked;
  the person's "show masked text" and "load the whole conversation" stay theirs (each is a
  Windows question). `session_change_set` (`read_body`) is masked the same way;
  `reveal_session_external` shows the file in Explorer. This deliberately crosses the
  per-project scoping of the other conversation actions: the owner chose that an app sees
  every conversation the person sees.
- **What the masking covers** (the same code for the person and for an app, `redact_secrets`
  in hangar-api: conversation previews, change sets, check output and old-copy comparisons;
  the window's own markdown renderer does no masking of its own, so there is one copy).
  First a line-aware pass (`secret_masking.rs`, 5 Nov 2026): the whole body of a private-key
  block (`-----BEGIN ... PRIVATE KEY-----` to its END line, also written on one line with
  `\n` escapes; it stops at the first line that isn't key text if END is missing); the
  password of a connection string (`scheme://user:password@host`); and the value of a
  key-like name, whatever the value looks like and however short, written `name = value`,
  `name: value`, `"name": "value"`, `name => value` or `name := value`, quoted or not.
  Key-like names: password, passwd, pwd, passphrase, secret, token, api_key/apikey, auth,
  credential(s), private_key, access_key, secret_key, client_secret, authorization,
  PGPASSWORD, SECRET_KEY_BASE, `.npmrc`'s `_auth`/`_authToken`, kubeconfig's
  `client-key-data`/`client-certificate-data`/`token` and the usual `*_token` forms; any
  name ending `_password`, `_secret`, `_token`, `_api_key`, `_pwd`, `_passphrase`,
  `_credentials`...; and upper-case environment names ending `_KEY` (not `PUBLIC_KEY`) or
  `_PASS` (`DB_PASS`). camelCase and dotted names count (`clientSecret`,
  `spring.datasource.password`). The value may start with `!`, `@`, `*`, `&` or `<`, hold a
  bracket (`pa(ss`), or be several words (`password = correct horse battery staple`, up to
  six words; longer reads as prose); `password: &anchor value` masks the value; a YAML block
  value (`password: |`, `>`, `|-`, `!vault |`) masks every more-indented line after it. A
  connection-string password may hold `/`. PGP key blocks keep their `Version:`/`Hash:`/
  `Comment:` headers inside the block, and a PuTTY key file's private lines and
  `Private-MAC` are masked. Kept low on false positives: the word alone in prose is never
  masked, an unquoted `name: value` must start its line, and references (`$TOKEN`,
  `${SECRET}`, `{{ secrets.X }}`, `%PASSWORD%`), YAML tags on a following value
  (`!Ref Name`), placeholders (`<your password>`), calls and macros (`get_token()`,
  `vec![..]`), indexing (`os.environ["X"]`), code (`a + b`, `x if y`) and
  `null`/`true`/`false` stay. So does code that only names a secret: a type annotation after
  `name:` (`password: string;`, `token: string | null;`, `Option<String>`, `&str`), an
  environment lookup (`process.env.API_KEY`, `import.meta.env.X`), an identifier equal to the
  name (`token: token,`, `f(password=password)`), and any other identifier followed by `,` or
  `)` (or `;` in a statement), except on a `.env` line (`API_KEY=abc,`) or in a connection
  string (`Password=pw;`). Then the word-by-word pass as before: tokens that look like
  keys by their prefix (`sk-`, `ghp_`/`github_pat_`, `xox[bpasr]-`, `glpat-`, `gsk_`,
  `AIza`, `ya29.`; and, only with a key's own long run of letters and digits after them,
  `sk_live_`/`rk_live_`/`pk_live_`, `npm_`, `hf_`, and SendGrid's `SG.x.y`), AWS key ids,
  JWTs, a `-----BEGIN` marker, `name=value` as one word and the credential after `Bearer`.
  Line numbers are kept. A change set's diff is masked per hunk, the file before (context
  and removed lines) and after (context and added lines) each as one text, so a key block
  over many diff lines is hidden whole (the person's own views too); a key block split
  across two hunks is not joined. Tests hold a corpus of positives and negatives. It is a
  best-effort filter, not a guarantee.
- **What an app's change set holds** (`session_change_set`, review of 5 Nov 2026): only
  files inside the app's own projects (the deepest project holding a file decides, so a
  nested project it wasn't given keeps its files), and never a private or protected one
  (the project review ledger's rules: sensitive names, `.git`/`.ssh`, heavy folders, AI
  apps' connection settings). A path the conversation recorded relative to its folder is
  read against the linked projects the app has; one that can't be placed is left out. What
  is left out is counted in `omittedRecords`, never named.
- **Hard links** (review of 5 Nov 2026): every action that hands an app a file's text, or
  text kept for it (`standalone_read`, `open_local_file_preview`, `standalone_review`,
  `standalone_version_compare`, `standalone_old_copy_compare`, `standalone_draft_read`,
  `file_preview`), refuses a file with other names, checked before and after the read: one
  may be in a project the app wasn't given. (Packages a package manager links into
  `node_modules` this way are refused too.)
- `resolve_local_link` (where a link in a project file points, inside the app's projects).
- Review fixes: what an app started is remembered per app (one busy app no longer pushes out
  another's); an export's folder is checked again as Windows resolves it; the temporary-folder
  exception works when Windows names it with a short 8.3 name; every Windows question an app
  causes (AI Assist sends, opening a file, running checks, opening a tool) names the app.

Every Windows question the desktop program shows for an AI app (its hook: Start with Windows,
File Explorer integration, marking reviewed, the model list, local discovery, the second
opinion) and every question an action causes starts with "<app name> asked:", never says the
person asked for it in Code Hangar, and uses the quick-Yes guard. Withdrawing a waiting Start
over is the person's alone (it would keep the app's own access): `cancel_start_over` is Never.

### Owner rule of 5 Nov 2026: read, act, show, never

1. **Read**: everything Code Hangar shows the person, with the same limits; it may work with
   Code Hangar closed (reads the window alone can answer, such as the app's own AI, still
   need it open).
2. **Act**: anything that changes something, runs a program, sends online or spends happens
   only with Code Hangar open, carried out by the desktop program, visibly. `acts()` in
   `ai_client_surface.rs` names them: every `change(...)` action, plus the ones listed as
   reads that still act (the app's AI sends and Codex stop, the provider test, the second
   opinion's send, stop and Jev's local assessment, Find all and its Stop, comment writes,
   and the show actions). Without the desktop's "still open" signal (written every 5 s,
   counted for 15 s) the AI app's server refuses at once with "Open Code Hangar first";
   nothing is queued to wait unseen. Fixed in this round: the reads that act ran in the AI
   app's own server or sat queued with Code Hangar closed (`comment_add`/`comment_edit` ran
   there; the app's AI sends, Find all, the second opinion and every queued change were
   queued even with Code Hangar closed, as were permanent-delete list entries and key
   requests).
   **Owner correction of 6 Nov 2026** (replaces the 5 Nov review's "window open and
   showing"): Code Hangar lives near the clock, and acts work with it there. "Open" means the
   desktop program is **running**: window open, minimized or closed to the tray alike. The
   desktop writes its "still running" signal every 5 s whatever its window does, and clears
   it the moment it quits or restarts (from then on it writes none, and refuses every act and
   every request it would carry out: the stop flag is `AppState::desktop_stopping`; a restart
   that couldn't start the new process clears it again, `desktop_stop_cancelled`, so this
   Code Hangar carries on and the person's approvals keep working). Without
   the signal the AI app's server answers "Open Code Hangar first"; nothing is queued. Closing
   the window to the tray no longer refuses anything; it still ends private-file permissions
   ("until you close Code Hangar's window"), which keep needing the window. The 5 Nov "window
   open" signal is gone (its old setting row is still cleared on quit).
   Every queued act expires about 2 minutes after it was filed if nobody picked it up
   (`expires_at_ms`; closed as `request_expired`, never carried out later); entries the
   person works through in their own lists (permanent deletes, keys to type) don't expire.
   Picking a waiting request up (which stops its expiry) happens in one step with "still
   waiting and not expired now", so a request whose time ran out while an earlier Windows
   question stayed open is neither asked about nor carried out; a question that couldn't be
   shown (another one held the slot) keeps its expiry. No look at the window taken before a
   close, restart or quit can say "open" afterwards, and no beat on its way restores the
   signal after a quit or restart.
   An act filed before the current desktop session started is refused ("made before Code
   Hangar was last opened"): the desktop notes the highest request id as its session begins,
   and every request at or below it counts as earlier, whatever the clock says. Comment writes, the dedicated comment tools included
   (`add_comment`/`edit_comment`), are handed to the desktop like every act: written there
   while it runs, listed while they run and recorded in the app's history. They keep
   their own switches (the app's comment scope and "Let AI apps write comments", checked
   before they are handed over and again as they are written), not "Let AI apps make
   changes"; Pause stops them. The app is told the comment was handed over;
   `list_my_requests` shows the outcome.
   **Visible**: while the desktop carries out an acting action, the running-tasks list shows
   "<App name>: <what it does>" (the first sentence of the action's description) with its
   time. Its Stop is the one that kind of work already has: the app's own Find all, a Codex
   answer the app started, the backup engine's Stop; otherwise the list says why it can't be
   stopped (a Windows question waits for the person's answer, a started program can't be
   watched, an AI answer can't be called back, a short action finishes in a moment). Every
   such action is recorded in the activity log (`ai_app_action`: app, action in plain words,
   done or not and, if not, one of a few fixed plain reasons such as "Code Hangar wasn't
   running" or "it is outside the app's projects" (never the error's own text, which can
   quote paths or a program's output), time; never contents or keys). Settings › AI
   assistance › each app's **History** lists that app's activity, newest first. Wherever the
   window names an app (show notes, running tasks) the name is cleaned of control and
   direction-changing characters, cut to 40 characters and always tagged "(AI app)", so an
   app calling itself "Code Hangar" can't pass for Code Hangar.
3. **Show**: `show_project`, `show_conversation` (a conversation the person's list shows),
   `show_file` (opens as the person would; a private file stays hidden until they reveal it),
   `show_loose_file` (as `standalone_show`), `show_old_copies` (the file, with Previous
   versions unfolded), `show_recovery` and `show_what_changed`. Only the app's own projects;
   Code Hangar running; like `standalone_show` they follow "Let AI apps make changes" and
   Pause. The window says "<App name> (AI app) showed you ..."; the app gets only
   `{"shown": true}`. At most one show per app every 5 seconds; more are answered "shown too
   recently" and nothing is shown.
   **Waiting for the person** (6 Nov 2026): a request that waits for the person's choice
   inside Code Hangar (moves and deletes when they chose the request list, permanent deletes
   unless they let those run, a key to type, a comment change) is said once per request
   (`requests_waiting_in_window`); the window then checks its requests at once and says
   "<App> is asking for your approval". Requests filed before this session (the person's own
   lists) never pull the window up. Windows questions appear on their own, unchanged.
   **Bringing the window up** (review of 7 Nov 2026, `resident::raise_for_ai_app`): a show
   or a waiting request may bring the window up (rebuilt at its normal size if it was
   closed), but **never takes the keyboard**: it is shown with `SetWindowPos(HWND_TOP,
   SWP_NOACTIVATE | SWP_SHOWWINDOW)` (a rebuilt window is also built unfocused), tao's own
   `show()` follows only to keep its record (on a visible window it does nothing), and the
   taskbar button flashes (`FlashWindowEx` via `request_user_attention`). Limits, in
   `AiRaiseGate`: at most **one AI-caused raise every 30 s across all apps**; after the person
   **closes or minimizes** the window, an app that brought it up can't bring it back for **2
   minutes**; a minimized window stays minimized; an app that isn't named never raises it.
   Anything over those limits only flashes the taskbar button and, while the window isn't
   showing, gives a notice ("AI app «Name»: asked to show you something in Code Hangar" /
   "asked for your answer in Code Hangar", under the notices switch and limits below). What it
   wanted to show waits and appears when the person opens the window. The person's own
   openings (the icon near the clock, a notice click, Open with Code Hangar, the first start)
   still show, restore and focus the window as before (`show_main_window`).
4. **Never**: the app's own permissions, keys, the usage reset, cancelling Start over, and
   deletes without the person (unchanged). Also the notices switch below, both ways.

### Notices while Code Hangar is hidden (owner rule, 6 Nov 2026)

While the window is closed to the tray or minimized, an AI app **starting** a significant act
shows a Windows notice from Code Hangar's own tray icon (a `Shell_NotifyIconW` `NIF_INFO`
balloon, which Windows shows as a toast; no new dependency): "AI app «Name»: asked to
<what>", e.g. "AI app «Claude»: asked to back up my-app", then "To turn these off: Settings ›
AI assistance." The tag comes first; the notice is shown as the act starts, before the
person's own Windows question when it has one, so it says what the app **asked**, never that
it was done. Clicking it opens the window: the tray window is subclassed for
`NIN_BALLOONUSERCLICK`, and the click is handed from that raw window procedure to the app's
own loop (`run_on_main_thread`), with `catch_unwind` on both sides so a panic can't end the
process. The text fits what Windows shows counted in UTF-16 units (255), so the "To turn
these off" line survives names full of emoji.

- **Which acts** (`ai_app_activity::notice_description`): backups (`mutation_backup_start`
  and backup requests), every put-back (recovery restores, old copies, Viewer versions and
  old copies, undoing AI Assist edits), saves and new files (`write_file_content`,
  `apply_ai_suggestion`, `apply_value_edit`, `standalone_save`, review summaries, risk
  reports), sends to Code Hangar's AI (explain, review, rewrite, walkthrough, follow-up,
  summaries, what changed, the provider test, asking an address for its models) and the
  second opinion or Jev, running or approving project checks and opening tools or files,
  adding/removing a project's command-line tools, removing a project from the list, deleting
  kept versions or AI notes, marking a project reviewed, settings that matter (the AI used and
  its options, the second opinion, the AI request folders, how AI moves/deletes are
  confirmed, Start with Windows, File Explorer integration), every request of its own kind
  (adding a folder, backups, moves, deletes, folder settings), and permanent deletes. Every
  other act is in `NO_NOTICE`, each with its reason (finding/scanning projects, pins, notes
  and comments, stops and withdrawals, cleanup checks, shows and reveals, drafts, settings
  that only make Code Hangar stricter or tune it); a test fails on any act that has neither.
- **Not for refused acts**: the notice is gated on the act's own checks (`check_change`:
  its project, file and folder) passing; an act they refuse gets none.
- **Names only**: the description is built from ids and paths in the arguments (a file's or
  folder's own name, a project's name), cleaned of control and direction-changing characters
  and cut to 60 characters; text an app sends along (new file text, snippets, questions,
  instructions) is never quoted. The app's name is cleaned, loses any « or » (so it can't
  close the quote and speak as Code Hangar) and comes first as "AI app «Name»".
- **Rate**: at most one notice per app every 10 s and one about any app every 2 s; what
  starts meanwhile is folded into the next ("…, and N more"), shown by the worker's tick when
  its time comes, and forgotten if the window shows again or the switch is turned off.
- **When**: only while the window isn't showing. The desktop keeps that state itself (its
  worker each second, the window's own minimize/restore/close events at once), never asking
  the window from inside an act, which may hold locks the window's thread waits on; the notice
  is shown on its own thread.
- **The switch**: Settings › AI assistance › "Tell me when an AI app starts something while
  Code Hangar is hidden", on by default, saved in the database
  (`ai_hidden_notices_enabled`); each app's History panel has a one-click "Turn these
  notices off" (and back on). `ai_hidden_notices_enabled` and
  `set_ai_hidden_notices_enabled` are **Never** in the closed table and not offered: an app
  can't silence its own notices or learn whether it is being watched.

Still open:

- the live test in a rebuilt app (window closed to the tray, minimized, quit, restart; a
  comment from the AI app appearing in the window and its History; a notice from the tray and
  its click; a move in the request list bringing the window up).

Not offered on purpose (the closed table still classifies them):

- AI keys and model packs: an app asks the person to type a key (`request_key_entry`) and
  never sees it; the provider and its address may be changed (keys stay tied to their
  address); found keys, the usage reset and the other apps' access and requests (agents,
  pending requests, connected-app config, activity);
- deleting Code Hangar's own data beyond the three Windows-question actions (comments, kept
  notes, unlinked old copies, backups, Start over, resetting projects, compacting): the
  person's;
- diagnostics export; opening the Viewer's old-copies folder in Explorer
  (`standalone_old_copies_folder_open`);
- not safe as they are: a risk report from a plan the app sends (`risk_report_build_for_target`
  builds it from the item instead), the background duplicate confirmation (it reads files of
  projects the app wasn't given before filtering; `confirm_duplicate_group` is scoped), the
  dashboard and the mutation activity log (totals and rows over every project), backup and
  recovery folder checks (a plan from the app and any folder on the PC; AI requests use the
  person's own folders), Recycle Bin status (no owner check for the operation), app removals
  (other apps' configuration, and the removed projects are no longer the app's), stopping the
  current backup or move;
- the cleanup engine's own steps (delete checks and confirmations, final remove): moves and
  deletes go through the request flow.

## Classification of the 306 desktop commands (connector build)

**Window-only plumbing (not offered):** startup_status, resident_*, shell_open_take_pending,
restart_app, prepare_open_target, start_open_target_scan, resolve_open_target,
inspect_open_target, standalone_open (window), shell_default_guide_dismiss.

**Never (own permissions):** automation_register, automation_cli_pair, automation_revoke,
automation_forget_revoked, automation_grant_read, mcp_appconfig_register,
mcp_appconfig_remove, set_mcp_full_control_enabled, set_mcp_read_only_mode,
set_comment_write_enabled, agent_request_resolve, key_import_accept, key_import_discard, mutation_set_final_remove_enabled,
cancel_start_over (Start over removes every app's access; withdrawing it is the person's),
session_view_options_set (what the conversation list shows decides what apps see),
ai_usage_reset (the spend counter), ai_app_action_stop (the person's Stop in running tasks),
automation_activity_for_app (an app's history, for the person).

**Window-only, added 5 Nov 2026:** ai_app_actions_running, ai_app_show_take.

**AI-only actions (no window command):** allow_private_reads, request_key_entry,
sessions_visible, standalone_read, standalone_show, show_project, show_conversation,
show_file, show_loose_file, show_old_copies, show_recovery, show_what_changed.

**Authorise (irreversible):** mutation_move_start, mutation_delete_* (Review & clean),
mutation_delete_backup_start, mutation_final_remove_* (Recovery permanent delete),
remove_project_from_apps, roots_unregister, projects_unregister, reset_all_projects,
comment_delete, kept_note_delete, kept_notes_delete_folder, ai_annotation_delete,
standalone_version_delete, standalone_versions_erase_all, standalone_draft_discard,
standalone_draft_delete_older, edit_snapshot_delete_unlinked, project_versions_delete,
discard_investigation, exports that would replace an existing file.

**Run:** project_check_run (after project_check_approve), open_project_cli, open_node_external.

**Private:** file_reveal, file_preview and open_local_file_preview_full when the file is private.

**Free:** everything else, including projects_*, project_*, folder_*, investigate_folder,
nav, search, sessions, graph, orphans, duplicates, scans, roots_add, roots_set_enabled,
operation_plan_*, risk_report_*, decision_* (Jev), ai_* (the app's AI), keys and
providers, internet_use_allowed/revoke, mutation_backup_start, mutation_restore_*,
comment_add/edit, ai_annotation_add, write_file_content, apply_value_edit,
apply_ai_suggestion, standalone_save and versions (restore/compare), edit_snapshot_restore,
pins, recent items, settings setters other than the "Never" ones, exports to a new file,
reveal in Explorer.
