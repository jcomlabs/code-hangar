# What a connected AI app can do

**Code Hangar AI Connector** lets AI apps on this PC work with Code Hangar. This document lists what such an app can do, what asks the person first, and what no app can do. To set an app up, read [Connect your AI app to Code Hangar](connect-your-ai-app.md).

## Two ways in

- **MCP.** Code Hangar adds `code-hangar-mcp.exe` to the AI app's own settings. The AI app starts it and talks to it over standard input and output. It opens no network port and contains no network client.
- **The command line.** Any tool that can run a terminal command uses `code-hangar`, after the person pairs a profile. See the [Command-line reference](cli-reference.md).

Both reach the same actions with the same checks. Each app has its own access: a token, a set of permissions and a set of projects. In this document "app" means either one.

Code Hangar keeps only a hash of each token. An MCP app's token is stored in that app's own settings file, in plain text, readable by this Windows account, Administrators and Windows itself. A command-line profile's token is in Windows Credential Manager. Any program running under the same Windows account can read both, so a token is not a barrier against such a program. It limits what an app can ask Code Hangar for.

## Permissions

One-click **Connect** gives an app every permission below, for the projects the person chooses. A tool set up by hand gets the ones the person ticks.

| Permission | In the window | What it allows |
|---|---|---|
| `read_structure` | See project files and folders | Names, sizes, dates, folders, Git state, Code Hangar's own state and settings |
| `read_graph` | See file links and cleanup findings | Links between files, files nothing seems to use, duplicates |
| `read_body` | Read file contents | What's inside files, AI conversations, what changed, Code Hangar's own AI |
| `comments_read` | Read comments | Comments on projects, folders and files |
| `comments_write` | Write its own comments | Adding comments and editing its own |
| `build_plan` | Run a cleanup check | What removing something would affect |
| `execute_plan` | Make changes and ask to delete | Backups, edits, putting files back, asking to move or delete |
| `history_search` | Search project conversations | Searching the AI conversations of one project |

A permission says what an app may ask for. It never answers for the person.

Three switches in **Settings › AI assistance** apply to every app:

- **Let AI apps make changes** is off by default. Without it, no app can make a request or change anything except its own comments.
- **Let AI apps write comments** is off by default.
- **Pause all AI changes** stops every change, comment and request at once. Plain reading goes on.

## What an app sees

- Only the projects it was given. A project, file or folder outside them is refused, and lists leave them out.
- **A project inside another one.** When the inner project wasn't given, its file names still show in the outer project's folders. Its contents and changes don't, and the outer project can't be summarised or compared as a whole.
- **A file with more than one name on disk** (a hard link) isn't handed over, because another name may be in a project the app wasn't given.
- **Private files** (such as `.env` and keys) stay hidden until the person allows a read. Files in `.ssh` folders are never shown.
- **AI conversations.** `sessions_visible`, `session_preview` and `session_change_set` cover every conversation the person's own list shows, not only those of the app's projects. Passwords, keys and tokens that Code Hangar recognises are masked. `search_sessions` stays inside one project.
- **Files outside the projects.** An app can work with these through the Viewer actions. Windows asks the person first.

## What asks the person

Code Hangar asks these in Windows, and the question names the app. No action lets an app answer, close or skip one.

| What the app asks for | What happens |
|---|---|
| Delete files | Asked twice: first what and how, then the exact list |
| Move files to the recovery folder | Asked once. Code Hangar backs the files up first |
| Delete for good an item in a recovery folder, or a backup | Waits in one list in Settings until the person decides. With **Let AI apps delete permanently** on, Windows asks about each one at once |
| Change the backup or recovery folder for AI requests | Asked every time |
| Read one private file | Yes allows one read in the next 2 minutes |
| Read a project's private files | Yes lasts until the person closes Code Hangar's window, and at most 8 hours |
| Approve a project check (tests, build) | Asked with the command and its risks |
| Run an approved check | Asked every time |
| Open a file in its default program | Asked every time |
| Open a command-line tool in a project | Asked the first time for each tool and project, and again when the program changes |
| Send text to an online AI, or ask Jev online | Asked for each send |
| List an AI address's models, or look for AI programs on this PC | Asked every time |
| Delete kept versions of files, or an AI note; remove a project from the list | Asked every time. The project's own files stay |
| Save a report, or mark a project as reviewed | Asked every time. An existing file is never replaced |
| Change Start with Windows, or the File Explorer integration | Asked every time |
| Read or work with a file outside the projects | Asked the first time for each file. Yes lasts 15 minutes |
| List a folder outside the projects | Asked the first time for each folder. Yes lasts while Code Hangar is open, and also lets the app read the supported files in that folder and the folders inside it |
| Save or put back a file outside the projects | Asked every time |

- **Moves and deletes in a list.** The person can choose to have these wait in Code Hangar's request list instead of opening a question at once. Approving one there still raises its Windows question.
- **A quick Yes doesn't count.** An app chooses when a question appears, so it could open while the person is typing. A Yes in the first 1.5 seconds is asked again, and three quick ones count as No.
- **Keys.** An app can ask for a key to be set up (`request_key_entry`). Windows' own key window opens, and the person types the key there. The app never sees it.

These need no question, because they delete nothing: adding a folder, scanning, a backup, putting a file back from a recovery folder, editing a file of the app's projects (Code Hangar keeps the old text first), pins, and the settings not named in the table above.

## When Code Hangar must be open

Plain reads work even when Code Hangar isn't running. Everything that changes something, runs a program, sends text to an AI or shows something is carried out by the running Code Hangar (its window can be closed to the notification area). When it isn't running, the app is told so at once and nothing waits to happen later.

Some reads also need Code Hangar running, **Let AI apps make changes** on and Pause off: finding projects, the report on a folder being looked at, the progress of a cleanup check or file action, whether a permanent delete was interrupted, the File Explorer integration, Code Hangar's own AI, the second opinion, and files outside the projects.

The `code-hangar` command always needs Code Hangar running.

## Actions

An app calls an action by name: `call_app_action` over MCP, `code-hangar app call` on the command line. `list_app_actions` and `code-hangar app list` return each one with its arguments. The list is closed. A name that isn't in it, or a wrong or extra argument, is refused before anything runs. **?** marks the ones that ask the person; [What asks the person](#what-asks-the-person) says when.

### Projects and folders

Permission: `read_structure`.

| Actions | What they do |
|---|---|
| `projects_list`, `projects_list_lite`, `project_get` | The app's projects |
| `project_context_summary`, `project_context_files` | What a project is, and its context files: the 80 main ones, with how many there are in all. README text needs `read_body` |
| `project_nav_tree`, `project_nav_children`, `project_nav_path`, `folder_explanation`, `node_full_path` | Folders and items. `project_nav_path` gives the ids of a path. `project_nav_tree` gives a whole tree of up to 2,000 files and folders |
| `project_git_status` | Git state |
| `projects_location_check`, `project_location_check`, `watcher_status`, `recent_file_changes` | Where a project is now, and what changed lately |
| `quick_open`, `search_documents`, `resolve_local_link` | Finding files. Without `read_body`, `search_documents` searches names only |
| `roots_list`, `roots_add`, `roots_set_enabled` | Listing, adding and pausing folders |
| `scan_start`, `scan_cancel`, `scan_resume_subtree`, `background_refresh_now` | Scanning |
| `project_discovery_report`, `project_discovery_deep_scan`, `project_discovery_step`, `project_discovery_cancel` | Finding project folders that aren't in Code Hangar yet |
| `investigate_folder`, `investigation_report` | Looking at a folder without adding it |
| `lost_project_candidates`, `read_lost_project_presets`, `save_lost_project_presets` | Folders that look forgotten |
| `pinned_items_list`, `pin_item`, `unpin_item`, `recent_items_list` | Pins and recent items |
| `reveal_node_external`, `reveal_project_external` | Showing an item in File Explorer |
| `project_removal_summary`, `projects_unregister` **?** | What removing a project from the list would erase, and asking for it |

A folder an app adds joins its own projects. It is refused when it is missing, a link or online-only, too broad to be one project (a drive, the user folder, Windows' folders), in or around a folder already in Code Hangar, or in or around Code Hangar's own data, backups or recovery folders.

### File contents and what changed

Permission: `read_body`, except where noted.

| Actions | What they do |
|---|---|
| `file_preview` | What's inside a file |
| `file_reveal` **?**, `allow_private_reads` **?** | A private file, once; a project's private files, for a while |
| `file_edit_preview`, `editable_values`, `preview_value_edit`, `static_correction_check` | What an edit would change, and whether a file still parses |
| `project_git_change_set`, `project_session_change_set`, `project_recap`, `project_review_ledger` | What changed in a project. A long answer is shortened and says so. `filePath` asks for one file or one folder, and `entryId` for one saved review; an answer with a single file has it whole |
| `project_review_checkpoint`, `project_review_checkpoints`, `mark_project_reviewed` **?** | Review marks (`read_structure`) |
| `project_review_receipt_export` **?** | A review summary, saved as a new file |
| `edit_snapshot_compare` | An old copy compared with the file now |
| `edit_snapshots_for_node`, `ai_edit_sessions_for_node`, `project_versions_summary` | The old copies Code Hangar kept (`read_structure`) |

### Links, unused files and duplicates

Permission: `read_graph`. Actions: `project_graph_map`, `node_relationships`, `orphan_asset_candidates`, `node_orphan_status`, `graph_orphans`, `duplicate_candidates`, `confirm_duplicate_group`. Text quoted from inside files is left out without `read_body`.

### Comments

`comments_for_node` and `comments_count_for_node` need `comments_read`. `comment_add` and `comment_edit` need `comments_write` and **Let AI apps write comments**. An app edits only comments it wrote. Over MCP it can ask to change or delete another comment, and the person decides in Code Hangar.

### Cleanup checks

Permission: `build_plan`. None of these changes a project's files.

| Actions | What they do |
|---|---|
| `operation_plan_build`, `operation_plan_start`, `operation_plan_status`, `operation_plan_cancel` | The cleanup check for one item |
| `risk_report_build_for_target`, `risk_report_export` **?** | The risk report, and saving it as a new file |
| `mutation_preview_protected` | The private and protected files a cleanup would keep |
| `decision_start`, `decision_status`, `decision_cancel`, `decision_assessment` | Jev's assessment on this PC |
| `decision_provider_preview`, `decision_provider_send` **?**, `decision_provider_cancel` | A second opinion from the AI the person chose. The preview also needs `read_body` |

### Changing files

Permission: `execute_plan`, except where noted. All need **Let AI apps make changes** on and Pause off.

| Actions | What they do |
|---|---|
| `mutation_backup_start` | Copies files to the backup folder for AI requests |
| `mutation_move_start` **?**, `mutation_delete_start` **?** | Asks to move or delete. Also need `build_plan` |
| `mutation_final_remove_start` **?**, `mutation_delete_backup_start` **?** | Asks to delete for good a recovery item or a backup |
| `write_file_content`, `apply_value_edit`, `apply_ai_suggestion` | Saves an edit. The old text is kept first |
| `edit_snapshot_restore`, `undo_ai_edit_session` | Puts older text back. The replaced text is kept |
| `mutation_restore_start`, `mutation_restore_to_folder_start` | Puts a file back from a recovery folder. The second refuses private and protected files |
| `project_versions_delete` **?**, `ai_annotation_delete` **?** | Deletes Code Hangar's own old copies or AI notes |

`write_file_content` works only on a file Code Hangar shows normally, and only when `expectedContent` is still the file's text.

### Recovery

Permission: `read_structure`. Actions: `mutation_restorable_entries`, `mutation_restore_folder_check`, `node_recoverable_summary`, `project_recoverable_summary`, `recovery_pending`, `mutation_recovery_dashboard`, `mutation_progress_status`, `mutation_final_remove_enabled`, `mutation_final_remove_batch_status`, `mutation_final_remove_batch_stop`, `mutation_lock_inspect_path`, `mutation_backup_folder_reveal`, `mutation_recycle_bin_open`. An app sees only items that came from its projects.

### Programs

| Actions | Permission |
|---|---|
| `project_checks_detect`, `project_check_revoke` | `read_structure` |
| `project_check_approve` **?**, `project_check_run` **?** | `execute_plan` |
| `cli_shortcut_state`, `cli_tool_add`, `cli_tool_remove` | `read_structure`. Only tools Code Hangar knows can be added |
| `open_project_cli` **?**, `open_node_external` **?** | `execute_plan` |

A check runs the project's own code as the person. Code Hangar limits its time, memory, processes and output, but it isn't a sandbox: the code can read and change files and use the internet. Code Hangar can't watch or undo what a program does.

### Code Hangar's own AI

Permission: `read_body`, except where noted. These use the AI, the model and the allowance the person chose. Private and protected files are never sent.

| Actions | What they do |
|---|---|
| `ai_explain_preview`, `ai_explain_file`, `ai_explain_text` | Explains a file |
| `ai_review_file`, `ai_review_text` | Says what to double-check |
| `ai_rewrite_text` | Proposes a rewrite. Saves nothing |
| `ai_walkthrough_preview`, `ai_walkthrough_file`, `ai_follow_up_preview`, `ai_follow_up` | Walks through a file and answers questions |
| `ai_summarize_project_preview`, `ai_summarize_project` | Summarises a project |
| `ai_change_set_preview`, `ai_narrate_session_changes`, `ai_explain_change`, `ai_review_change_set` | Explains what changed |
| `ai_annotations_for_node`, `ai_annotation_add` | AI notes on a file |
| `ai_provider_get`, `ai_general_options_get`, `ai_codex_cancel`, `ai_glossary_record`, `decision_provider_get`, `decision_provider_key_status` | The person's choices (never a key), stopping its own Codex answer, saving terms (`read_structure`) |
| `ai_provider_models` **?**, `ai_local_discover` **?** | An address's models, and AI programs on this PC (`read_structure`) |

The ones that send text to an online AI ask the person each time; the previews send nothing. Until the person has let Code Hangar use the internet, an app's online requests are refused. An app never causes that first question.

### Conversations

`sessions_visible` and `reveal_session_external` need `read_structure`; titles need `read_body`. `session_preview` and `session_change_set` need `read_body`. `sessions_visible` can list one project's conversations.

### Files outside the projects

These follow the rules of Code Hangar's Viewer. All need **Let AI apps make changes** on and Pause off, except `explorer_drives`, `explorer_measure_status`, `standalone_versions_summary` and `standalone_viewer_settings`. Windows asks the first time for each file or folder, except for `standalone_show`, which only opens the file on the person's screen. **?** marks the ones that ask every time.

| Actions | Permission |
|---|---|
| `explorer_drives`, `explorer_measure_status`, `explorer_list` | `read_structure` |
| `standalone_show`, `standalone_list_folder`, `standalone_resolve_link`, `standalone_project_suggestion` | `read_structure` |
| `standalone_versions`, `standalone_versions_summary`, `standalone_old_copies`, `standalone_viewer_settings`, `standalone_set_keep_old_copy_next_to_file` | `read_structure` |
| `standalone_read`, `open_local_file_preview`, `standalone_review`, `standalone_version_compare`, `standalone_old_copy_compare`, `standalone_draft_read` | `read_body` |
| `standalone_save` **?**, `standalone_version_restore` **?**, `standalone_old_copy_restore` **?** | `execute_plan` |
| `standalone_draft_save`, `standalone_draft_continue_older`, `standalone_interrupted_keep` | `execute_plan` |

These refuse a whole drive, Windows' own folders and program folders, key folders, Code Hangar's data, backups, recovery folders and kept notes, any file in or around a folder in Code Hangar, and private or protected files.

### Showing something in the window

Permission: `read_structure`, with **Let AI apps make changes** on and Pause off. Actions: `show_project`, `show_conversation`, `show_file`, `show_loose_file`, `show_old_copies`, `show_recovery`, `show_what_changed`. The window comes forward and says which app asked. The app learns only that it was shown. One app can do this at most once every 5 seconds.

### State and settings

Permission: `read_structure`.

| Actions | What they do |
|---|---|
| `security_status`, `zones_list`, `mutation_mode_status`, `start_over_status`, `system_resource_profile`, `process_resource_usage`, `detect_installed_apps`, `adapters_list` | Code Hangar's state |
| `mcp_full_control_enabled`, `mcp_read_only_mode`, `comment_write_enabled`, `ai_request_settings` | The switches and folders for AI apps. Reading only |
| `set_ai_request_folder` **?**, `set_ai_move_delete_in_list` | The folders for AI requests, and how moves and deletes are confirmed |
| `ai_key_status`, `ai_usage_status`, `ai_usage_set_soft_cap`, `ai_glossary_state`, `set_ai_glossary_enabled` | Whether a key is saved (never the key), the allowance, word explanations. The allowance warning can only get stricter |
| `internet_use_allowed`, `internet_use_revoke` | Whether Code Hangar may use the internet, and taking that back |
| `wsl_scan_enabled`, `set_wsl_scan_enabled`, `performance_set_mode` | Looking inside WSL, and how hard Code Hangar works |
| `cli_ask_when_tool_updates`, `set_cli_ask_when_tool_updates` | Asking again when a tool's program changes. An app can only turn it on |
| `background_startup_set` **?**, `shell_integration_status`, `shell_integration_set` **?**, `shell_open_default_apps` | Start with Windows and File Explorer. The last one only opens Windows' settings |
| `request_key_entry` | Asks the person to type a key |

## MCP tools

An MCP client sees these tools, filtered by its permissions:

| Tools | Permission |
|---|---|
| `list_app_actions`, `call_app_action` | `read_structure`; each action then needs its own |
| `list_catalog`, `get_project_context`, `list_context_files`, `list_project_nav`, `explain_folder`, `project_git_status`, `list_adapters`, `list_my_requests`, `get_ai_request_settings` | `read_structure` |
| `get_project_graph`, `node_relationships`, `list_orphan_assets`, `node_orphan_status`, `list_duplicate_candidates`, `confirm_duplicate_group` | `read_graph` |
| `search_sessions` | `history_search` |
| `list_comments`, `add_comment`, `edit_comment`, `request_comment_change` | `comments_read` to list, `comments_write` for the others |
| `request_add_folder`, `request_setting_change` | `read_structure` |
| `request_backup_files`, `request_move_to_recovery`, `request_delete_files` | `build_plan` and `execute_plan` |

- The `request_*` tools show only while **Let AI apps make changes** is on and Pause is off.
- Every call is checked again when it arrives, so a tool a client still shows can be refused. A client that remembers the list must reconnect to see a change.
- A call that Code Hangar has to carry out waits up to 90 seconds for the result. After that the answer says to follow it with `list_my_requests`.
- Up to four reads are answered in the background, so a slow one doesn't hold up the next question. A change, or a fifth read, is answered in its turn, and what is asked after it waits.

## What never happens

No action, tool or command lets an app:

- change its own permissions or projects, connect another app, or remove access. The one exception is that a folder it adds joins its projects;
- turn **Let AI apps make changes**, **Let AI apps write comments**, **Pause all AI changes** or **Let AI apps delete permanently** on or off;
- approve a request or answer a question for the person;
- read, set, move or clear a key;
- choose which AI Code Hangar uses, its address or its model, or where a second opinion goes;
- allow Code Hangar to use the internet;
- run a command of its own. It can ask only for the checks Code Hangar finds in a project and the tools Code Hangar knows;
- delete from a project a file with secrets, a file another project uses, a link or a file that is open;
- choose where a backup or a move goes. The person sets both folders. An app can only propose another one, and Windows asks;
- make Code Hangar forget a backup, reset the AI allowance or start over.

Code Hangar can't control what an AI app does with what it read. An app with an online model may send it to its own service.

## Limits

- An app can have 10 requests open. Permanent deletes have their own limit of 200.
- A change that waited more than 2 minutes to be carried out expires. Requests filed before Code Hangar was last opened are refused. Permanent deletes and key requests keep waiting for the person.
- When a request is carried out, the app's access, its projects and every check are read again. Access removed in between wins.
- A project check runs for at most 120 seconds, with 2 GB of memory, 32 processes and 64 KB kept from each output.
- An answer larger than 4 MB is left out, and the app is told to ask for less.
- What an app does is recorded in Code Hangar: the app, the action, the outcome and the time, never file contents.

The safety rules behind these limits are in [Security invariants](../SECURITY_INVARIANTS.md).
