use hangar_core::normalize_path;

const CONTEXT_NAMES: &[&str] = &[
    "readme.md",
    "agents.md",
    "claude.md",
    "gemini.md",
    ".cursorrules",
    ".clinerules",
    ".aider.conf.yml",
    "contributing.md",
    ".env.example",
    "docker-compose.yml",
    "makefile",
    "taskfile.yml",
    "justfile",
    "package.json",
    "pyproject.toml",
    "requirements.txt",
    "cargo.toml",
    "go.mod",
];

const SENSITIVE_NAMES: &[&str] = &[
    "credentials.json",
    "credential.json",
    "token.json",
    "secrets.json",
    "secret.json",
];

/// Files that hold credentials by convention. Each one is private under its
/// own name and under every name that continues it with a character other
/// than a letter or digit: a variant (`.env.local`, `.env-dev`), a backup
/// (`.npmrc.bak`), or a copy (`.env - Copy`, `.env (1)`, `.env~`). The
/// exceptions are a template and a document about the file (see
/// [`CredentialReading::is_private`]). `.envrc` (direnv) exports the same
/// secrets as `.env`; `_netrc` is the name curl and Git use for `.netrc` on
/// Windows, and `pgpass.conf` the Windows name of PostgreSQL's `.pgpass`.
/// Yarn keeps registry tokens in `.yarnrc.yml` (`npmAuthToken`), WordPress its
/// database password in `wp-config.php` and its local variants
/// `wp-config-local.php` and `wp-config.local.php` (DV-7; `wp-config-sample.php`
/// is the template), Composer and many tools their sign-ins in `auth.json`, rclone and
/// s3cmd their keys in `rclone.conf` and `.s3cfg`, and kubectl its cluster
/// keys in a file named `kubeconfig` wherever it is. `.boto` holds Google Cloud
/// Storage and AWS keys for gsutil and boto, and `.dockercfg` is Docker's older
/// registry sign-in file. `auth.json` in a translations folder is a translation
/// file, not a sign-in (see [`TRANSLATION_FOLDERS`]).
const CREDENTIAL_FILE_FAMILIES: &[&str] = &[
    ".env",
    ".envrc",
    ".npmrc",
    ".pypirc",
    ".netrc",
    "_netrc",
    ".pgpass",
    "pgpass.conf",
    ".yarnrc.yml",
    "wp-config.php",
    "wp-config-local.php",
    "wp-config.local.php",
    "auth.json",
    "rclone.conf",
    ".s3cfg",
    "kubeconfig",
    ".boto",
    ".dockercfg",
];

/// The sign-in file whose name is also an ordinary translation file's name: i18next and
/// similar libraries keep one JSON file per namespace (`public/locales/en/auth.json`).
const TRANSLATION_NAMESAKE: &str = "auth.json";

/// Folders of translation files (DV-7). An `auth.json` in a language's folder right
/// below one of these (`locales/en/auth.json`, `i18n/pt-BR/auth.json`) is a
/// translation file and stays readable. Only that layout counts (EV-3): a service or
/// package that happens to be called `messages`, `lang` or `i18n` keeps its tools'
/// `auth.json` private (`services/messages/auth.json`, `lang/tools/auth.json`). A
/// fixed store such as `.codex/auth.json` stays private wherever it is
/// ([`CREDENTIAL_STORES`]).
const TRANSLATION_FOLDERS: &[&str] = &[
    "locales",
    "locale",
    "i18n",
    "lang",
    "langs",
    "translations",
    "messages",
];

/// `parts` (lower case) names a file in a language's folder right below a translations
/// folder: `<translations folder>/<language code>/<file>`.
fn is_in_translations_folder(parts: &[&str]) -> bool {
    let count = parts.len();
    count >= 3
        && TRANSLATION_FOLDERS.contains(&parts[count - 3])
        && is_language_code(parts[count - 2])
}

/// A language code as translation libraries name folders: two letters, then any number
/// of short parts after `-` or `_` (`en`, `pt-br`, `zh_hans`, `sr-latn-rs`).
fn is_language_code(name: &str) -> bool {
    let mut pieces = name.split(['-', '_']);
    let Some(language) = pieces.next() else {
        return false;
    };
    language.len() == 2
        && language.bytes().all(|byte| byte.is_ascii_lowercase())
        && pieces.all(|piece| {
            (2..=4).contains(&piece.len()) && piece.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

/// The env file. It is also the extension of an env file named for what it
/// configures, `production.env`, `docker.env` or `app.dev.env`: the form
/// Docker Compose `env_file`, Kubernetes and systemd read. Such a name
/// follows every rule of `.env` itself (`docker.env.bak` is private like
/// `.env.bak`).
const ENV_FILE: &str = ".env";

/// A word that makes a credential file's name a template: anywhere after the
/// credential name (`.env.example`, `.env.local.sample`, `.env.example.md`,
/// `.npmrc.template`), or as the last word before a named env file's `.env`
/// (`example.env`, `app.sample.env`). Only a whole word counts (`resample.env`
/// is not a template). A template lists the variable names for the reader to
/// fill in, so it stays readable, searchable and indexed like any other doc.
const TEMPLATE_MARKERS: &[&str] = &["example", "sample", "template", "dist"];

/// OpenSSH key types, with the security-key ones (`id_ed25519_sk`). `id_<type>`
/// is a private key, as are the names people give their own keys by extending
/// it (`id_rsa_github`, `id_rsa.old`) and its copies (`id_rsa - Copy`); the
/// `.pub` half is the public key and stays readable. Only these types count,
/// so `id_card.md` or `id_mapping.json` are ordinary files. A private key has
/// no template form.
const SSH_KEY_TYPES: &[&str] = &[
    "rsa",
    "dsa",
    "ecdsa",
    "ecdsa_sk",
    "ed25519",
    "ed25519_sk",
    "xmss",
];

/// Extensions of prose ABOUT a credential file. A name that ends in one after
/// a word saying what it is (`.env-setup.md`, `id_rsa-setup.md`) is that
/// document, not the credential file.
///
/// Deliberately short. `.txt` is not one: Notepad saves `.env` as `.env.txt`,
/// and a file renamed in Explorer with the extensions hidden keeps its
/// `.txt`, so `.env.txt`, `.npmrc.txt` or `id_rsa.txt` is the credential file
/// itself. Nor is any format a credential file is written in: `.js` and
/// `.json` (env-cmd reads `.env.js`, `.env-cmdrc.json`), `.ts`, `.yaml`,
/// `.toml`, `.sh`, `.ps1` or `.php` (Symfony writes every secret to
/// `.env.local.php`).
const PROSE_EXTENSIONS: &[&str] = &["md", "markdown", "mdx", "mdc", "rst", "adoc"];

/// Extensions of source code in languages no tool reads settings from: a
/// program named after the credential file it handles (`id_rsa.go`,
/// `id_rsa_test.go`, `_netrc.py`) is code, not the file.
const SOURCE_EXTENSIONS: &[&str] = &["go", "rs", "py"];

/// Words that mark a file kept aside as a backup: `.env.bak`, `id_rsa.old`.
/// Before a document extension they keep the name private: `.env.bak.md` is
/// the backup renamed, not a document about the file. A copy's marker
/// (` - Copy`, ` (1)`) is not one of them: a copy is read as its original
/// (see [`without_copy_marker`]), so the copy Windows makes of `.npmrc.md` is
/// a document like `.npmrc.md`, and that of `.env.md` is private like it.
const BACKUP_WORDS: &[&str] = &["bak", "backup", "bkp", "old", "orig", "save", "tmp"];

pub fn is_markdown_path(path: &str) -> bool {
    normalize_path(path).to_ascii_lowercase().ends_with(".md")
}

/// Extensions the reader renders as Markdown. Wider than [`is_markdown_path`],
/// which also decides what counts as project context and what gets indexed:
/// Code Hangar registers itself for `.md`, `.markdown` and `.mdx` in Windows,
/// and Cursor rule files are `.mdc`, so all four have to render when opened.
/// Raw HTML and JSX in them stays escaped text, as in any `.md` file.
pub fn is_renderable_markdown_path(path: &str) -> bool {
    let lower = normalize_path(path).to_ascii_lowercase();
    [".md", ".markdown", ".mdx", ".mdc"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

pub fn is_context_path(path: &str) -> bool {
    // Vendored, cache and dependency trees (node_modules, cargo registry, etc.)
    // are full of README.md and config files that are not project context.
    // They must never be surfaced as "Recommended reading" or indexed as context.
    if is_heavy_or_protected_container_path(path) {
        return false;
    }
    let normalized = normalize_path(path).to_ascii_lowercase();
    let name = normalized.rsplit('/').next().unwrap_or(normalized.as_str());
    (CONTEXT_NAMES.contains(&name) && path_depth(&normalized) <= 2)
        || normalized.starts_with("docs/")
        || normalized.contains("/docs/")
        || normalized.starts_with("prompts/")
        || normalized.contains("/prompts/")
        || normalized.starts_with(".cursor/rules/")
        || normalized.contains("/.cursor/rules/")
        || (is_markdown_path(&normalized)
            && (normalized.starts_with(".claude/") || normalized.contains("/.claude/")))
        || (is_markdown_path(&normalized)
            && (normalized.starts_with("commands/")
                || normalized.contains("/commands/")
                || normalized.starts_with("instructions/")
                || normalized.contains("/instructions/")))
        // Any top-level Markdown file is project context. A root-level .md is a place the
        // author deliberately put a document — README, SECURITY_INVARIANTS, a design note, a
        // prompt file. Surveying the real project corpus, root .md are overwhelmingly genuine
        // docs; an earlier attempt to gate on a naming convention (an uppercase letter in the
        // name) silently missed whole projects whose docs are lowercase and that have no
        // README. The heavy/vendored guard above already excludes cache/dependency roots.
        // (path_depth <= 1 == a file directly in the project root.)
        || (is_markdown_path(&normalized) && path_depth(&normalized) <= 1)
}

pub fn context_priority(path: &str) -> i64 {
    let normalized = normalize_path(path).to_ascii_lowercase();
    let name = normalized.rsplit('/').next().unwrap_or(normalized.as_str());
    match name {
        "readme.md" => -100,
        "agents.md" => -95,
        "claude.md" => -90,
        "gemini.md" => -89,
        ".cursorrules" => -85,
        ".clinerules" => -84,
        ".env.example" => -75,
        "package.json" | "pyproject.toml" | "requirements.txt" | "cargo.toml" | "go.mod" => -55,
        _ if normalized.starts_with("docs/") || normalized.contains("/docs/") => -70,
        _ if normalized.starts_with("prompts/") || normalized.contains("/prompts/") => -65,
        _ if normalized.starts_with(".cursor/rules/") || normalized.contains("/.cursor/rules/") => {
            -80
        }
        _ if normalized.starts_with(".claude/") || normalized.contains("/.claude/") => -78,
        _ if normalized.starts_with("commands/")
            || normalized.contains("/commands/")
            || normalized.starts_with("instructions/")
            || normalized.contains("/instructions/") =>
        {
            -62
        }
        _ if is_markdown_path(path) => -40,
        _ => 0,
    }
}

/// Folders of sign-in keys and tokens as places: SSH, AWS, GnuPG, Azure CLI,
/// kubectl and Docker. A folder that is, holds or sits inside one is never
/// added on discovery's word alone, nor used for an export or opened for a
/// connected AI app. Which files in them are private is narrower: see
/// [`is_in_private_credential_folder`].
pub const CREDENTIAL_FOLDER_NAMES: &[&str] =
    &[".ssh", ".aws", ".gnupg", ".azure", ".kube", ".docker"];

/// True when `name` (one path component, any case) is one of
/// [`CREDENTIAL_FOLDER_NAMES`].
pub fn is_credential_folder_name(name: &str) -> bool {
    CREDENTIAL_FOLDER_NAMES
        .iter()
        .any(|folder| folder.eq_ignore_ascii_case(name))
}

/// Folders whose every file is private wherever they are (BV-5): SSH, AWS,
/// GnuPG and kubectl keep only keys and settings there.
const PRIVATE_CREDENTIAL_FOLDERS: &[&str] = &[".ssh", ".aws", ".gnupg", ".kube"];

/// The folder at `parts[index]` (lower case path parts) keeps only private
/// files: one of [`PRIVATE_CREDENTIAL_FOLDERS`], or Azure CLI's `.azure`
/// directly in a user's folder (`Users\<name>\.azure`, `/home/<name>/.azure`,
/// `/root/.azure`). A `.azure` folder inside a project holds deployment
/// settings and stays readable, except files the other rules catch; inside
/// `.docker` only `config.json` is private ([`CREDENTIAL_STORES`]).
fn is_private_credential_folder_at(parts: &[&str], index: usize) -> bool {
    let name = parts[index];
    if PRIVATE_CREDENTIAL_FOLDERS.contains(&name) {
        return true;
    }
    if name != ".azure" {
        return false;
    }
    (index >= 2 && matches!(parts[index - 2], "users" | "home"))
        || (index >= 1 && parts[index - 1] == "root")
}

/// `path` (any spelling) lies inside a folder whose every file is private
/// (see [`is_private_credential_folder_at`]).
pub fn is_in_private_credential_folder(path: &str) -> bool {
    let normalized = normalize_path(path).to_ascii_lowercase();
    let parts: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let folders = parts.len().saturating_sub(1);
    (0..folders).any(|index| is_private_credential_folder_at(&parts, index))
}

/// Sign-in files AI and developer tools keep under a fixed (folder, name):
/// Codex CLI's key and sign-in, Gemini CLI's Google sign-in, GitHub CLI's
/// token, GitHub Copilot's tokens. Their names alone ("auth.json",
/// "hosts.yml") are ordinary, so only the pair counts. A copy or backup
/// (`auth.json.bak`, `auth.json - Copy`) counts too.
const CREDENTIAL_STORES: &[(&str, &str)] = &[
    (".codex", "auth.json"),
    (".gemini", "oauth_creds.json"),
    ("gh", "hosts.yml"),
    ("github-copilot", "hosts.json"),
    ("github-copilot", "apps.json"),
    // Docker's sign-in for registries; the rest of `.docker` is readable.
    (".docker", "config.json"),
    // Maven's server passwords; a project's own `settings.xml` elsewhere is readable.
    (".m2", "settings.xml"),
];

/// Sign-in files under a fixed folder chain, matched on the file itself (the last parts
/// of the path) and its copies: Cloudflare Wrangler's OAuth token
/// (`.wrangler/config/default.toml`; a `default.toml` anywhere else is an ordinary
/// settings file), and the `hub` tool's GitHub token (`.config/hub`).
const CREDENTIAL_LEAF_STORES: &[&[&str]] = &[
    &[".wrangler", "config", "default.toml"],
    &[".config", "hub"],
];

/// `parts` (lower case) ends with one of [`CREDENTIAL_LEAF_STORES`], the file being
/// that name or a copy of it.
fn is_credential_leaf_store(parts: &[&str]) -> bool {
    CREDENTIAL_LEAF_STORES.iter().any(|store| {
        let Some((file, folders)) = store.split_last() else {
            return false;
        };
        parts.len() >= store.len()
            && parts[parts.len() - store.len()..parts.len() - 1] == *folders
            && is_named_copy(parts[parts.len() - 1], file)
    })
}

pub fn is_sensitive_path(path: &str) -> bool {
    let normalized = normalize_path(path).to_ascii_lowercase();
    let name = normalized.rsplit('/').next().unwrap_or(normalized.as_str());
    let parts: Vec<&str> = normalized
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    SENSITIVE_NAMES.contains(&name)
        || is_credential_file_name(name, is_in_translations_folder(&parts))
        || is_credential_leaf_store(&parts)
        || name.contains("credential")
        || name.contains("secret")
        || name.contains("token")
        || is_password_name(name)
        || normalized.contains("/.ssh/")
        || (0..parts.len().saturating_sub(1))
            .any(|index| is_private_credential_folder_at(&parts, index))
        || parts.windows(2).any(|pair| {
            CREDENTIAL_STORES
                .iter()
                .any(|(folder, file)| pair[0] == *folder && is_named_copy(pair[1], file))
        })
        || is_private_key_name(name)
        || is_infrastructure_secret_name(name)
}

/// `name` is `exact`, or `exact` followed by anything that doesn't continue
/// the name (`.bak`, ` - Copy`, ` (1)`).
fn is_named_copy(name: &str, exact: &str) -> bool {
    name == exact
        || name
            .strip_prefix(exact)
            .and_then(|suffix| suffix.chars().next())
            .is_some_and(|next| !next.is_ascii_alphanumeric())
}

/// A file of passwords by its name (lower case): `passwords.txt`,
/// `db_passwd`, `.htpasswd`, `password-policy.json`. A document, web page or
/// program about passwords stays readable (`password-reset.md`,
/// `ForgotPassword.tsx`, `PasswordHasher.cs`, `reset-password.html`): the name
/// ends in a [`PROSE_EXTENSIONS`], [`SOURCE_EXTENSIONS`] or
/// [`PASSWORD_CODE_EXTENSIONS`] extension (BV-5, owner decision). Settings and
/// data formats (`json`, `yaml`, `toml`, `ini`, `txt`, `env`, `xml`, `csv`,
/// `sql`...) and names without an extension stay private.
fn is_password_name(name: &str) -> bool {
    if !(name.contains("password") || name.contains("passwd")) {
        return false;
    }
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    !extension.is_some_and(|extension| {
        PROSE_EXTENSIONS.contains(&extension)
            || SOURCE_EXTENSIONS.contains(&extension)
            || PASSWORD_CODE_EXTENSIONS.contains(&extension)
    })
}

/// Source code and web pages in common languages, for [`is_password_name`]
/// only: the older `token`/`secret`/`credential` rule doesn't use it.
const PASSWORD_CODE_EXTENSIONS: &[&str] = &[
    "ts", "tsx", "js", "jsx", "mjs", "cjs", "vue", "svelte", "java", "kt", "cs", "swift", "rb",
    "php", "c", "h", "cpp", "hpp", "m", "scala", "dart", "lua", "ex", "exs", "html", "htm", "css",
    "scss", "sass", "less",
];

/// Secrets by their file kind (lower case): an Apple private key (`.p8`, any
/// name: a renamed `apns.p8` is still the key; a PICO-8 cart, which shares the
/// extension, is private too and the person can reveal it), a kubectl config
/// named for its cluster (`prod.kubeconfig`), Terraform state and its backup
/// (`terraform.tfstate`, `terraform.tfstate.backup`), which hold every
/// resource's secrets in plain text, and MySQL's client password file
/// (`.my.cnf`, and its copies).
fn is_infrastructure_secret_name(name: &str) -> bool {
    name.ends_with(".p8")
        || name.ends_with(".kubeconfig")
        || name.ends_with(".tfstate")
        || name.ends_with(".tfstate.backup")
        || is_named_copy(name, ".my.cnf")
}

/// A private key kept outside `.ssh` by its name (lower case): a key or certificate store
/// file (`server.pem`, `tls.key`, `cert.pfx`, `putty.ppk`), or a key named for its use
/// (`deploy_key`, `signing-key`, and backups such as `deploy_key.old`). Its public half
/// (`.pub`) and documents or programs about it (`deploy_key.md`, `api_key.py`) stay readable.
fn is_private_key_name(name: &str) -> bool {
    const KEY_FILE_EXTENSIONS: &[&str] =
        &[".pem", ".key", ".p12", ".pfx", ".ppk", ".keystore", ".jks"];
    const KEY_BACKUP_EXTENSIONS: &[&str] = &["old", "bak", "backup", "orig", "copy"];
    if KEY_FILE_EXTENSIONS
        .iter()
        .any(|extension| name.ends_with(extension))
    {
        return true;
    }
    let (stem, extension) = match name.split_once('.') {
        Some((stem, extension)) => (stem, Some(extension)),
        None => (name, None),
    };
    (stem.ends_with("_key") || stem.ends_with("-key"))
        && extension.is_none_or(|extension| KEY_BACKUP_EXTENSIONS.contains(&extension))
}

/// A credential file or private key by its name (lower case): under its own
/// name, a variant, backup or copy of one, or a named env file; never a
/// template, a public key or a document about one.
///
/// A copy is read as written and also as its original. Windows and browsers
/// put the copy's marker before the extension, which for a dotfile is its
/// whole name (` - Copy.npmrc`, ` - Copy (2).npmrc`, `pgpass (1).conf`,
/// `.env - Copy.local`), so the name is read again without it. The name is
/// private when either reading is: dropping a marker never makes a file
/// readable. `in_translations`: the file sits in a translations folder, where
/// `auth.json` is a translation file (DV-7); every other name keeps its rule.
fn is_credential_file_name(name: &str, in_translations: bool) -> bool {
    let private =
        |name: &str| credential_readings(name, in_translations).any(|reading| reading.is_private());
    private(name) || without_copy_marker(name).is_some_and(|original| private(&original))
}

/// What a credential name is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CredentialKind {
    /// `.env`, or an env file named for what it configures (`docker.env`).
    Env,
    /// Any other credential file: `.npmrc`, `.pypirc`, `.netrc`, `.pgpass`...
    File,
    /// An OpenSSH private key: `id_rsa`, `id_ed25519`...
    SshKey,
}

/// One way to read a file name as a credential name: what comes before it
/// (the name of a named env file, `docker` in `docker.env.bak`) and what
/// follows it (`.bak`; `.local` in `.env.local`, ` - Copy` in `id_rsa - Copy`).
struct CredentialReading<'a> {
    kind: CredentialKind,
    before: &'a str,
    after: &'a str,
}

impl CredentialReading<'_> {
    /// Whether this reading makes the file private. It does, unless it is:
    ///
    /// * a template, with a [`TEMPLATE_MARKERS`] word after the credential name
    ///   or as the last word before a named env file's `.env`;
    /// * the public half of an SSH key, `.pub`;
    /// * a document or program about the file: a [`PROSE_EXTENSIONS`] or
    ///   [`SOURCE_EXTENSIONS`] extension ends the name after a word that is
    ///   not a backup marker (`.env-setup.md`, `.env.local.md`,
    ///   `id_rsa-setup.md`, `id_rsa_test.go`), or right after the credential
    ///   name itself (`.npmrc.md`, `id_rsa.go`).
    ///
    /// After a backup marker it is the backup renamed and stays private
    /// (`.env.bak.md`, `id_rsa.old.md`). Right after the credential name, it
    /// also stays private for:
    ///
    /// * an env file, whatever the extension (`.env.md`, `docker.env.md`):
    ///   `.env.<word>` is how env loaders name the file they read for the mode
    ///   `<word>` (`.env.local`, `.env.staging`), so nothing in it says
    ///   "document", and an env file's lines are what people paste into a
    ///   note. A document about it says what it is (`.env.example.md`,
    ///   `.env-setup.md`);
    /// * a private key with a prose extension (`id_rsa.md`): the file is
    ///   nothing but the key, and a note holding one is named after it. A note
    ///   about keys says what it is (`id_rsa-setup.md`); code named after a
    ///   key type is a program (`id_rsa.go`).
    fn is_private(&self) -> bool {
        if self.kind == CredentialKind::SshKey {
            if self.after.ends_with(".pub") {
                return false;
            }
        } else if words(self.before)
            .next_back()
            .is_some_and(is_template_marker)
            || words(self.after).any(is_template_marker)
        {
            return false;
        }
        match document_middle(self.after) {
            None => true,
            Some((middle, _)) if ends_with_backup_marker(middle) => true,
            // Nothing between the credential name and the extension.
            Some((middle, written)) if words(middle).next().is_none() => match self.kind {
                CredentialKind::Env => true,
                CredentialKind::SshKey => written == Written::Prose,
                CredentialKind::File => false,
            },
            Some(_) => false,
        }
    }
}

/// Every reading of `name` (lower case) as a credential name: a credential
/// file or SSH key type starting the name, and `.env` after other text.
fn credential_readings(
    name: &str,
    in_translations: bool,
) -> impl Iterator<Item = CredentialReading<'_>> {
    let files = CREDENTIAL_FILE_FAMILIES.iter().filter_map(move |family| {
        if in_translations && *family == TRANSLATION_NAMESAKE {
            return None;
        }
        let after = name
            .strip_prefix(family)
            .filter(|after| continues_name(after))?;
        let kind = if *family == ENV_FILE {
            CredentialKind::Env
        } else {
            CredentialKind::File
        };
        Some(CredentialReading {
            kind,
            before: "",
            after,
        })
    });
    let ssh_keys = SSH_KEY_TYPES.iter().filter_map(move |key_type| {
        let after = name
            .strip_prefix("id_")?
            .strip_prefix(key_type)
            .filter(|after| continues_name(after))?;
        Some(CredentialReading {
            kind: CredentialKind::SshKey,
            before: "",
            after,
        })
    });
    let named_env_files = name.match_indices(ENV_FILE).filter_map(move |(at, _)| {
        let after = &name[at + ENV_FILE.len()..];
        (at > 0 && continues_name(after)).then_some(CredentialReading {
            kind: CredentialKind::Env,
            before: &name[..at],
            after,
        })
    });
    files.chain(ssh_keys).chain(named_env_files)
}

/// True when `after` ends a credential name or continues it: nothing, or a
/// character other than an ASCII letter or digit (`.local`, `-dev`, `_prod`,
/// ` - Copy`, ` (1)`, `~`). `.environment`, `.envs` or `.npmrcx` are other
/// names.
fn continues_name(after: &str) -> bool {
    after.chars().next().is_none_or(is_name_separator)
}

/// Any character but an ASCII letter or digit separates the words of a name.
/// Every other character belongs to a word (`Cópia`).
fn is_name_separator(character: char) -> bool {
    character.is_ascii() && !character.is_ascii_alphanumeric()
}

/// The words of `text`, split at every [`is_name_separator`] character.
fn words(text: &str) -> impl DoubleEndedIterator<Item = &str> {
    text.split(is_name_separator)
        .filter(|word| !word.is_empty())
}

fn is_template_marker(word: &str) -> bool {
    TEMPLATE_MARKERS.contains(&word)
}

/// How a document or program about a credential file is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    /// A [`PROSE_EXTENSIONS`] extension.
    Prose,
    /// A [`SOURCE_EXTENSIONS`] extension.
    Source,
}

/// What sits between a credential name and a prose or source extension that
/// ends the name (`-setup` in `.env-setup.md`, nothing in `id_rsa.go`), and
/// which kind of extension it is. None when the name ends in another
/// extension or none.
fn document_middle(after: &str) -> Option<(&str, Written)> {
    let (middle, extension) = after.rsplit_once('.')?;
    if PROSE_EXTENSIONS.contains(&extension) {
        Some((middle, Written::Prose))
    } else if SOURCE_EXTENSIONS.contains(&extension) {
        Some((middle, Written::Source))
    } else {
        None
    }
}

/// True when `middle` ends with a backup marker: a [`BACKUP_WORDS`] word
/// (`.bak`, `-old`) or an editor's `~`.
fn ends_with_backup_marker(middle: &str) -> bool {
    middle.ends_with('~')
        || words(middle)
            .next_back()
            .is_some_and(|word| BACKUP_WORDS.contains(&word))
}

/// The name without the copy marker Windows or a browser puts before its
/// extension: ` - Copy` (in any language), ` - Copy (2)`, ` (1)`, as often as
/// it repeats. ` - Copy (2).npmrc` reads `.npmrc`, `pgpass (1).conf` reads
/// `pgpass.conf`. None when the name has no extension or no such marker (a
/// marker at the end, `id_rsa - Copy`, is read as it stands).
fn without_copy_marker(name: &str) -> Option<String> {
    let (stem, extension) = name.split_at(name.rfind('.')?);
    let mut kept = stem;
    loop {
        if kept.ends_with(')') {
            let Some(open) = kept.rfind('(') else { break };
            kept = kept[..open].trim_end_matches(' ');
        } else if let Some(dash) = kept.rfind(" - ") {
            kept = &kept[..dash];
        } else {
            break;
        }
    }
    (kept.len() < stem.len()).then(|| format!("{kept}{extension}"))
}

pub fn protected_level_for_path(path: &str) -> Option<String> {
    let normalized = normalize_path(path).to_ascii_lowercase();
    if normalized.starts_with(".git/")
        || normalized.contains("/.git/")
        || normalized == ".git"
        || normalized.ends_with("/.git")
    {
        return Some("no_preview".to_string());
    }
    // Every folder whose files are all private, itself and everything in it,
    // like `.ssh` (a `.docker` or project `.azure` folder isn't one: BV-5).
    {
        let parts: Vec<&str> = normalized
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        if (0..parts.len()).any(|index| is_private_credential_folder_at(&parts, index)) {
            return Some("no_preview".to_string());
        }
    }
    if is_sensitive_path(path) {
        return Some("no_preview".to_string());
    }
    None
}

/// Extensions whose bytes are never indexable text.
///
/// `is_context_path` counts everything under a `docs/` folder as context, which
/// is right for the prose but also catches `docs/assets/screenshot.jpg`. Reading
/// a JPEG as UTF-8 fails, and that failure used to be recorded against the
/// entry — enough to make the whole inventory read as incomplete. A denylist is
/// deliberate rather than an allowlist of text types: an unknown extension
/// should still be tried and indexed if it turns out to be text, because that is
/// how an undocumented config or prompt format gets picked up.
const NEVER_TEXT_EXTENSIONS: &[&str] = &[
    // Images
    ".png",
    ".jpg",
    ".jpeg",
    ".gif",
    ".bmp",
    ".ico",
    ".webp",
    ".tiff",
    ".tif",
    ".avif",
    ".heic",
    // Documents and archives
    ".pdf",
    ".zip",
    ".gz",
    ".bz2",
    ".xz",
    ".7z",
    ".rar",
    ".tar",
    ".jar",
    ".whl",
    // Executables, libraries and debug data
    ".exe",
    ".dll",
    ".so",
    ".dylib",
    ".pdb",
    ".obj",
    ".lib",
    ".a",
    ".bin",
    ".msi",
    ".node",
    // Media
    ".mp3",
    ".mp4",
    ".wav",
    ".ogg",
    ".webm",
    ".mov",
    ".avi",
    ".mkv",
    ".flac",
    // Fonts
    ".woff",
    ".woff2",
    ".ttf",
    ".otf",
    ".eot",
    // Model weights and databases
    ".safetensors",
    ".gguf",
    ".ggml",
    ".onnx",
    ".pt",
    ".pth",
    ".ckpt",
    ".db",
    ".sqlite",
];

pub fn is_never_text_path(path: &str) -> bool {
    let normalized = normalize_path(path).to_ascii_lowercase();
    NEVER_TEXT_EXTENSIONS
        .iter()
        .any(|extension| normalized.ends_with(extension))
}

/// Source code and plain-text config that "Include code" in Search inside
/// files reads live (it is never indexed). Lock files, minified bundles and
/// source maps are generated, so they are left out.
const CODE_SEARCH_EXTENSIONS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "pyi", "go", "java", "kt", "kts", "swift",
    "c", "h", "cpp", "hpp", "cc", "hh", "cs", "fs", "rb", "php", "sh", "bash", "zsh", "ps1",
    "psm1", "bat", "cmd", "sql", "toml", "yaml", "yml", "ini", "cfg", "json", "jsonc", "html",
    "htm", "css", "scss", "sass", "less", "vue", "svelte", "astro", "lua", "r", "dart", "scala",
    "ex", "exs", "zig", "gradle", "graphql", "gql", "proto", "tf", "txt",
];
const CODE_SEARCH_NAMES: &[&str] = &["dockerfile", "makefile", "justfile", "procfile"];

pub fn is_code_search_path(path: &str) -> bool {
    let normalized = normalize_path(path).to_ascii_lowercase();
    let name = normalized.rsplit('/').next().unwrap_or(&normalized);
    if name.ends_with(".min.js")
        || name.ends_with(".min.css")
        || name.ends_with(".map")
        || name.ends_with("-lock.json")
        || name.ends_with("-lock.yaml")
        || matches!(
            name,
            "package-lock.json" | "npm-shrinkwrap.json" | "composer.lock" | "cargo.lock"
        )
    {
        return false;
    }
    if CODE_SEARCH_NAMES.contains(&name) {
        return true;
    }
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty() && CODE_SEARCH_EXTENSIONS.contains(&extension)
    })
}

/// May "Include code" read this file? The same privacy rules as the text
/// index: never private, protected, inside heavy folders such as
/// node_modules, or a kind of file that is never text.
pub fn should_search_code(path: &str) -> bool {
    is_code_search_path(path)
        && !is_markdown_path(path)
        && !is_never_text_path(path)
        && !is_sensitive_path(path)
        && protected_level_for_path(path).is_none()
        && !is_strong_protected_path(path)
        && !is_heavy_or_protected_container_path(path)
}

pub fn should_index_body(path: &str) -> bool {
    // Every Markdown document is read for its links, not only context files: an image a
    // blog post shows, or a file a nested README links to, is in use, and a cleanup check
    // must say so. Being indexed doesn't make a file recommended reading (`is_context_path`).
    (is_context_path(path)
        || (is_markdown_path(path) && !is_heavy_or_protected_container_path(path)))
        && !is_never_text_path(path)
        && !is_sensitive_path(path)
        && protected_level_for_path(path).is_none()
        && !is_strong_protected_path(path)
        && !is_heavy_or_protected_container_path(path)
}

pub fn collapse_default_for_path(path: &str) -> bool {
    path_components(path).iter().any(|part| {
        matches!(
            part.as_str(),
            ".git"
                | ".ssh"
                | "node_modules"
                | ".venv"
                | "venv"
                | "target"
                | "dist"
                | "build"
                | ".cache"
                | ".pytest_cache"
                | ".mypy_cache"
                | ".ruff_cache"
                | ".hypothesis"
                | ".tox"
                | ".nox"
                | ".turbo"
                | ".vite"
                | ".parcel-cache"
                | ".next"
                | ".nuxt"
                | ".svelte-kit"
                | "__pycache__"
                | "registry"
                | "vendor"
                | ".cargo"
                | ".rustup"
                | "site-packages"
                | ".pnpm"
                | "bower_components"
                | ".gradle"
        )
    })
}

pub fn is_heavy_or_protected_container_path(path: &str) -> bool {
    collapse_default_for_path(path)
}

pub fn is_strong_protected_path(path: &str) -> bool {
    let parts = path_components(path);
    parts.iter().any(|part| part == ".ssh") || is_ai_client_secret_config_parts(&parts)
}

/// Configuration files in which Code Hangar installs a raw per-application
/// MCP access token.  Their contents are never a normal preview surface: a
/// compromised renderer must not be able to turn a generic protected-file
/// reveal into credential extraction.
pub fn is_ai_client_secret_config_path(path: &str) -> bool {
    is_ai_client_secret_config_parts(&path_components(path))
}

fn is_ai_client_secret_config_parts(parts: &[String]) -> bool {
    fn is_named_copy(name: &str, exact: &str) -> bool {
        name == exact
            || name
                .strip_prefix(exact)
                .and_then(|suffix| suffix.chars().next())
                .is_some_and(|next| !next.is_ascii_alphanumeric())
    }

    parts.iter().any(|part| is_named_copy(part, ".claude.json"))
        || parts.windows(2).any(|pair| {
            (pair[0] == ".cursor" && is_named_copy(&pair[1], "mcp.json"))
                || (pair[0] == ".codex" && is_named_copy(&pair[1], "config.toml"))
        })
}

/// Defense in depth for renamed or copied client configuration files.  This
/// marker is the fixed environment key under which the raw connector token is
/// written.  Any text containing it stays inside the native Rust process and
/// is never returned to the webview.
pub fn contains_codehangar_mcp_token_marker(text: &str) -> bool {
    text.to_ascii_lowercase().contains("codehangar_mcp_token")
}

fn path_components(path: &str) -> Vec<String> {
    normalize_path(path)
        .to_ascii_lowercase()
        .split('/')
        .filter(|part| !part.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn path_depth(normalized_path: &str) -> usize {
    normalized_path
        .split('/')
        .filter(|part| !part.is_empty())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_search_reads_source_but_never_private_heavy_or_generated_files() {
        for path in [
            "src/main.rs",
            "app/views/Home.tsx",
            "scripts/build.ps1",
            "Cargo.toml",
            "config/app.yaml",
            "package.json",
            "Dockerfile",
            "notes.txt",
        ] {
            assert!(should_search_code(path), "{path}");
        }
        for path in [
            "README.md",
            ".env",
            "secrets/.env.local",
            "node_modules/react/index.js",
            "target/debug/build.rs",
            ".ssh/config",
            r"C:\Users\person\.cursor\mcp.json",
            "package-lock.json",
            "dist/app.min.js",
            "app.js.map",
            "logo.png",
            "Cargo.lock",
            ".json",
        ] {
            assert!(!should_search_code(path), "{path}");
        }
    }

    #[test]
    fn connector_token_configs_are_never_previewable_or_indexed() {
        for path in [
            r"C:\Users\person\.codex\config.toml",
            r"C:\Users\person\.codex\config.toml.bak",
            r"C:\Users\person\.cursor\mcp.json",
            r"C:\Users\person\.cursor\mcp.json.old",
            r"C:\Users\person\.claude.json",
            r"C:\Users\person\.claude.json.backup",
        ] {
            assert!(is_ai_client_secret_config_path(path), "{path}");
            assert!(is_strong_protected_path(path), "{path}");
            assert!(!should_index_body(path), "{path}");
        }
        assert!(!is_ai_client_secret_config_path(
            r"C:\project\docs\config.toml"
        ));
        assert!(!is_ai_client_secret_config_path(
            r"C:\project\.cursor\rules\style.mdc"
        ));
    }

    #[test]
    fn connector_token_marker_is_case_insensitive() {
        assert!(contains_codehangar_mcp_token_marker(
            r#"{"env":{"CODEHANGAR_MCP_TOKEN":"secret"}}"#
        ));
        assert!(contains_codehangar_mcp_token_marker(
            "codehangar_mcp_token = 'secret'"
        ));
        assert!(!contains_codehangar_mcp_token_marker(
            "ordinary_setting = true"
        ));
    }

    #[test]
    fn prioritises_context_files() {
        assert!(context_priority("README.md") < context_priority("src/main.ts"));
        assert!(is_context_path("docs/overview.md"));
        assert!(is_context_path(".cursor/rules/rule.md"));
        assert!(is_context_path(".claude/commands/review.md"));
        assert!(is_context_path("commands/summarise.md"));
        assert!(is_context_path("instructions/local.md"));
        // Top-level project docs are context even with non-whitelisted names.
        assert!(is_context_path("SECURITY_INVARIANTS.md"));
        assert!(is_context_path("ARCHITECTURE.md"));
        assert!(is_context_path("IMPLEMENTATION_PLAN.md"));
        // ...but a Markdown file nested below the root (and not in a context dir) is not.
        assert!(!is_context_path("notes/design.md"));
        assert!(!is_context_path("src/components/widget-readme.md"));
        // ANY top-level .md is context, regardless of case: the real project corpus shows root
        // .md are genuine docs (design notes, prompt files), and a case heuristic missed whole
        // projects whose docs are lowercase and that have no README.
        assert!(is_context_path("deep-notes.md"));
        assert!(is_context_path("todo.md"));
        assert!(is_context_path("prompt_claude_code_storyvideo.md"));
    }

    #[test]
    fn ignores_context_inside_vendored_trees() {
        // Real project context is still recognised.
        assert!(is_context_path("README.md"));
        assert!(is_context_path("crate/README.md"));
        assert!(!is_context_path("crates/a/README.md"));
        // Every Markdown document is read for its links (an image a post shows is in use),
        // without becoming recommended reading.
        assert!(should_index_body("crates/a/README.md"));
        assert!(should_index_body("notes/design.md"));
        assert!(!should_index_body("node_modules/pkg/readme.md"));
        // Vendored, cache and dependency trees are not project context.
        assert!(!is_context_path(
            ".local/cargo/registry/src/foo-1.0/README.md"
        ));
        assert!(!is_context_path("node_modules/pkg/readme.md"));
        assert!(!is_context_path("project/vendor/lib/docs/guide.md"));
        assert!(!is_context_path(".venv/lib/site-packages/pkg/README.md"));
        assert!(!is_context_path("target/doc/crate/index.md"));
        assert!(!is_context_path(".pytest_cache/README.md"));
        assert!(!is_context_path(".mypy_cache/docs/README.md"));
        assert!(!is_context_path(".next/docs/README.md"));
        assert!(!should_index_body(
            ".local/cargo/registry/src/foo-1.0/README.md"
        ));
    }

    /// Code Hangar registers itself in Windows for .md, .markdown and .mdx, and
    /// Cursor rules are .mdc: every one of them has to render when opened. The
    /// context/index predicate keeps its narrower meaning.
    #[test]
    fn every_registered_markdown_extension_renders() {
        for path in [
            "README.md",
            "CHANGELOG.markdown",
            "docs/page.mdx",
            ".cursor/rules/style.mdc",
            r"C:\Notes\TODO.MARKDOWN",
            "Guide.MDX",
        ] {
            assert!(is_renderable_markdown_path(path), "{path} must render");
        }
        for path in [
            "notes.txt",
            "archive.md.bak",
            "script.mdxx",
            "markdown",
            "readme",
            "photo.mdc.png",
        ] {
            assert!(!is_renderable_markdown_path(path), "{path} must not render");
        }
        // The context and index meaning is unchanged.
        assert!(!is_markdown_path("CHANGELOG.markdown"));
        assert!(!is_markdown_path(".cursor/rules/style.mdc"));
    }

    #[test]
    fn blocks_sensitive_files() {
        assert!(is_sensitive_path(".env"));
        assert!(is_sensitive_path("config/credentials.json"));
        assert!(!should_index_body(".env"));
    }

    /// CH-P2-08: `.env.local`, `.npmrc` or a copied `id_ed25519` beside the
    /// docs used to be previewed, indexed and searchable, because only the
    /// exact names `.env`, `id_rsa` and `id_ed25519` counted. Every credential
    /// file and variant is private now, wherever it sits: its name, size and
    /// dates are listed, its text is not.
    #[test]
    fn credential_files_and_their_variants_are_private() {
        for name in [
            ".env",
            ".env.local",
            ".env.production",
            ".env.development.local",
            ".env.test",
            ".env.keys",
            ".env.vault",
            ".env.bak",
            ".env-dev",
            ".env_staging",
            ".env.",
            ".envrc",
            ".envrc.local",
            ".npmrc",
            ".npmrc.bak",
            ".pypirc",
            ".netrc",
            "_netrc",
            ".pgpass",
            "pgpass.conf",
            "id_rsa",
            "id_dsa",
            "id_ecdsa",
            "id_ed25519",
            "id_ecdsa_sk",
            "id_ed25519_sk",
            "id_xmss",
            "id_rsa_github",
            "id_ed25519-work",
            "id_rsa.old",
            // An env file named for what it configures, and its variants and
            // backups, like `.env`'s own.
            "production.env",
            "docker.env",
            "app.dev.env",
            "local.env",
            "stack-prod.env",
            "web_staging.env",
            "docker.env.bak",
            "prod.env.old",
            "api.env.local",
            "docker.env~",
            "docker.env (1)",
            // A template marker counts only as a whole part.
            "resample.env",
            "appexample.env",
            ".env.examples",
            ".env.distribution",
            // Copies and backups, on every family: Explorer (` - Copy`), a
            // browser or "keep both" (` (1)`), an editor (`~`).
            ".env - Copy",
            ".env - Copy (2)",
            ".env (1)",
            ".env(2)",
            ".env~",
            ".env copy",
            ".envrc~",
            ".npmrc~",
            ".npmrc - Copy",
            ".pypirc (1)",
            ".netrc~",
            "_netrc - Copy",
            ".pgpass (2)",
            "pgpass.conf.bak",
            "pgpass.conf~",
            "id_rsa - Copy",
            "id_rsa - Copy (2)",
            "id_rsa~",
            "id_rsa (1)",
            "id_ed25519_sk~",
            // What Windows 11 Explorer names a copy made in the same folder
            // (measured 26 Sep 2026): the marker goes before the extension,
            // which for a dotfile is its whole name. Chromium browsers do the
            // same with ` (1)`, and Windows in another language says so in
            // its own words.
            " - Copy.env",
            " - Copy (2).env",
            " - Copy.npmrc",
            " - Copy (2).npmrc",
            " (1).npmrc",
            " - Cópia.pypirc",
            " - Kopie.netrc",
            " - Copy.envrc",
            " - Copy.pgpass",
            "docker - Copy.env",
            ".env - Copy.local",
            ".env - Copy.production",
            ".env - Cópia",
            "pgpass - Copy.conf",
            "pgpass - Copy (2).conf",
            "pgpass (1).conf",
            "id_rsa - Copy.old",
            // A document extension does not make a backup of the file a
            // document: it is the backup, renamed.
            ".env.bak.md",
            ".env.local.bak.md",
            ".env~.md",
            ".npmrc.bak.md",
            ".pypirc.orig.rst",
            "id_rsa.old.md",
            "id_ed25519.backup.go",
            "docker.env.bak.md",
            // The copy Windows or a browser makes of a private file is as
            // private as its original.
            ".env - Copy.md",
            ".env (1).md",
            // Nor right after `.env`: `.env.<word>` is the env file for the
            // mode `<word>`, and nothing in `.env.md` says "document".
            ".env.md",
            ".env.rst",
            ".env.py",
            "docker.env.md",
            "docker - Copy.env.md",
            // Nor prose right after a private key's name: a note holding the
            // key is named after it.
            "id_rsa.md",
            "id_ed25519.rst",
            "id_ed25519_sk.md",
            "id_rsa - Copy.md",
            // `.txt` is what Notepad and a rename with hidden extensions add
            // to the file itself.
            ".env.txt",
            ".env.local.txt",
            ".env-setup.txt",
            ".npmrc.txt",
            ".pgpass.txt",
            "id_rsa.txt",
            "docker.env.txt",
            // Formats a credential file is written in.
            ".env.js",
            ".env.json",
            ".env-cmdrc.json",
            ".env.local.php",
            ".env.yaml",
            ".env.sh",
            "app.env.ts",
            ".ENV.LOCAL",
            ".NpmRc",
            "ID_RSA",
            "PRODUCTION.ENV",
            "Docker.Env",
            ".ENV - COPY",
            " - COPY.NPMRC",
            "DOCKER.ENV.MD",
            "ID_RSA.TXT",
        ] {
            for place in [
                "",
                "docs/",
                "docs/setup/",
                "prompts/",
                ".cursor/rules/",
                r"C:\Work\app\docs\",
            ] {
                let path = format!("{place}{name}");
                assert!(is_sensitive_path(&path), "{path} must be private");
                assert_eq!(
                    protected_level_for_path(&path).as_deref(),
                    Some("no_preview"),
                    "{path} must not be previewed"
                );
                assert!(!should_index_body(&path), "{path} must never be indexed");
            }
        }
    }

    /// The other half of the same rule: a template lists the variables for the
    /// reader to fill in, and a public key is public. Both stay readable and,
    /// beside the docs, indexed and searchable.
    #[test]
    fn credential_templates_and_public_keys_stay_readable() {
        for name in [
            ".env.example",
            ".env.sample",
            ".env.template",
            ".env.dist",
            ".ENV.EXAMPLE",
            ".env.Dist",
            ".env-example",
            ".env_sample",
            ".env.local.example",
            ".env.production.sample",
            ".envrc.example",
            ".npmrc.example",
            ".pypirc.template",
            "example.env",
            "sample.env",
            "template.env",
            "dist.env",
            "app.sample.env",
            "app-example.env",
            "web_template.env",
            "stack.prod.dist.env",
            ".example.env",
            "EXAMPLE.ENV",
            "App.Sample.Env",
            // A template marker anywhere after the credential name, with a
            // document extension after it or not.
            ".env.example.md",
            ".env.example.txt",
            ".env.template.md",
            ".env.sample.rst",
            ".env.example.local",
            ".npmrc.example.md",
            "docker.env.example",
            "api.env.local.sample",
            // A copy of a template is a template.
            ".env.example - Copy",
            ".env - Copy.example",
            ".env.example (1)",
            ".env.example~",
            "id_rsa.pub",
            "id_ed25519.pub",
            "id_ecdsa_sk.pub",
            "id_rsa-cert.pub",
            "ID_ED25519.PUB",
            "id_rsa - Copy.pub",
            "id_rsa (1).pub",
        ] {
            let in_docs = format!("docs/{name}");
            assert!(!is_sensitive_path(name), "{name} must stay readable");
            assert!(!is_sensitive_path(&in_docs), "{in_docs} must stay readable");
            assert!(protected_level_for_path(&in_docs).is_none(), "{in_docs}");
            assert!(should_index_body(&in_docs), "{in_docs} must stay indexed");
        }
        // The root template is still recommended project context.
        assert!(is_context_path(".env.example"));
        assert!(should_index_body(".env.example"));
    }

    /// The rule matches the conventional names and their variants only, never
    /// a word inside another name, and a document or program about a
    /// credential file is that document: these are ordinary files.
    #[test]
    fn credential_file_look_alikes_stay_ordinary() {
        for path in [
            // Documents and code about a credential file: a document
            // extension after a word saying what it is, or right after the
            // name of a file that is not an env file.
            "docs/.env-setup.md",
            "docs/.env.local.md",
            "docs/.env.production.md",
            "docs/.env_vars.mdx",
            "docs/.env-setup.adoc",
            "docs/.npmrc.md",
            "docs/.npmrc-guide.md",
            "docs/.pypirc.md",
            "docs/.envrc.md",
            "docs/.netrc.markdown",
            "docs/pgpass.conf.md",
            "docs/id_rsa-setup.md",
            "docs/id_ed25519_sk-setup.md",
            "docs/id_rsa.pub.md",
            "docs/docker.env-guide.md",
            ".cursor/rules/.env-handling.mdc",
            "src/id_rsa.go",
            "src/id_rsa_test.go",
            "src/keys/id_ed25519.rs",
            "tools/id_rsa.py",
            "tools/_netrc.py",
            "DOCS/.ENV-SETUP.MD",
            "SRC/ID_RSA.GO",
            // A copy of such a document, named the way Windows or a browser
            // names it, is that document too.
            "docs/.env-setup - Copy.md",
            "docs/.env.local (1).md",
            "docs/.npmrc - Copy.md",
            "docs/.npmrc (1).md",
            "docs/id_rsa-setup (1).md",
            "src/id_rsa - Copy.go",
            // `resample.env` is private, but a note about it is a note.
            "docs/resample.env-notes.md",
            "environment.md",
            "docs/environment.md",
            "docs/env.md",
            "docs/env-setup.md",
            "docs/dotenv.md",
            ".environment",
            ".envs",
            "docs/npmrc-guide.md",
            ".npmrcx",
            "docs/netrc.md",
            ".netrcfile",
            // (`.pgpassword` was here; since SEC-1 a name holding "password"
            // is a file of passwords, so it is private.)
            ".pgpassfile",
            "docs/pgpass.md",
            "docs/id_card.md",
            "docs/id_mapping.json",
            "id_rsafoo",
            "grid_rsa",
            "docs/rsa.md",
            "docs/ssh-keys.md",
            // Named like an env file, but not one.
            "docs/my.envelope.md",
            ".envoy.yaml",
            "envoy.yaml",
            "app.environment",
            "production.envs",
            "docs/env",
            "renv.lock",
            ".renvignore",
            ".venv",
            "pyvenv.cfg",
        ] {
            assert!(!is_sensitive_path(path), "{path} must stay ordinary");
            assert!(protected_level_for_path(path).is_none(), "{path}");
        }
        for doc in [
            "docs/environment.md",
            "docs/id_card.md",
            "docs/my.envelope.md",
            "docs/.env-setup.md",
            "docs/.npmrc.md",
            "docs/id_rsa-setup.md",
            "docs/id_rsa.go",
            ".cursor/rules/.env-handling.mdc",
        ] {
            assert!(should_index_body(doc), "{doc} must stay indexed");
        }
    }

    /// Only the copy marker Windows or a browser puts before an extension is
    /// read away, and only to find the original's name: the name as written
    /// is always read as well.
    #[test]
    fn a_copy_is_read_as_its_original_too() {
        for (copy, original) in [
            (" - copy.npmrc", ".npmrc"),
            (" - copy (2).npmrc", ".npmrc"),
            (" (1).npmrc", ".npmrc"),
            (" - cópia.pypirc", ".pypirc"),
            ("pgpass - copy.conf", "pgpass.conf"),
            ("pgpass(3).conf", "pgpass.conf"),
            (".env - copy.local", ".env.local"),
            ("docker - copy - copy.env", "docker.env"),
            ("notes (draft) (2).md", "notes.md"),
        ] {
            assert_eq!(
                without_copy_marker(copy).as_deref(),
                Some(original),
                "{copy}"
            );
        }
        // No extension, a marker at the end, or no marker: the name as written.
        for name in [
            "id_rsa - copy",
            ".env - copy",
            ".env (1)",
            ".npmrc",
            ".env.local",
            "notes).md",
            "a-b.md",
            "",
        ] {
            assert_eq!(without_copy_marker(name), None, "{name}");
        }
    }

    /// A screenshot beside the prose it illustrates is ordinary, and everything
    /// under `docs/` counts as context — so the image was read as UTF-8, the
    /// read failed, and the failure was recorded against the inventory. One
    /// image was enough to disable Review & clean for every project.
    #[test]
    fn an_image_beside_the_docs_is_not_indexed_as_text() {
        assert!(is_context_path("docs/assets/screenshot-review-inbox.jpg"));
        assert!(
            !should_index_body("docs/assets/screenshot-review-inbox.jpg"),
            "a JPEG must never be opened as text, whatever folder it sits in"
        );

        for binary in [
            "docs/diagram.png",
            "docs/spec.pdf",
            "docs/assets/demo.mp4",
            "docs/fonts/inter.woff2",
            "docs/models/tiny.safetensors",
            "DOCS/ASSETS/SHOUTING.PNG",
        ] {
            assert!(
                !should_index_body(binary),
                "{binary} must not be read as text"
            );
        }

        // And the prose it sits next to is still indexed.
        for text in ["docs/architecture.md", "docs/notes.txt", "README.md"] {
            assert!(should_index_body(text), "{text} must still be indexed");
        }

        // An unknown extension is still tried: that is how an undocumented
        // config or prompt format gets picked up. The denylist is not a gate on
        // "types we know", only on types that cannot be text.
        assert!(should_index_body("docs/whatever.customformat"));
    }

    /// SEC-1: well-known credential stores are private, never shown without a
    /// reveal, indexed or searched; look-alikes stay readable.
    #[test]
    fn credential_stores_are_private_and_look_alikes_stay_readable() {
        for path in [
            "proj/.kube/config",
            "proj/.docker/config.json",
            "proj/.aws/credentials",
            "proj/.aws/config",
            "proj/.gnupg/pubring.kbx",
            r"C:\Users\u\.azure\msal_token_cache.json",
            "/home/u/.azure/azureProfile.json",
            ".kube/config",
            r"C:\Users\u\.Docker\config.json",
            "proj/.codex/auth.json",
            "proj/.codex/auth.json.bak",
            "proj/.gemini/oauth_creds.json",
            "proj/gh/hosts.yml",
            "proj/github-copilot/hosts.json",
            "proj/github-copilot/apps.json",
            "proj/AuthKey_ABC.p8",
            "proj/infra/terraform.tfstate",
            "proj/infra/terraform.tfstate.backup",
            "proj/.my.cnf",
            "proj/.my.cnf.bak",
            "proj/passwords.txt",
            "proj/db_passwd",
            "proj/.htpasswd",
            "proj/Passwords.csv",
            "proj/config/password-policy.json",
            "proj/password.yaml",
            "proj/.docker/config.json.bak",
            "proj/ApiKey_X1.p8",
            // Batch C: sign-in and key files under their own names, anywhere.
            "proj/wp-config.php",
            "proj/wp-config.php.bak",
            "proj/wp-config - Copy.php",
            // DV-7: WordPress's local database settings, with their copies.
            "proj/wp-config-local.php",
            "proj/wp-config.local.php",
            r"C:\sites\blog\WP-Config-Local.php",
            "proj/wp-config-local.php.bak",
            "proj/wp-config.local.php - Copy",
            "proj/.yarnrc.yml",
            "proj/.yarnrc.yml.old",
            "proj/auth.json",
            "proj/codex/auth.json",
            "proj/composer/auth.json",
            r"C:\Users\u\.m2\settings.xml",
            r"C:\Users\u\.config\rclone\rclone.conf",
            "/home/u/.s3cfg",
            "proj/deploy/kubeconfig",
            "proj/kubeconfig.yaml",
            "proj/prod.kubeconfig",
            // Every `.p8`: a renamed Apple key, and a PICO-8 cart too.
            "proj/apns.p8",
            "proj/push.p8",
            "proj/carts/game.p8",
            // Batch D (DV-3): gsutil/boto keys, Docker's older registry sign-in,
            // Wrangler's OAuth token, hub's GitHub token, and their copies.
            "proj/.boto",
            r"C:\Users\u\.boto",
            "proj/.boto.bak",
            "proj/.dockercfg",
            "proj/.dockercfg - Copy",
            r"C:\Users\u\.wrangler\config\default.toml",
            r"C:\Users\u\AppData\Roaming\xdg.config\.wrangler\config\default.toml",
            "proj/.wrangler/config/default.toml.bak",
            r"C:\Users\u\.config\hub",
            "/home/u/.config/hub",
            "proj/.config/hub.old",
            // DV-7: a sign-in `auth.json` anywhere but a translations folder, and
            // a fixed store even inside one.
            "proj/config/auth.json",
            "proj/locales/.codex/auth.json",
            r"C:\Users\u\.codex\auth.json",
            // A translations folder higher up than the grandparent doesn't count.
            "lang/proj/tools/auth.json",
            "messages/app/config/auth.json",
            // EV-3: a service or package named like a translations folder.
            "services/messages/auth.json",
            "packages/i18n/auth.json",
            "tools/lang/auth.json",
            "lang/tools/auth.json",
            "messages/api/auth.json",
            "proj/src/locale/auth.json",
            "proj/translations/auth.json",
            "proj/locales/en-/auth.json",
        ] {
            assert!(is_sensitive_path(path), "{path} must be private");
            assert!(protected_level_for_path(path).is_some(), "{path}");
            assert!(!should_index_body(path), "{path} must not be indexed");
            assert!(!should_search_code(path), "{path} must not be searched");
        }
        assert!(
            is_sensitive_path("token_input.tsx"),
            "existing rule unchanged"
        );
        for path in [
            "proj/docs/password-reset.md",
            "proj/src/passwords.py",
            "proj/src/password_check.rs",
            "proj/hosts.yml",
            "proj/gh/config.yml",
            "proj/docker/compose.yml",
            "proj/docker-compose.yml",
            "proj/docs/kube.md",
            "proj/notes.p8x",
            // BV-5: programs and pages about passwords, Docker's other files,
            // a project's Azure settings.
            "proj/src/ForgotPassword.tsx",
            "proj/src/password_input.tsx",
            "proj/src/ResetPassword.jsx",
            "proj/src/PasswordField.vue",
            "proj/src/ChangePassword.java",
            "proj/src/PasswordHasher.cs",
            "proj/src/PasswordReset.php",
            "proj/lib/password_screen.dart",
            "proj/web/reset-password.html",
            "proj/web/password.component.scss",
            "proj/.docker/Dockerfile",
            "proj/.docker/nginx/nginx.conf",
            "proj/.azure/config",
            "proj/.azure/main.bicep",
            "proj/infra/main.tf",
            "proj/my.cnf.example",
            // Batch C: templates, documents and look-alikes of the new names.
            "proj/wp-config-sample.php",
            // DV-7: templates and documents of the local variants stay readable.
            "proj/wp-config-local.php.example",
            "proj/wp-config.local.php.sample",
            "proj/docs/wp-config-local.php.md",
            "proj/wp-config-locale.php",
            "proj/.yarnrc.yml.example",
            "proj/auth.json.example",
            "proj/docs/auth.json.md",
            "proj/src/auth.ts",
            "proj/oauth.json",
            "proj/pom/settings.xml",
            "proj/docs/rclone.conf.md",
            "proj/rclone.conf.sample",
            "proj/docs/kubeconfig.md",
            "proj/kubeconfig.template",
            // Batch D (DV-3): templates, documents and look-alikes of the new names.
            "proj/.boto.example",
            "proj/docs/.boto.md",
            "proj/boto.cfg",
            "proj/.botorc",
            "proj/.dockercfg.sample",
            "proj/docs/.dockercfg.md",
            "proj/default.toml",
            "proj/config/default.toml",
            "proj/.wrangler/default.toml",
            "proj/.wrangler/state/v3/d1/default.toml",
            "proj/wrangler.toml",
            "proj/hub",
            "proj/.config/hub/README.md",
            "proj/.config/hubble.yaml",
            "proj/src/hub.ts",
            // DV-7: an `auth.json` in a translations folder is a translation file.
            "proj/public/locales/en/auth.json",
            "proj/public/locales/pt-BR/auth.json",
            "proj/src/locale/zh_Hans/auth.json",
            "proj/src/i18n/fr/auth.json",
            "proj/lang/en/auth.json",
            "proj/langs/de/auth.json",
            "proj/translations/sr-Latn-RS/auth.json",
            "proj/messages/en/auth.json",
            r"C:\Work\app\PUBLIC\LOCALES\EN\AUTH.JSON",
            "proj/locales/en/auth - Copy.json",
        ] {
            assert!(!is_sensitive_path(path), "{path} must stay readable");
        }
        // The translations exception is only for `auth.json`: other sign-in files in a
        // translations folder stay private.
        for path in [
            "proj/locales/en/.env",
            "proj/locales/.npmrc",
            "proj/i18n/.boto",
            "proj/messages/en/credentials.json",
        ] {
            assert!(is_sensitive_path(path), "{path} must be private");
        }
        // The folders themselves are protected like `.ssh`.
        for folder in ["proj/.aws", "proj/.kube", "proj/.ssh", r"C:\Users\u\.azure"] {
            assert!(protected_level_for_path(folder).is_some(), "{folder}");
        }
        for folder in ["proj/.docker", "proj/.azure"] {
            assert!(protected_level_for_path(folder).is_none(), "{folder}");
        }
        assert!(is_in_private_credential_folder(
            r"C:\Users\u\.aws\credentials"
        ));
        assert!(!is_in_private_credential_folder("proj/.docker/Dockerfile"));
        assert!(CREDENTIAL_FOLDER_NAMES
            .iter()
            .all(|name| is_credential_folder_name(name)));
        assert!(is_credential_folder_name(".AWS"));
        assert!(!is_credential_folder_name("aws"));
    }
}
