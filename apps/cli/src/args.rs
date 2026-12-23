use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;

use hangar_agent::AgentMethod;
use serde::Serialize;
use serde_json::Value;

use crate::output::CliError;

const MAX_ARGUMENTS: usize = 128;
const MAX_ARGUMENT_BYTES: usize = 16 * 1024;
const DEFAULT_PROFILE: &str = "default";

const FORBIDDEN_FLAGS: &[&str] = &[
    "--yes",
    "--force",
    "--method",
    "--token",
    "--access-token",
    "--credential",
    "--params",
    "--json-params",
    "--plan",
    "--plan-json",
    "--destination",
    "--confirmation-token",
];

#[derive(Debug, Clone)]
pub(crate) struct Invocation {
    pub profile: String,
    pub command: Command,
}

#[derive(Debug, Clone)]
pub(crate) struct Command {
    label: &'static str,
    method: Option<AgentMethod>,
    params: Value,
    authenticated: bool,
}

impl Command {
    pub(crate) fn label(&self) -> &'static str {
        self.label
    }

    pub(crate) fn method(&self) -> Option<AgentMethod> {
        self.method.clone()
    }

    pub(crate) fn params(&self) -> Value {
        self.params.clone()
    }

    pub(crate) fn requires_authentication(&self) -> bool {
        self.authenticated
    }

    pub(crate) fn local_data(&self) -> Option<Value> {
        match self.label {
            "help" => Some(help_data()),
            "version" => Some(serde_json::json!({ "version": env!("CARGO_PKG_VERSION") })),
            _ => None,
        }
    }

    fn local(label: &'static str) -> Self {
        Self {
            label,
            method: None,
            params: serde_json::json!({}),
            authenticated: false,
        }
    }

    fn guest(label: &'static str, method: AgentMethod) -> Self {
        Self {
            label,
            method: Some(method),
            params: serde_json::json!({}),
            authenticated: false,
        }
    }

    fn guest_with_params<T: Serialize>(
        label: &'static str,
        method: AgentMethod,
        params: T,
    ) -> Result<Self, CliError> {
        let params = serde_json::to_value(params).map_err(|_| {
            CliError::usage("The typed command parameters could not be encoded safely.")
        })?;
        Ok(Self {
            label,
            method: Some(method),
            params,
            authenticated: false,
        })
    }

    fn authenticated<T: Serialize>(
        label: &'static str,
        method: AgentMethod,
        params: T,
    ) -> Result<Self, CliError> {
        let params = serde_json::to_value(params).map_err(|_| {
            CliError::usage("The typed command parameters could not be encoded safely.")
        })?;
        Ok(Self {
            label,
            method: Some(method),
            params,
            authenticated: true,
        })
    }
}

fn help_data() -> Value {
    use serde_json::json;

    let no_options: Vec<Value> = Vec::new();
    let positive = |name: &str, required: bool| {
        json!({
            "name": name,
            "required": required,
            "kind": "value",
            "valueType": "positive_integer",
            "constraints": "> 0"
        })
    };
    let bounded_integer = |name: &str, required: bool, minimum: u64, maximum: u64| {
        json!({
            "name": name,
            "required": required,
            "kind": "value",
            "valueType": "unsigned_integer",
            "constraints": { "minimum": minimum, "maximum": maximum }
        })
    };
    let text = |name: &str, required: bool, minimum: usize, maximum: usize| {
        json!({
            "name": name,
            "required": required,
            "kind": "value",
            "valueType": "text",
            "constraints": {
                "minimumCharacters": minimum,
                "maximumCharacters": maximum,
                "controlOrBidirectionalOverrideCharacters": "rejected"
            }
        })
    };
    let choice = |name: &str, required: bool, choices: &[&str]| {
        json!({
            "name": name,
            "required": required,
            "kind": "value",
            "valueType": "choice",
            "choices": choices
        })
    };
    let switch = |name: &str| {
        json!({
            "name": name,
            "required": false,
            "kind": "switch",
            "valueType": "boolean",
            "constraints": "Present means true; omit means false. Do not append a value."
        })
    };
    let command =
        |name: &str, usage: &str, authentication: &str, purpose: &str, options: Vec<Value>| {
            json!({
                "command": name,
                "usage": usage,
                "authentication": authentication,
                "purpose": purpose,
                "options": options
            })
        };

    let command_schemas = vec![
        command(
            "help",
            "code-hangar help",
            "none",
            "Return this complete machine-readable command schema.",
            no_options.clone(),
        ),
        command(
            "version",
            "code-hangar version",
            "none",
            "Return the CLI package version.",
            no_options.clone(),
        ),
        command(
            "status",
            "code-hangar status",
            "broker_status",
            "Check that the desktop app is running and can be reached. Loads no key.",
            no_options.clone(),
        ),
        command(
            "revocation verify",
            "code-hangar --profile <name> revocation verify --request-id <id> --client-request-id <owner-receipt-id>",
            "owner_revocation_receipt",
            "Check that a removed connection is really gone, with the receipt id of that check. Loads no key and returns nothing about the app.",
            vec![
                positive("--request-id", true),
                json!({"name":"--client-request-id","required":true,"kind":"value","valueType":"owner_receipt_id","constraints":{"format":"owner-qa:<profile>:<24-lowercase-hex>","entropyBits":96}}),
            ],
        ),
        command(
            "whoami",
            "code-hangar [--profile <name>] whoami",
            "profile",
            "Show the paired agent identity and its current grants.",
            no_options.clone(),
        ),
        command(
            "capabilities",
            "code-hangar [--profile <name>] capabilities",
            "profile",
            "Show current policy. Use data.cliCommands for exact CLI command names; the other capability lists are broker vocabulary.",
            no_options.clone(),
        ),
        command(
            "projects",
            "code-hangar [--profile <name>] projects",
            "profile",
            "List only projects granted to this profile.",
            no_options.clone(),
        ),
        command(
            "context",
            "code-hangar [--profile <name>] context --project-id <id>",
            "profile",
            "Read bounded project context metadata.",
            vec![positive("--project-id", true)],
        ),
        command(
            "context-files",
            "code-hangar [--profile <name>] context-files --project-id <id>",
            "profile",
            "List context files for one granted project.",
            vec![positive("--project-id", true)],
        ),
        command(
            "nav",
            "code-hangar [--profile <name>] nav --project-id <id> [--parent-nav-id <id>] [--limit <1..500>] [--offset <0..1000000>]",
            "profile",
            "List a bounded page of the project navigation tree.",
            vec![
                positive("--project-id", true),
                positive("--parent-nav-id", false),
                bounded_integer("--limit", false, 1, 500),
                bounded_integer("--offset", false, 0, 1_000_000),
            ],
        ),
        command(
            "folder explain",
            "code-hangar [--profile <name>] folder explain --nav-id <id>",
            "profile",
            "Explain one folder represented by a navigation item.",
            vec![positive("--nav-id", true)],
        ),
        command(
            "markdown read",
            "code-hangar [--profile <name>] markdown read --node-id <id>",
            "profile",
            "Read one Markdown body only when the server-side read grant and protected-zone policy allow it.",
            vec![positive("--node-id", true)],
        ),
        command(
            "search",
            "code-hangar [--profile <name>] search --project-id <id> --query <text> [--limit <1..50>]",
            "profile",
            "Search bounded project history.",
            vec![
                positive("--project-id", true),
                text("--query", true, 3, 512),
                bounded_integer("--limit", false, 1, 50),
            ],
        ),
        command(
            "graph",
            "code-hangar [--profile <name>] graph --project-id <id> [--limit <25..1000>]",
            "profile",
            "Read a bounded project relationship graph.",
            vec![
                positive("--project-id", true),
                bounded_integer("--limit", false, 25, 1_000),
            ],
        ),
        command(
            "relationships",
            "code-hangar [--profile <name>] relationships --project-id <id> --node-id <id>",
            "profile",
            "Read relationships for one node in one granted project.",
            vec![positive("--project-id", true), positive("--node-id", true)],
        ),
        command(
            "orphans list",
            "code-hangar [--profile <name>] orphans list --project-id <id> [--min-size-bytes <bytes>] [--asset-kind <text>] [--min-confidence <low|medium|high>] [--include-partial] [--limit <1..200>]",
            "profile",
            "List bounded orphan candidates; results remain evidence for inspection, not deletion authority.",
            vec![
                positive("--project-id", true),
                json!({"name":"--min-size-bytes","required":false,"kind":"value","valueType":"unsigned_integer","constraints":{"minimum":0,"maximum":"u64"}}),
                text("--asset-kind", false, 1, 64),
                choice("--min-confidence", false, &["low", "medium", "high"]),
                switch("--include-partial"),
                bounded_integer("--limit", false, 1, 200),
            ],
        ),
        command(
            "orphans check",
            "code-hangar [--profile <name>] orphans check --project-id <id> --node-id <id>",
            "profile",
            "Inspect the current orphan evidence for one node.",
            vec![positive("--project-id", true), positive("--node-id", true)],
        ),
        command(
            "duplicates list",
            "code-hangar [--profile <name>] duplicates list --project-id <id> [--min-size-bytes <bytes>] [--file-kind <text>] [--limit <1..100>]",
            "profile",
            "List bounded duplicate candidates.",
            vec![
                positive("--project-id", true),
                json!({"name":"--min-size-bytes","required":false,"kind":"value","valueType":"unsigned_integer","constraints":{"minimum":0,"maximum":"u64"}}),
                text("--file-kind", false, 1, 64),
                bounded_integer("--limit", false, 1, 100),
            ],
        ),
        command(
            "duplicates confirm",
            "code-hangar [--profile <name>] duplicates confirm --node-id <id>",
            "profile",
            "Recheck one duplicate group by node.",
            vec![positive("--node-id", true)],
        ),
        command(
            "git",
            "code-hangar [--profile <name>] git --project-id <id>",
            "profile",
            "Read local Git status metadata for one granted project.",
            vec![positive("--project-id", true)],
        ),
        command(
            "adapters",
            "code-hangar [--profile <name>] adapters",
            "profile",
            "List local adapter metadata.",
            no_options.clone(),
        ),
        command(
            "comments list",
            "code-hangar [--profile <name>] comments list --project-id <id> --node-id <id>",
            "profile",
            "List comments for one node.",
            vec![positive("--project-id", true), positive("--node-id", true)],
        ),
        command(
            "comments add",
            "code-hangar [--profile <name>] comments add --project-id <id> --node-id <id> --body <text>",
            "profile",
            "Add an agent-owned comment when both the profile scope and global write toggle allow it.",
            vec![
                positive("--project-id", true),
                positive("--node-id", true),
                text("--body", true, 1, 8_192),
            ],
        ),
        command(
            "comments edit",
            "code-hangar [--profile <name>] comments edit --comment-id <id> --body <text>",
            "profile",
            "Edit only a comment owned by this agent when the write gates allow it.",
            vec![
                positive("--comment-id", true),
                text("--body", true, 1, 8_192),
            ],
        ),
        command(
            "requests",
            "code-hangar [--profile <name>] requests",
            "profile",
            "List this profile's own requests and their current status.",
            no_options.clone(),
        ),
        command(
            "app list",
            "code-hangar [--profile <name>] app list",
            "profile",
            "List the Code Hangar actions this profile can call, their arguments and the permission each needs.",
            no_options.clone(),
        ),
        command(
            "app call",
            "code-hangar [--profile <name>] app call <action> [--args <json object>]",
            "profile",
            "Call one Code Hangar action, as the person would in the app. The action must be in Code Hangar's closed table; its arguments are checked against the action's own types and the profile's projects. Moving and deleting always wait for the person.",
            vec![
                json!({"name":"<action>","required":true,"kind":"positional","valueType":"action_name","constraints":{"allowedCharacters":"lowercase letters, digits and underscores","maximumCharacters":64}}),
                text("--args", false, 2, 16_384),
            ],
        ),
        command(
            "ai-settings",
            "code-hangar [--profile <name>] ai-settings",
            "profile",
            "Read where backups and moves you ask for go and how the person confirms moves and deletes.",
            no_options.clone(),
        ),
        command(
            "ask add-folder",
            "code-hangar [--profile <name>] ask add-folder --path <folder>",
            "profile",
            "Add a folder on this PC to the person's projects and scan it. No confirmation is needed: scanning only reads files.",
            vec![text("--path", true, 1, 1_024)],
        ),
        command(
            "ask backup",
            "code-hangar [--profile <name>] ask backup --node-id <id>",
            "profile",
            "Copy a project's or folder's files into the person's backup folder for AI requests. No confirmation is needed: nothing is moved or deleted.",
            vec![positive("--node-id", true)],
        ),
        command(
            "ask move-to-recovery",
            "code-hangar [--profile <name>] ask move-to-recovery --node-id <id>",
            "profile",
            "Ask to back up a project's or folder's files and move them to the person's recovery folder for AI requests. Nothing is deleted. The person confirms with a Windows question or in Code Hangar's request list.",
            vec![positive("--node-id", true)],
        ),
        command(
            "ask delete-files",
            "code-hangar [--profile <name>] ask delete-files --node-id <id> --way <backup-then-delete|recycle-bin|delete-permanently>",
            "profile",
            "Ask to delete a project's or folder's files. Files with secrets, files other projects use and files that are open always stay. The person sees the exact list before anything is deleted.",
            vec![
                positive("--node-id", true),
                choice("--way", true, &["backup-then-delete", "recycle-bin", "delete-permanently"]),
            ],
        ),
        command(
            "ask folder-change",
            "code-hangar [--profile <name>] ask folder-change --setting <backup-folder|recovery-folder> --folder <folder>",
            "profile",
            "Propose a new backup or recovery folder for AI requests. Windows shows the person the current and the new folder; nothing changes unless they say yes.",
            vec![
                choice("--setting", true, &["backup-folder", "recovery-folder"]),
                text("--folder", true, 1, 1_024),
            ],
        ),
        command(
            "cleanup inspect",
            "code-hangar [--profile <name>] cleanup inspect --target-node-id <id> --operation <backup-protected|move-to-holding> --action-label <text> [--include-protected]",
            "profile",
            "Build a read-only, short-lived inspection capability bound to current plan, risk, policy and filesystem evidence.",
            vec![
                positive("--target-node-id", true),
                choice("--operation", true, &["backup-protected", "move-to-holding"]),
                text("--action-label", true, 1, 160),
                switch("--include-protected"),
            ],
        ),
        command(
            "cleanup request-review",
            "code-hangar [--profile <name>] cleanup request-review --inspection-id <64-lowercase-hex> --client-request-id <id>",
            "profile",
            "Consume one matching inspection capability and queue a server-owned request for human review. This command never executes, approves or resolves cleanup.",
            vec![
                json!({"name":"--inspection-id","required":true,"kind":"value","valueType":"lowercase_hex","constraints":{"characters":64}}),
                json!({"name":"--client-request-id","required":true,"kind":"value","valueType":"public_id","constraints":{"minimumCharacters":1,"maximumCharacters":128,"allowedCharacters":"ASCII letters, digits, dot, underscore, hyphen and colon"}}),
            ],
        ),
    ];
    let commands = command_schemas
        .iter()
        .filter_map(|schema| schema.get("command").cloned())
        .collect::<Vec<_>>();

    json!({
        "schema": "codehangar/cli-help/1",
        "brokerBinding": {
            "schema": crate::descriptor::BROKER_BINDING_SCHEMA,
            "appIdentifier": crate::descriptor::app_identifier(),
            "mode": crate::descriptor::broker_binding_mode(),
            "credentialBindingSchema": hangar_credentials::automation_cli::CREDENTIAL_BINDING_SCHEMA,
            "credentialAccountPrefix": crate::descriptor::credential_account_prefix()
        },
        "usage": "code-hangar [--profile <name>] <command> [typed options]",
        "globalOptions": [{
            "name": "--profile",
            "required": false,
            "position": "before command",
            "default": "default",
            "valueType": "profile_name",
            "constraints": "1-32 lowercase letters, digits or single hyphens; starts with a letter; no trailing or doubled hyphen"
        }],
        "commands": commands,
        "commandSchemas": command_schemas,
        "machineContract": {
            "stdout": "Exactly one newline-terminated JSON document using codehangar/cli-response/1.",
            "nonzeroExit": "The JSON error envelope is authoritative; a write or flush failure exits 70 and cannot promise a complete document.",
            "arbitraryMethodsOrJson": "rejected",
            "cleanupExecution": "unavailable"
        },
        "cleanup": "Inspection is read-only. request-review only queues a request for the person in Code Hangar; it never executes cleanup.",
        "ask": "Each ask command only files a request, and the running Code Hangar does it as the person. Moving, deleting and changing a folder wait for the person's yes in Code Hangar (a Windows question or the request list); adding a folder and a backup don't. Follow it with `code-hangar requests`.",
        "credential": "The access key is read only from Windows Credential Manager and is never accepted as an argument, environment value or stdin payload."
    })
}

impl Invocation {
    pub(crate) fn parse(arguments: impl IntoIterator<Item = OsString>) -> Result<Self, CliError> {
        let mut values = arguments.into_iter();
        let _program = values.next();
        let raw = values.collect::<Vec<_>>();
        if raw.len() > MAX_ARGUMENTS {
            return Err(CliError::usage("Too many command arguments."));
        }
        let mut args = Vec::with_capacity(raw.len());
        for value in raw {
            let value = value
                .into_string()
                .map_err(|_| CliError::usage("Arguments must be valid Unicode text."))?;
            if value.len() > MAX_ARGUMENT_BYTES || value.contains('\0') {
                return Err(CliError::usage("An argument exceeds the safe input bound."));
            }
            args.push(value);
        }
        reject_forbidden_arguments(&args)?;

        let mut offset = 0_usize;
        let profile = if args.get(offset).is_some_and(|value| value == "--profile") {
            let profile = args
                .get(offset + 1)
                .ok_or_else(|| CliError::usage("--profile needs a profile name."))?
                .clone();
            validate_profile(&profile)?;
            offset += 2;
            profile
        } else {
            DEFAULT_PROFILE.to_string()
        };

        let command_name = args.get(offset).map(String::as_str).ok_or_else(|| {
            CliError::usage("Missing command. Run `code-hangar help` for the fixed command list.")
        })?;
        let tail = &args[(offset + 1)..];
        let command = parse_command(command_name, tail, &profile)?;
        Ok(Self { profile, command })
    }
}

fn parse_command(name: &str, tail: &[String], profile: &str) -> Result<Command, CliError> {
    match name {
        "help" => {
            expect_empty(tail)?;
            Ok(Command::local("help"))
        }
        "version" => {
            expect_empty(tail)?;
            Ok(Command::local("version"))
        }
        "status" => {
            expect_empty(tail)?;
            Ok(Command::guest("status", AgentMethod::Status))
        }
        "revocation" => parse_revocation(tail, profile),
        "whoami" => no_args_authenticated("whoami", AgentMethod::WhoAmI, tail),
        "capabilities" => no_args_authenticated("capabilities", AgentMethod::Capabilities, tail),
        "projects" => no_args_authenticated("projects", AgentMethod::ListCatalog, tail),
        "context" => project_command("context", AgentMethod::AgentProjectContext, tail),
        "context-files" => project_command("context-files", AgentMethod::ListContextFiles, tail),
        "nav" => parse_nav(tail),
        "folder" => parse_folder(tail),
        "markdown" => parse_markdown(tail),
        "search" => parse_search(tail),
        "graph" => parse_graph(tail),
        "relationships" => {
            project_node_command("relationships", AgentMethod::NodeRelationships, tail)
        }
        "orphans" => parse_orphans(tail),
        "duplicates" => parse_duplicates(tail),
        "git" => project_command("git", AgentMethod::ProjectGitStatus, tail),
        "adapters" => no_args_authenticated("adapters", AgentMethod::ListAdapters, tail),
        "comments" => parse_comments(tail),
        "requests" => no_args_authenticated("requests", AgentMethod::ListMyRequests, tail),
        "ai-settings" => no_args_authenticated("ai-settings", AgentMethod::AiRequestSettings, tail),
        "ask" => parse_ask(tail),
        "app" => parse_app(tail),
        "cleanup" => parse_cleanup(tail),
        _ => Err(CliError::usage(format!(
            "Unknown command {name:?}. Run `code-hangar help` for the fixed command list."
        ))),
    }
}

fn no_args_authenticated(
    label: &'static str,
    method: AgentMethod,
    tail: &[String],
) -> Result<Command, CliError> {
    expect_empty(tail)?;
    Command::authenticated(label, method, EmptyParams {})
}

fn project_command(
    label: &'static str,
    method: AgentMethod,
    tail: &[String],
) -> Result<Command, CliError> {
    let options = Options::parse(tail, &["--project-id"], &[])?;
    Command::authenticated(
        label,
        method,
        ProjectParams {
            project_id: options.required_positive_i64("--project-id")?,
        },
    )
}

fn project_node_command(
    label: &'static str,
    method: AgentMethod,
    tail: &[String],
) -> Result<Command, CliError> {
    let options = Options::parse(tail, &["--project-id", "--node-id"], &[])?;
    Command::authenticated(
        label,
        method,
        ProjectNodeParams {
            project_id: options.required_positive_i64("--project-id")?,
            node_id: options.required_positive_i64("--node-id")?,
        },
    )
}

fn parse_nav(tail: &[String]) -> Result<Command, CliError> {
    let options = Options::parse(
        tail,
        &["--project-id", "--parent-nav-id", "--limit", "--offset"],
        &[],
    )?;
    Command::authenticated(
        "nav",
        AgentMethod::ListProjectNav,
        NavParams {
            project_id: options.required_positive_i64("--project-id")?,
            parent_nav_id: options.optional_positive_i64("--parent-nav-id")?,
            limit: options.optional_usize_in("--limit", 1, 500)?,
            offset: options.optional_usize_in("--offset", 0, 1_000_000)?,
        },
    )
}

fn parse_folder(tail: &[String]) -> Result<Command, CliError> {
    let (verb, rest) = split_verb(tail, "folder", &["explain"])?;
    debug_assert_eq!(verb, "explain");
    let options = Options::parse(rest, &["--nav-id"], &[])?;
    Command::authenticated(
        "folder explain",
        AgentMethod::ExplainFolder,
        NavRefParams {
            nav_id: options.required_positive_i64("--nav-id")?,
        },
    )
}

fn parse_markdown(tail: &[String]) -> Result<Command, CliError> {
    let (verb, rest) = split_verb(tail, "markdown", &["read"])?;
    debug_assert_eq!(verb, "read");
    let options = Options::parse(rest, &["--node-id"], &[])?;
    Command::authenticated(
        "markdown read",
        AgentMethod::AgentReadBody,
        NodeParams {
            node_id: options.required_positive_i64("--node-id")?,
        },
    )
}

fn parse_search(tail: &[String]) -> Result<Command, CliError> {
    let options = Options::parse(tail, &["--project-id", "--query", "--limit"], &[])?;
    let query = options.required_text("--query", 3, 512)?;
    Command::authenticated(
        "search",
        AgentMethod::DeepHistorySearch,
        HistoryParams {
            query,
            project_id: Some(options.required_positive_i64("--project-id")?),
            limit: options.optional_usize_in("--limit", 1, 50)?,
        },
    )
}

fn parse_graph(tail: &[String]) -> Result<Command, CliError> {
    let options = Options::parse(tail, &["--project-id", "--limit"], &[])?;
    Command::authenticated(
        "graph",
        AgentMethod::GetProjectGraph,
        GraphParams {
            project_id: options.required_positive_i64("--project-id")?,
            limit: options.optional_usize_in("--limit", 25, 1_000)?,
        },
    )
}

fn parse_orphans(tail: &[String]) -> Result<Command, CliError> {
    let (verb, rest) = split_verb(tail, "orphans", &["list", "check"])?;
    match verb {
        "list" => {
            let options = Options::parse(
                rest,
                &[
                    "--project-id",
                    "--min-size-bytes",
                    "--asset-kind",
                    "--min-confidence",
                    "--limit",
                ],
                &["--include-partial"],
            )?;
            Command::authenticated(
                "orphans list",
                AgentMethod::ListOrphanAssets,
                OrphanParams {
                    project_id: options.required_positive_i64("--project-id")?,
                    min_size_bytes: options.optional_u64("--min-size-bytes")?,
                    asset_kind: options.optional_text("--asset-kind", 1, 64)?,
                    min_confidence: options
                        .optional_choice("--min-confidence", &["low", "medium", "high"])?,
                    include_partial: options.switch_value("--include-partial"),
                    limit: options.optional_usize_in("--limit", 1, 200)?,
                },
            )
        }
        "check" => project_node_command("orphans check", AgentMethod::NodeOrphanStatus, rest),
        _ => unreachable!(),
    }
}

fn parse_duplicates(tail: &[String]) -> Result<Command, CliError> {
    let (verb, rest) = split_verb(tail, "duplicates", &["list", "confirm"])?;
    match verb {
        "list" => {
            let options = Options::parse(
                rest,
                &["--project-id", "--min-size-bytes", "--file-kind", "--limit"],
                &[],
            )?;
            Command::authenticated(
                "duplicates list",
                AgentMethod::ListDuplicateCandidates,
                DuplicateParams {
                    project_id: options.required_positive_i64("--project-id")?,
                    min_size_bytes: options.optional_u64("--min-size-bytes")?,
                    file_kind: options.optional_text("--file-kind", 1, 64)?,
                    limit: options.optional_usize_in("--limit", 1, 100)?,
                },
            )
        }
        "confirm" => {
            let options = Options::parse(rest, &["--node-id"], &[])?;
            Command::authenticated(
                "duplicates confirm",
                AgentMethod::ConfirmDuplicateGroup,
                NodeParams {
                    node_id: options.required_positive_i64("--node-id")?,
                },
            )
        }
        _ => unreachable!(),
    }
}

fn parse_comments(tail: &[String]) -> Result<Command, CliError> {
    let (verb, rest) = split_verb(tail, "comments", &["list", "add", "edit"])?;
    match verb {
        "list" => project_node_command("comments list", AgentMethod::CommentsList, rest),
        "add" => {
            let options = Options::parse(rest, &["--project-id", "--node-id", "--body"], &[])?;
            Command::authenticated(
                "comments add",
                AgentMethod::CommentsAdd,
                CommentAddParams {
                    project_id: options.required_positive_i64("--project-id")?,
                    node_id: options.required_positive_i64("--node-id")?,
                    body: options.required_text("--body", 1, 8_192)?,
                },
            )
        }
        "edit" => {
            let options = Options::parse(rest, &["--comment-id", "--body"], &[])?;
            Command::authenticated(
                "comments edit",
                AgentMethod::CommentsEdit,
                CommentEditParams {
                    comment_id: options.required_positive_i64("--comment-id")?,
                    body: options.required_text("--body", 1, 8_192)?,
                },
            )
        }
        _ => unreachable!(),
    }
}

/// AI tools as clients (docs/ai-apps-reference.md): one action from Code Hangar's
/// closed table. The desktop checks the action, its typed arguments and the projects.
fn parse_app(tail: &[String]) -> Result<Command, CliError> {
    let (verb, rest) = split_verb(tail, "app", &["list", "call"])?;
    match verb {
        "list" => no_args_authenticated("app list", AgentMethod::ListAppActions, rest),
        "call" => {
            let (action, rest) = rest
                .split_first()
                .ok_or_else(|| CliError::usage("app call needs an action name."))?;
            if action.is_empty()
                || action.len() > 64
                || !action
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
            {
                return Err(CliError::usage(
                    "An action name is lowercase letters, digits and underscores. Run `code-hangar app list`.",
                ));
            }
            let options = Options::parse(rest, &["--args"], &[])?;
            let args = match options.optional_text("--args", 2, 16_384)? {
                Some(text) => {
                    let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| {
                        CliError::usage(
                            "--args must be one JSON object, for example {\"projectId\":3}.",
                        )
                    })?;
                    if !value.is_object() {
                        return Err(CliError::usage("--args must be one JSON object."));
                    }
                    value
                }
                None => serde_json::json!({}),
            };
            Command::authenticated(
                "app call",
                AgentMethod::AppAction,
                AppActionParams {
                    action: action.clone(),
                    args,
                },
            )
        }
        _ => unreachable!(),
    }
}

/// Requests from AI apps: each command only files a request the person confirms.
fn parse_ask(tail: &[String]) -> Result<Command, CliError> {
    let (verb, rest) = split_verb(
        tail,
        "ask",
        &[
            "add-folder",
            "backup",
            "move-to-recovery",
            "delete-files",
            "folder-change",
        ],
    )?;
    match verb {
        "add-folder" => {
            let options = Options::parse(rest, &["--path"], &[])?;
            Command::authenticated(
                "ask add-folder",
                AgentMethod::RequestAddFolder,
                PathParams {
                    path: options.required_text("--path", 1, 1_024)?,
                },
            )
        }
        "backup" | "move-to-recovery" => {
            let options = Options::parse(rest, &["--node-id"], &[])?;
            let params = NodeParams {
                node_id: options.required_positive_i64("--node-id")?,
            };
            if verb == "backup" {
                Command::authenticated("ask backup", AgentMethod::RequestBackupFiles, params)
            } else {
                Command::authenticated(
                    "ask move-to-recovery",
                    AgentMethod::RequestMoveToRecovery,
                    params,
                )
            }
        }
        "delete-files" => {
            let options = Options::parse(rest, &["--node-id", "--way"], &[])?;
            let way = match options
                .required_choice(
                    "--way",
                    &["backup-then-delete", "recycle-bin", "delete-permanently"],
                )?
                .as_str()
            {
                "backup-then-delete" => "backup_then_delete",
                "recycle-bin" => "recycle_bin",
                "delete-permanently" => "delete_permanently",
                _ => unreachable!(),
            };
            Command::authenticated(
                "ask delete-files",
                AgentMethod::RequestDeleteFiles,
                AskDeleteParams {
                    node_id: options.required_positive_i64("--node-id")?,
                    way,
                },
            )
        }
        "folder-change" => {
            let options = Options::parse(rest, &["--setting", "--folder"], &[])?;
            let setting = match options
                .required_choice("--setting", &["backup-folder", "recovery-folder"])?
                .as_str()
            {
                "backup-folder" => "backup_folder",
                "recovery-folder" => "recovery_folder",
                _ => unreachable!(),
            };
            Command::authenticated(
                "ask folder-change",
                AgentMethod::RequestSettingChange,
                SettingChangeParams {
                    setting,
                    folder: options.required_text("--folder", 1, 1_024)?,
                },
            )
        }
        _ => unreachable!(),
    }
}

fn parse_cleanup(tail: &[String]) -> Result<Command, CliError> {
    let (verb, rest) = split_verb(tail, "cleanup", &["inspect", "request-review"])?;
    match verb {
        "inspect" => {
            let options = Options::parse(
                rest,
                &["--target-node-id", "--operation", "--action-label"],
                &["--include-protected"],
            )?;
            let operation =
                options.required_choice("--operation", &["backup-protected", "move-to-holding"])?;
            let operation_class = match operation.as_str() {
                "backup-protected" => "backup_protected",
                "move-to-holding" => "move_to_holding",
                _ => unreachable!(),
            }
            .to_string();
            Command::authenticated(
                "cleanup inspect",
                AgentMethod::CleanupInspect,
                CleanupInspectParams {
                    target_node_id: options.required_positive_i64("--target-node-id")?,
                    operation_class,
                    action_label: options.required_text("--action-label", 1, 160)?,
                    include_protected: options.switch_enabled("--include-protected"),
                },
            )
        }
        "request-review" => {
            let options = Options::parse(rest, &["--inspection-id", "--client-request-id"], &[])?;
            let inspection_id = options.required_text("--inspection-id", 64, 64)?;
            if !inspection_id
                .chars()
                .all(|character| character.is_ascii_hexdigit() && !character.is_ascii_uppercase())
            {
                return Err(CliError::usage(
                    "--inspection-id must be exactly 64 lowercase hexadecimal characters.",
                ));
            }
            let client_request_id = options.required_text("--client-request-id", 1, 128)?;
            if !is_safe_public_id(&client_request_id) {
                return Err(CliError::usage(
                    "--client-request-id may contain only ASCII letters, digits, dot, underscore, hyphen and colon.",
                ));
            }
            Command::authenticated(
                "cleanup request-review",
                AgentMethod::CleanupRequestReview,
                CleanupRequestReviewParams {
                    inspection_id,
                    client_request_id,
                },
            )
        }
        _ => unreachable!(),
    }
}

fn parse_revocation(tail: &[String], profile: &str) -> Result<Command, CliError> {
    let (verb, rest) = split_verb(tail, "revocation", &["verify"])?;
    match verb {
        "verify" => {
            let options = Options::parse(rest, &["--request-id", "--client-request-id"], &[])?;
            let request_id = options.required_positive_i64("--request-id")?;
            let client_request_id = options.required_text("--client-request-id", 1, 128)?;
            let expected_prefix = format!("owner-qa:{profile}:");
            let random = client_request_id.strip_prefix(&expected_prefix);
            if !random.is_some_and(|random| {
                random.len() == 24
                    && random
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }) {
                return Err(CliError::usage(
                    "--client-request-id must be the 96-bit owner receipt id created for this exact profile by the queue-review stage.",
                ));
            }
            Command::guest_with_params(
                "revocation verify",
                AgentMethod::CliRevocationVerify,
                CliRevocationVerifyParams {
                    profile: profile.to_string(),
                    request_id,
                    client_request_id,
                },
            )
        }
        _ => unreachable!(),
    }
}

fn split_verb<'a>(
    tail: &'a [String],
    command: &str,
    allowed: &[&str],
) -> Result<(&'a str, &'a [String]), CliError> {
    let verb = tail.first().ok_or_else(|| {
        CliError::usage(format!(
            "{command} needs one of these fixed subcommands: {}.",
            allowed.join(", ")
        ))
    })?;
    if !allowed.contains(&verb.as_str()) {
        return Err(CliError::usage(format!(
            "Unknown {command} subcommand {verb:?}. Allowed: {}.",
            allowed.join(", ")
        )));
    }
    Ok((verb, &tail[1..]))
}

fn expect_empty(values: &[String]) -> Result<(), CliError> {
    if values.is_empty() {
        Ok(())
    } else {
        Err(CliError::usage("This command does not accept arguments."))
    }
}

fn reject_forbidden_arguments(args: &[String]) -> Result<(), CliError> {
    for argument in args {
        let normalized = argument.to_ascii_lowercase();
        if FORBIDDEN_FLAGS.iter().any(|flag| {
            normalized == *flag
                || normalized
                    .strip_prefix(flag)
                    .is_some_and(|remainder| remainder.starts_with('='))
        }) {
            return Err(CliError::usage(format!(
                "{argument} is deliberately unavailable. Cleanup authority, plans, destinations and credentials are owned by the Code Hangar desktop gates."
            )));
        }
    }
    Ok(())
}

pub(crate) fn validate_profile(profile: &str) -> Result<(), CliError> {
    if profile.is_empty()
        || profile.len() > 32
        || !profile.as_bytes()[0].is_ascii_lowercase()
        || !profile
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || profile.ends_with('-')
        || profile.contains("--")
    {
        return Err(CliError::usage(
            "A profile must be 1-32 lowercase ASCII letters, digits or single hyphens; it must start with a letter and not end with a hyphen.",
        ));
    }
    Ok(())
}

fn is_safe_public_id(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':'))
}

struct Options {
    values: BTreeMap<String, String>,
    switches: BTreeSet<String>,
}

impl Options {
    fn parse(
        tail: &[String],
        value_names: &[&str],
        switch_names: &[&str],
    ) -> Result<Self, CliError> {
        let mut values = BTreeMap::new();
        let mut switches = BTreeSet::new();
        let mut offset = 0_usize;
        while offset < tail.len() {
            let name = tail[offset].as_str();
            if switch_names.contains(&name) {
                if !switches.insert(name.to_string()) {
                    return Err(CliError::usage(format!(
                        "{name} was supplied more than once."
                    )));
                }
                offset += 1;
                continue;
            }
            if value_names.contains(&name) {
                if values.contains_key(name) {
                    return Err(CliError::usage(format!(
                        "{name} was supplied more than once."
                    )));
                }
                let value = tail
                    .get(offset + 1)
                    .ok_or_else(|| CliError::usage(format!("{name} needs one explicit value.")))?;
                if value.starts_with("--") {
                    return Err(CliError::usage(format!("{name} needs one explicit value.")));
                }
                values.insert(name.to_string(), value.clone());
                offset += 2;
                continue;
            }
            return Err(CliError::usage(format!(
                "Unknown or misplaced option {name:?}. Arbitrary methods and JSON parameters are not accepted."
            )));
        }
        Ok(Self { values, switches })
    }

    fn required(&self, name: &str) -> Result<&str, CliError> {
        self.values
            .get(name)
            .map(String::as_str)
            .ok_or_else(|| CliError::usage(format!("Missing required option {name}.")))
    }

    fn required_positive_i64(&self, name: &str) -> Result<i64, CliError> {
        let value = parse_decimal::<i64>(self.required(name)?, name)?;
        if value <= 0 {
            return Err(CliError::usage(format!(
                "{name} must be greater than zero."
            )));
        }
        Ok(value)
    }

    fn optional_positive_i64(&self, name: &str) -> Result<Option<i64>, CliError> {
        self.values
            .get(name)
            .map(|value| {
                let value = parse_decimal::<i64>(value, name)?;
                if value <= 0 {
                    return Err(CliError::usage(format!(
                        "{name} must be greater than zero."
                    )));
                }
                Ok(value)
            })
            .transpose()
    }

    fn optional_u64(&self, name: &str) -> Result<Option<u64>, CliError> {
        self.values
            .get(name)
            .map(|value| parse_decimal::<u64>(value, name))
            .transpose()
    }

    fn optional_usize_in(
        &self,
        name: &str,
        minimum: usize,
        maximum: usize,
    ) -> Result<Option<usize>, CliError> {
        self.values
            .get(name)
            .map(|value| {
                let value = parse_decimal::<usize>(value, name)?;
                if !(minimum..=maximum).contains(&value) {
                    return Err(CliError::usage(format!(
                        "{name} must be between {minimum} and {maximum}."
                    )));
                }
                Ok(value)
            })
            .transpose()
    }

    fn required_text(
        &self,
        name: &str,
        minimum: usize,
        maximum: usize,
    ) -> Result<String, CliError> {
        let value = self.required(name)?;
        validate_text(value, name, minimum, maximum)?;
        Ok(value.to_string())
    }

    fn optional_text(
        &self,
        name: &str,
        minimum: usize,
        maximum: usize,
    ) -> Result<Option<String>, CliError> {
        self.values
            .get(name)
            .map(|value| {
                validate_text(value, name, minimum, maximum)?;
                Ok(value.clone())
            })
            .transpose()
    }

    fn required_choice(&self, name: &str, choices: &[&str]) -> Result<String, CliError> {
        let value = self.required(name)?;
        if !choices.contains(&value) {
            return Err(CliError::usage(format!(
                "{name} must be one of: {}.",
                choices.join(", ")
            )));
        }
        Ok(value.to_string())
    }

    fn optional_choice(&self, name: &str, choices: &[&str]) -> Result<Option<String>, CliError> {
        self.values
            .get(name)
            .map(|value| {
                if !choices.contains(&value.as_str()) {
                    return Err(CliError::usage(format!(
                        "{name} must be one of: {}.",
                        choices.join(", ")
                    )));
                }
                Ok(value.clone())
            })
            .transpose()
    }

    fn switch_value(&self, name: &str) -> Option<bool> {
        self.switches.contains(name).then_some(true)
    }

    fn switch_enabled(&self, name: &str) -> bool {
        self.switches.contains(name)
    }
}

fn parse_decimal<T>(value: &str, name: &str) -> Result<T, CliError>
where
    T: std::str::FromStr,
{
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CliError::usage(format!(
            "{name} must be an unsigned decimal integer."
        )));
    }
    value
        .parse::<T>()
        .map_err(|_| CliError::usage(format!("{name} is outside the supported range.")))
}

fn validate_text(value: &str, name: &str, minimum: usize, maximum: usize) -> Result<(), CliError> {
    let count = value.chars().count();
    if count < minimum
        || count > maximum
        || value.chars().any(|character| {
            character == '\0'
                || (character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
                || matches!(
                    character,
                    '\u{202a}'
                        ..='\u{202e}'
                            | '\u{2066}'
                            ..='\u{2069}'
                            | '\u{200e}'
                            | '\u{200f}'
                )
        })
    {
        return Err(CliError::usage(format!(
            "{name} must contain {minimum}-{maximum} visible characters without control or bidirectional override characters."
        )));
    }
    Ok(())
}

#[derive(Serialize)]
struct EmptyParams {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectParams {
    project_id: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NodeParams {
    node_id: i64,
}

#[derive(Serialize)]
struct AppActionParams {
    action: String,
    args: serde_json::Value,
}

#[derive(Serialize)]
struct PathParams {
    path: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AskDeleteParams {
    node_id: i64,
    way: &'static str,
}

#[derive(Serialize)]
struct SettingChangeParams {
    setting: &'static str,
    folder: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectNodeParams {
    project_id: i64,
    node_id: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NavParams {
    project_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_nav_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NavRefParams {
    nav_id: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryParams {
    query: String,
    project_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GraphParams {
    project_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OrphanParams {
    project_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    asset_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_confidence: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    include_partial: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DuplicateParams {
    project_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CommentAddParams {
    project_id: i64,
    node_id: i64,
    body: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CommentEditParams {
    comment_id: i64,
    body: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CleanupInspectParams {
    target_node_id: i64,
    operation_class: String,
    action_label: String,
    include_protected: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CleanupRequestReviewParams {
    inspection_id: String,
    client_request_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CliRevocationVerifyParams {
    profile: String,
    request_id: i64,
    client_request_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(values: &[&str]) -> Result<Invocation, CliError> {
        Invocation::parse(values.iter().map(OsString::from))
    }

    #[test]
    fn complete_allowlist_maps_to_fixed_methods() {
        let cases: &[(&[&str], AgentMethod, &str)] = &[
            (&["ch", "status"], AgentMethod::Status, "status"),
            (
                &[
                    "ch",
                    "--profile",
                    "qa-cli",
                    "revocation",
                    "verify",
                    "--request-id",
                    "41",
                    "--client-request-id",
                    "owner-qa:qa-cli:00112233445566778899aabb",
                ],
                AgentMethod::CliRevocationVerify,
                "revocation verify",
            ),
            (&["ch", "whoami"], AgentMethod::WhoAmI, "whoami"),
            (
                &["ch", "capabilities"],
                AgentMethod::Capabilities,
                "capabilities",
            ),
            (&["ch", "projects"], AgentMethod::ListCatalog, "projects"),
            (
                &["ch", "context", "--project-id", "1"],
                AgentMethod::AgentProjectContext,
                "context",
            ),
            (
                &["ch", "context-files", "--project-id", "1"],
                AgentMethod::ListContextFiles,
                "context-files",
            ),
            (
                &["ch", "nav", "--project-id", "1"],
                AgentMethod::ListProjectNav,
                "nav",
            ),
            (
                &["ch", "folder", "explain", "--nav-id", "2"],
                AgentMethod::ExplainFolder,
                "folder explain",
            ),
            (
                &["ch", "markdown", "read", "--node-id", "2"],
                AgentMethod::AgentReadBody,
                "markdown read",
            ),
            (
                &["ch", "search", "--project-id", "1", "--query", "needle"],
                AgentMethod::DeepHistorySearch,
                "search",
            ),
            (
                &["ch", "graph", "--project-id", "1"],
                AgentMethod::GetProjectGraph,
                "graph",
            ),
            (
                &["ch", "relationships", "--project-id", "1", "--node-id", "2"],
                AgentMethod::NodeRelationships,
                "relationships",
            ),
            (
                &["ch", "orphans", "list", "--project-id", "1"],
                AgentMethod::ListOrphanAssets,
                "orphans list",
            ),
            (
                &[
                    "ch",
                    "orphans",
                    "check",
                    "--project-id",
                    "1",
                    "--node-id",
                    "2",
                ],
                AgentMethod::NodeOrphanStatus,
                "orphans check",
            ),
            (
                &["ch", "duplicates", "list", "--project-id", "1"],
                AgentMethod::ListDuplicateCandidates,
                "duplicates list",
            ),
            (
                &["ch", "duplicates", "confirm", "--node-id", "2"],
                AgentMethod::ConfirmDuplicateGroup,
                "duplicates confirm",
            ),
            (
                &["ch", "git", "--project-id", "1"],
                AgentMethod::ProjectGitStatus,
                "git",
            ),
            (
                &[
                    "ch",
                    "comments",
                    "list",
                    "--project-id",
                    "1",
                    "--node-id",
                    "2",
                ],
                AgentMethod::CommentsList,
                "comments list",
            ),
            (&["ch", "requests"], AgentMethod::ListMyRequests, "requests"),
        ];
        for (input, expected, label) in cases {
            let parsed = parse(input).unwrap();
            assert_eq!(parsed.command.method(), Some(expected.clone()), "{input:?}");
            assert_eq!(parsed.command.label(), *label);
        }
    }

    #[test]
    fn cleanup_surface_accepts_only_inspect_and_human_review_queueing() {
        let inspect = parse(&[
            "ch",
            "cleanup",
            "inspect",
            "--target-node-id",
            "7",
            "--operation",
            "move-to-holding",
            "--action-label",
            "remove generated cache",
            "--include-protected",
        ])
        .unwrap();
        assert_eq!(inspect.command.method(), Some(AgentMethod::CleanupInspect));
        assert_eq!(
            inspect.command.params()["operationClass"],
            "move_to_holding"
        );
        assert_eq!(inspect.command.params()["includeProtected"], true);

        let without_protected = parse(&[
            "ch",
            "cleanup",
            "inspect",
            "--target-node-id",
            "7",
            "--operation",
            "backup-protected",
            "--action-label",
            "safe backup",
        ])
        .unwrap();
        assert_eq!(
            without_protected.command.params()["includeProtected"],
            false
        );

        let review = parse(&[
            "ch",
            "cleanup",
            "request-review",
            "--inspection-id",
            &"a".repeat(64),
            "--client-request-id",
            "codex-cleanup-1",
        ])
        .unwrap();
        assert_eq!(
            review.command.method(),
            Some(AgentMethod::CleanupRequestReview)
        );

        for forbidden in ["execute", "delete", "approve", "resolve"] {
            assert!(parse(&["ch", "cleanup", forbidden]).is_err());
        }
    }

    #[test]
    fn app_commands_name_one_action_and_pass_one_json_object() {
        let list = parse(&["ch", "app", "list"]).unwrap();
        assert_eq!(list.command.method(), Some(AgentMethod::ListAppActions));

        let call = parse(&[
            "ch",
            "app",
            "call",
            "project_get",
            "--args",
            r#"{"projectId":3}"#,
        ])
        .unwrap();
        assert_eq!(call.command.method(), Some(AgentMethod::AppAction));
        assert_eq!(call.command.params()["action"], "project_get");
        assert_eq!(call.command.params()["args"]["projectId"], 3);
        assert!(call.command.requires_authentication());

        let bare = parse(&["ch", "app", "call", "projects_list"]).unwrap();
        assert_eq!(bare.command.params()["args"], serde_json::json!({}));

        for bad in [
            &["ch", "app", "call"][..],
            &["ch", "app", "call", "Project-Get"][..],
            &["ch", "app", "call", "project_get", "--args", "[1,2]"][..],
            &["ch", "app", "call", "project_get", "--args", "not json"][..],
            &["ch", "app", "call", "project_get", "--params", "{}"][..],
            &["ch", "app", "call", "project_get", "--yes"][..],
            &["ch", "app", "run", "project_get"][..],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ask_commands_only_file_requests_with_typed_options() {
        let add = parse(&["ch", "ask", "add-folder", "--path", "C:\\old"]).unwrap();
        assert_eq!(add.command.method(), Some(AgentMethod::RequestAddFolder));
        assert_eq!(add.command.params()["path"], "C:\\old");
        assert!(add.command.requires_authentication());

        let backup = parse(&["ch", "ask", "backup", "--node-id", "7"]).unwrap();
        assert_eq!(
            backup.command.method(),
            Some(AgentMethod::RequestBackupFiles)
        );
        assert_eq!(backup.command.params()["nodeId"], 7);

        let moved = parse(&["ch", "ask", "move-to-recovery", "--node-id", "7"]).unwrap();
        assert_eq!(
            moved.command.method(),
            Some(AgentMethod::RequestMoveToRecovery)
        );

        let delete = parse(&[
            "ch",
            "ask",
            "delete-files",
            "--node-id",
            "7",
            "--way",
            "recycle-bin",
        ])
        .unwrap();
        assert_eq!(
            delete.command.method(),
            Some(AgentMethod::RequestDeleteFiles)
        );
        assert_eq!(delete.command.params()["way"], "recycle_bin");
        assert!(parse(&[
            "ch",
            "ask",
            "delete-files",
            "--node-id",
            "7",
            "--way",
            "shred"
        ])
        .is_err());
        assert!(parse(&["ch", "ask", "delete-files", "--node-id", "7"]).is_err());

        let change = parse(&[
            "ch",
            "ask",
            "folder-change",
            "--setting",
            "backup-folder",
            "--folder",
            "D:\\b",
        ])
        .unwrap();
        assert_eq!(
            change.command.method(),
            Some(AgentMethod::RequestSettingChange)
        );
        assert_eq!(change.command.params()["setting"], "backup_folder");

        let settings = parse(&["ch", "ai-settings"]).unwrap();
        assert_eq!(
            settings.command.method(),
            Some(AgentMethod::AiRequestSettings)
        );

        // Nothing here approves, skips the person, or names a destination.
        for args in [
            &["ch", "ask", "approve"][..],
            &["ch", "ask", "execute"][..],
            &["ch", "ask", "backup", "--node-id", "7", "--yes"][..],
            &[
                "ch",
                "ask",
                "backup",
                "--node-id",
                "7",
                "--destination",
                "D:\\x",
            ][..],
            &[
                "ch",
                "ask",
                "delete-files",
                "--node-id",
                "7",
                "--way",
                "recycle-bin",
                "--force",
            ][..],
            &["ch", "ask", "delete", "--node-id", "7"][..],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn revocation_verification_is_guest_but_requires_the_exact_high_entropy_profile_receipt() {
        let invocation = parse(&[
            "ch",
            "--profile",
            "qa-cli",
            "revocation",
            "verify",
            "--request-id",
            "41",
            "--client-request-id",
            "owner-qa:qa-cli:00112233445566778899aabb",
        ])
        .unwrap();
        assert_eq!(
            invocation.command.method(),
            Some(AgentMethod::CliRevocationVerify)
        );
        assert!(!invocation.command.requires_authentication());
        assert_eq!(invocation.command.params()["profile"], "qa-cli");
        assert_eq!(invocation.command.params()["requestId"], 41);

        for invalid in [
            "predictable",
            "owner-qa:other:00112233445566778899aabb",
            "owner-qa:qa-cli:00112233445566778899aab",
            "owner-qa:qa-cli:00112233445566778899AABB",
        ] {
            assert!(parse(&[
                "ch",
                "--profile",
                "qa-cli",
                "revocation",
                "verify",
                "--request-id",
                "41",
                "--client-request-id",
                invalid,
            ])
            .is_err());
        }
        assert!(parse(&[
            "ch",
            "--profile",
            "qa-cli",
            "revocation",
            "verify",
            "--request-id",
            "0",
            "--client-request-id",
            "owner-qa:qa-cli:00112233445566778899aabb",
        ])
        .is_err());
    }

    #[test]
    fn authority_credentials_and_generic_dispatch_are_unrepresentable() {
        for flag in FORBIDDEN_FLAGS {
            let with_value = format!("{flag}=synthetic-secret");
            assert!(parse(&["ch", "projects", &with_value]).is_err(), "{flag}");
        }
        assert!(parse(&["ch", "call", "--method", "agent_plan_execute"]).is_err());
        assert!(parse(&["ch", "cleanup", "inspect", "--destination", "C:\\x"]).is_err());
        assert!(parse(&["ch", "projects", "--yes"]).is_err());
        assert!(parse(&["ch", "projects", "--force"]).is_err());
    }

    #[test]
    fn profiles_and_credential_account_are_fixed_and_public() {
        let parsed = parse(&["ch", "--profile", "codex-1", "projects"]).unwrap();
        assert_eq!(parsed.profile, "codex-1");
        match crate::descriptor::app_identifier() {
            Some(identifier) => {
                let binding =
                    hangar_credentials::automation_cli::automation_cli_credential_binding(
                        identifier,
                    )
                    .unwrap();
                assert_eq!(
                    crate::descriptor::credential_account("projects", &parsed.profile).unwrap(),
                    binding.account("codex-1")
                );
            }
            None => {
                assert!(crate::descriptor::credential_account("projects", &parsed.profile).is_err())
            }
        }
        for invalid in ["", "UPPER", "-bad", "bad-", "bad--name", "slash/name"] {
            assert!(validate_profile(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn only_published_local_command_spellings_are_accepted() {
        for (command, expected_label) in [("help", "help"), ("version", "version")] {
            let parsed = parse(&["ch", command]).unwrap();
            assert_eq!(parsed.command.label(), expected_label);

            let profiled = parse(&["ch", "--profile", "default", command]).unwrap();
            assert_eq!(profiled.command.label(), expected_label);
        }

        for arguments in [
            &["ch"][..],
            &["ch", "--profile", "default"][..],
            &["ch", "--help"][..],
            &["ch", "-h"][..],
            &["ch", "--version"][..],
            &["ch", "-V"][..],
            &["ch", "--profile", "default", "--help"][..],
            &["ch", "--profile", "default", "-h"][..],
            &["ch", "--profile", "default", "--version"][..],
            &["ch", "--profile", "default", "-V"][..],
        ] {
            let error = parse(arguments).unwrap_err();
            assert_eq!(error.exit_code, crate::output::EXIT_USAGE, "{arguments:?}");
        }
    }

    #[test]
    fn typed_options_reject_duplicates_unknowns_and_dangerous_text() {
        assert!(parse(&["ch", "context", "--project-id", "1", "--project-id", "2"]).is_err());
        assert!(parse(&["ch", "context", "--node-id", "1"]).is_err());
        assert!(parse(&["ch", "context", "--project-id", "-1"]).is_err());
        assert!(parse(&[
            "ch",
            "cleanup",
            "inspect",
            "--target-node-id",
            "1",
            "--operation",
            "move-to-holding",
            "--action-label",
            "looks safe\u{202e}exe"
        ])
        .is_err());
    }

    #[test]
    fn help_is_a_complete_machine_readable_allowlist() {
        let help = help_data();
        assert_eq!(help["schema"], "codehangar/cli-help/1");
        assert_eq!(
            help["brokerBinding"]["schema"],
            "codehangar/cli-broker-binding/1"
        );
        assert_eq!(
            help["brokerBinding"]["appIdentifier"].as_str(),
            crate::descriptor::app_identifier()
        );
        assert_eq!(
            help["brokerBinding"]["mode"],
            crate::descriptor::broker_binding_mode()
        );
        assert_eq!(
            help["brokerBinding"]["credentialBindingSchema"],
            "codehangar/cli-credential-binding/1"
        );
        assert_eq!(
            help["brokerBinding"]["credentialAccountPrefix"].as_str(),
            crate::descriptor::credential_account_prefix().as_deref()
        );
        assert_eq!(
            help["machineContract"]["arbitraryMethodsOrJson"],
            "rejected"
        );
        assert_eq!(help["machineContract"]["cleanupExecution"], "unavailable");

        let commands = help["commands"].as_array().unwrap();
        let schemas = help["commandSchemas"].as_array().unwrap();
        assert_eq!(commands.len(), schemas.len());
        let names = schemas
            .iter()
            .map(|schema| schema["command"].as_str().unwrap())
            .collect::<Vec<_>>();
        for unpublished_alias in ["--help", "-h", "--version", "-V"] {
            assert!(!names.contains(&unpublished_alias));
        }
        assert_eq!(
            names.iter().copied().collect::<BTreeSet<_>>().len(),
            names.len()
        );
        assert_eq!(
            commands
                .iter()
                .map(|name| name.as_str().unwrap())
                .collect::<Vec<_>>(),
            names
        );
        for schema in schemas {
            assert!(schema["usage"]
                .as_str()
                .is_some_and(|value| value.starts_with("code-hangar")));
            assert!(matches!(
                schema["authentication"].as_str(),
                Some("none" | "broker_status" | "owner_revocation_receipt" | "profile")
            ));
            assert!(schema["purpose"]
                .as_str()
                .is_some_and(|value| !value.is_empty()));
            assert!(schema["options"].is_array());
        }

        let inspect = schemas
            .iter()
            .find(|schema| schema["command"] == "cleanup inspect")
            .unwrap();
        assert_eq!(inspect["options"][1]["choices"][0], "backup-protected");
        assert_eq!(inspect["options"][1]["choices"][1], "move-to-holding");
        assert_eq!(
            inspect["options"][2]["constraints"]["maximumCharacters"],
            160
        );
        let review = schemas
            .iter()
            .find(|schema| schema["command"] == "cleanup request-review")
            .unwrap();
        assert_eq!(review["options"][0]["constraints"]["characters"], 64);
        assert_eq!(
            review["options"][1]["constraints"]["maximumCharacters"],
            128
        );
        let revocation = schemas
            .iter()
            .find(|schema| schema["command"] == "revocation verify")
            .unwrap();
        assert_eq!(revocation["options"][1]["constraints"]["entropyBits"], 96);
        let serialized = serde_json::to_string(&help).unwrap();
        for forbidden in ["--token", "--method", "--params", "--yes", "--force"] {
            assert!(!serialized.contains(forbidden), "{forbidden}");
        }
    }
}
