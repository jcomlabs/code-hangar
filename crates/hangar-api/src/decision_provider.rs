use crate::review_evidence::{
    age_words, at_or_inside, bounded_label, contents_fact, evidence_from_plan, fact,
    files_linking_in, folder_kind_fact, folders_holding, gitignore_status, list_facts,
    member_facts, path_key, plural, presence_now, project_marker_facts, project_root_manifest_fact,
    rebuild_established, rebuild_fact, rebuild_files, recreate_files_present, references_fact,
    splice_list_facts, IndexLink, LinkIndexFacts, ListCounts, MemberFile, Presence, ToolFolder,
    ToolFolderCheck, IN_USE_NOT_CHECKED, LIST_NOT_COMPLETE, MAX_GITIGNORE_BYTES, NAMES_ARE_CLUES,
    NOT_COMPARED_WITH_LOCKFILE, REFERENCES_INDEX_SCOPE, REFERENCES_MAY_BE_UNKNOWN,
    SCOPE_LIMITATION,
};
use crate::AppState;
use hangar_ai::decision::AskedEntry;
use hangar_ai::decision::DecisionAdvice;
use hangar_ai::decision::DecisionDisclosure;
use hangar_ai::decision::DecisionQuestion;
use hangar_ai::decision::KeySlot;
use hangar_ai::decision::SendStop;
use hangar_core::{JevEntryConfig, SecondOpinionConfig};
use hangar_intelligence::EvidenceBundle;
use hangar_mutation::FinalRemoveFactsError;
use std::sync::{Arc, Mutex, PoisonError};

/// The Second opinion settings: the default entry (off, Jev or General AI) and where Jev runs.
/// Settings saved before the two entries existed are migrated on read (see hangar-db).
pub fn decision_provider_get(state: &AppState) -> Result<SecondOpinionConfig, String> {
    state
        .db()?
        .second_opinion_config()
        .map_err(crate::to_message)
}
pub fn decision_provider_set(state: &AppState, config: SecondOpinionConfig) -> Result<(), String> {
    decision_provider_set_checking_key(state, config, None)
}
/// Saves the Second opinion settings after checking them and, when one was typed, the key for
/// the place Jev runs, by the same rules `decision_provider_key_set` applies. Anything refused is
/// refused before the settings or any key slot are written, so a failed save never replaces a
/// key that works. The key itself is saved afterwards by `decision_provider_key_set`. The same
/// save writes the projection an earlier build reads (see `legacy_projection`).
pub fn decision_provider_set_checking_key(
    state: &AppState,
    config: SecondOpinionConfig,
    key: Option<String>,
) -> Result<(), String> {
    let config = SecondOpinionConfig {
        source: config.source.trim().to_string(),
        jev: config.jev.map(|jev| JevEntryConfig {
            runs_at: jev.runs_at.trim().to_string(),
            address: jev.address.trim().to_string(),
            model: jev.model.trim().to_string(),
        }),
    };
    hangar_ai::decision::validate_settings(&config)?;
    if let Some(key) = key.as_deref().map(str::trim).filter(|key| !key.is_empty()) {
        let jev = config
            .jev
            .as_ref()
            .ok_or("Only Jev uses a key here. Nothing was saved.")?;
        let slot = KeySlot::for_runs_at(&jev.runs_at)
            .ok_or("Choose where Jev runs first. Nothing was saved.")?;
        hangar_ai::decision::key_check(slot, key, Some(&jev.address))
            .map_err(|error| format!("{error} Nothing was saved."))?;
    }
    state
        .db()?
        .set_second_opinion_config(&config, &hangar_ai::decision::legacy_projection(&config))
        .map_err(crate::to_message)
}

/// Where a Second opinion is asked from. The host builds that place's evidence and picks its
/// fixed question; the webview names the place and its ids, never the text that is sent.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DecisionContext {
    /// Review & clean, after a cleanup check.
    CleanupCheck { plan_job_id: String },
    /// Review & clean › Delete, in `mode` (`backupThenDelete`, `recycleBin` or `noBackup`).
    /// `unlisted`: the folders the scan keeps as one item that the person ticked
    /// (unlisted.rs); when any is ticked, the findings say so in counts and sizes only.
    ReviewDelete {
        plan_job_id: String,
        mode: String,
        #[serde(default)]
        unlisted: crate::UnlistedInclude,
    },
    /// Review & clean › Delete, when a link back to the folder being cleaned (or a folder
    /// above it) keeps every file (link_hold.rs). A Yes, and only a Yes, is retained as advisory
    /// output for that exact list. It never passes the hold; the person's separate local choice
    /// does that. `unlisted`: the folders the scan keeps as one item that the person ticked
    /// (unlisted.rs); the advice is bound to them too.
    ReviewDeleteLinks {
        plan_job_id: String,
        mode: String,
        #[serde(default)]
        unlisted: crate::UnlistedInclude,
    },
    /// Review & clean › Move to a recovery folder.
    ReviewMove { plan_job_id: String },
    /// Recovery › Delete permanently: one project (`group_id`) of a stored preview.
    RecoveryDelete {
        preview_id: String,
        digest: String,
        group_id: String,
    },
    /// Remove… › Remove from AI apps, and whether Code Hangar's own list is also chosen.
    AppListRemoval { project_id: i64, from_hangar: bool },
}

/// The ways to delete in Review & clean, as the webview names them.
const DELETE_MODES: [&str; 3] = ["backupThenDelete", "recycleBin", "noBackup"];
const UNKNOWN_PLACE: &str =
    "Code Hangar doesn't know where this second opinion is for. Nothing was sent.";

impl DecisionContext {
    fn question(&self) -> DecisionQuestion {
        match self {
            Self::CleanupCheck { .. } => DecisionQuestion::CleanupCheck,
            Self::ReviewDelete { .. } => DecisionQuestion::ReviewDelete,
            Self::ReviewDeleteLinks { .. } => DecisionQuestion::ReviewDeleteLinks,
            Self::ReviewMove { .. } => DecisionQuestion::ReviewMove,
            Self::RecoveryDelete { .. } => DecisionQuestion::RecoveryDelete,
            Self::AppListRemoval { .. } => DecisionQuestion::AppListRemoval,
        }
    }
    /// The Stop registry key. A cleanup check keeps its plain id, so Stop from the existing
    /// Review & clean card still reaches it; every other place has its own prefix.
    fn stop_key(&self) -> String {
        match self {
            Self::CleanupCheck { plan_job_id } => plan_job_id.clone(),
            Self::ReviewDelete {
                plan_job_id, mode, ..
            } => {
                format!("reviewDelete:{mode}:{plan_job_id}")
            }
            Self::ReviewDeleteLinks {
                plan_job_id, mode, ..
            } => {
                format!("reviewDeleteLinks:{mode}:{plan_job_id}")
            }
            Self::ReviewMove { plan_job_id } => format!("reviewMove:{plan_job_id}"),
            Self::RecoveryDelete {
                preview_id,
                group_id,
                ..
            } => format!("recoveryDelete:{preview_id}:{group_id}"),
            Self::AppListRemoval { project_id, .. } => format!("appListRemoval:{project_id}"),
        }
    }
    fn check(&self) -> Result<(), String> {
        match self {
            Self::ReviewDelete { mode, .. } | Self::ReviewDeleteLinks { mode, .. }
                if !DELETE_MODES.contains(&mode.as_str()) =>
            {
                Err("Code Hangar doesn't know that way to delete. Nothing was sent.".into())
            }
            Self::RecoveryDelete {
                preview_id,
                digest,
                group_id,
            } if preview_id.is_empty()
                || digest.is_empty()
                || group_id.is_empty()
                || preview_id.len() > 128
                || digest.len() > 256
                || group_id.len() > 512 =>
            {
                Err(UNKNOWN_PLACE.into())
            }
            Self::AppListRemoval { project_id, .. } if *project_id <= 0 => {
                Err(UNKNOWN_PLACE.into())
            }
            _ => Ok(()),
        }
    }
}

/// The place from the IPC arguments: `context` when the webview names one, otherwise the
/// cleanup check `plan_job_id` (what the Review & clean card has always sent).
pub fn decision_context(
    plan_job_id: Option<String>,
    context: Option<serde_json::Value>,
) -> Result<DecisionContext, String> {
    let context = match (context, plan_job_id) {
        (Some(value), _) => {
            serde_json::from_value::<DecisionContext>(value).map_err(|_| UNKNOWN_PLACE)?
        }
        (None, Some(plan_job_id)) => DecisionContext::CleanupCheck { plan_job_id },
        (None, None) => return Err(UNKNOWN_PLACE.into()),
    };
    context.check()?;
    Ok(context)
}

/// Second opinion sends on their way, by place, so Stop reaches the send the person is waiting
/// for. The app has one `AppState`; the key also names it, because every state numbers its
/// cleanup checks from plan-1.
static SENDS: Mutex<Sends> = Mutex::new(Sends {
    on_their_way: Vec::new(),
    early_stops: Vec::new(),
});

/// The sends on their way, and the Stops that named a send (by its id) before that send was
/// registered. The webview starts a send and can press Stop before the blocking task behind the
/// send has registered it; such a Stop is kept for a short while and the send it names starts
/// stopped, so it sends nothing. Both lists share one lock, so a Stop and a registration can't
/// miss each other.
struct Sends {
    on_their_way: Vec<(usize, String, Option<String>, Arc<SendStop>)>,
    early_stops: Vec<(usize, String, std::time::Instant)>,
}

/// How long a Stop that named a send not yet registered is kept for it.
const EARLY_STOP_KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(60);
/// The most early Stops kept at once; the oldest goes first.
const EARLY_STOPS_KEPT: usize = 64;

impl Sends {
    fn forget_old_early_stops(&mut self) {
        self.early_stops
            .retain(|(_, _, at)| at.elapsed() < EARLY_STOP_KEPT_FOR);
    }
}

fn state_key(state: &AppState) -> usize {
    Arc::as_ptr(&state.db) as usize
}
/// One send in `SENDS`, removed when the send is over however it ends.
struct RegisteredSend {
    stop: Arc<SendStop>,
}
impl RegisteredSend {
    #[cfg(test)]
    fn new(state: &AppState, stop_key: &str) -> Self {
        Self::with_id(state, stop_key, None)
    }
    /// `send_id` is the webview's id for this one send. A Stop that named it before this
    /// registration makes the send start stopped.
    fn with_id(state: &AppState, stop_key: &str, send_id: Option<&str>) -> Self {
        let stop = Arc::new(SendStop::default());
        let key = state_key(state);
        let mut sends = SENDS.lock().unwrap_or_else(PoisonError::into_inner);
        sends.forget_old_early_stops();
        if let Some(send_id) = send_id {
            let before = sends.early_stops.len();
            sends
                .early_stops
                .retain(|(state, id, _)| !(*state == key && id == send_id));
            if sends.early_stops.len() != before {
                stop.stop();
            }
        }
        sends.on_their_way.push((
            key,
            stop_key.to_string(),
            send_id.map(str::to_string),
            stop.clone(),
        ));
        Self { stop }
    }
}
impl Drop for RegisteredSend {
    fn drop(&mut self) {
        SENDS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .on_their_way
            .retain(|(_, _, _, stop)| !Arc::ptr_eq(stop, &self.stop));
    }
}
/// Stop, from Review & clean, for the Second opinion send on its way for this cleanup check.
pub fn decision_provider_cancel(state: &AppState, plan_job_id: &str) -> bool {
    cancel_key(state, plan_job_id, None)
}
/// Stop for the Second opinion send on its way for this place. A send that hasn't started
/// sending sends nothing; a Codex session is told to stop, which keeps the findings on this PC
/// if it stops before passing them on. Anything already sent can't be recalled; its answer is
/// ignored. Returns whether a send was on its way.
pub fn decision_provider_cancel_in(state: &AppState, context: &DecisionContext) -> bool {
    cancel_key(state, &context.stop_key(), None)
}
/// [`decision_provider_cancel_in`] that also names the one send to stop (`send_id`, the id
/// the webview gave that send). When that send isn't registered yet (Stop was pressed right
/// after Send), the Stop is kept for it and it starts stopped, sending nothing.
pub fn decision_provider_cancel_send(
    state: &AppState,
    context: &DecisionContext,
    send_id: Option<&str>,
) -> bool {
    cancel_key(state, &context.stop_key(), send_id)
}
fn cancel_key(state: &AppState, stop_key: &str, send_id: Option<&str>) -> bool {
    let key = state_key(state);
    let mut sends = SENDS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut found = false;
    let mut named_send_found = false;
    for (state, place, id, stop) in sends.on_their_way.iter() {
        if *state == key && place == stop_key {
            stop.stop();
            found = true;
            named_send_found |= send_id.is_some() && id.as_deref() == send_id;
        }
    }
    if let Some(send_id) = send_id.filter(|id| !id.is_empty() && id.len() <= 128) {
        if !named_send_found {
            sends.forget_old_early_stops();
            if sends.early_stops.len() >= EARLY_STOPS_KEPT {
                sends.early_stops.remove(0);
            }
            sends
                .early_stops
                .push((key, send_id.to_string(), std::time::Instant::now()));
        }
    }
    found
}

/// The evidence for one place, built by the host. Every builder here is read-only.
fn evidence(state: &AppState, context: &DecisionContext) -> Result<EvidenceBundle, String> {
    evidence_asked(state, context).map(|(evidence, _)| evidence)
}

/// [`evidence`], and for a question about a link hold the exact links it was built from.
fn evidence_asked(
    state: &AppState,
    context: &DecisionContext,
) -> Result<(EvidenceBundle, Option<LinkHoldAsked>), String> {
    context.check()?;
    let mut asked = None;
    let evidence = match context {
        DecisionContext::CleanupCheck { plan_job_id } => plan_evidence(state, plan_job_id, None)?,
        DecisionContext::ReviewDelete {
            plan_job_id,
            mode,
            unlisted,
        } => {
            // Folders listed one by one, or private or protected files ticked: the
            // opinion reads the same list the delete would take.
            if unlisted.changes_the_list() {
                ticked_delete_evidence(state, plan_job_id, mode, *unlisted)?
            } else {
                plan_evidence(state, plan_job_id, Some(delete_mode_fact(mode, *unlisted)))?
            }
        }
        DecisionContext::ReviewDeleteLinks {
            plan_job_id,
            mode,
            unlisted,
        } => {
            let (evidence, links) = link_hold_evidence(state, plan_job_id, mode, *unlisted)?;
            asked = Some(links);
            evidence
        }
        DecisionContext::ReviewMove { plan_job_id } => plan_evidence(
            state,
            plan_job_id,
            Some(fact(
                "choice",
                "the action the person is choosing (Review & clean)",
                "Move these files out of the project into a recovery folder, after a backup whose every copy is checked. They can be restored from Recovery. Private files and protected files stay in the project.".into(),
            )),
        )?,
        DecisionContext::RecoveryDelete {
            preview_id,
            digest,
            group_id,
        } => recovery_evidence(state, preview_id, digest, group_id)?,
        DecisionContext::AppListRemoval {
            project_id,
            from_hangar,
        } => app_list_evidence(state, *project_id, *from_hangar)?,
    };
    evidence.validate()?;
    if !crate::ai_assist::secret_reasons(
        &serde_json::to_string(&evidence).map_err(crate::to_message)?,
    )
    .is_empty()
    {
        return Err("Nothing was sent: the findings look like they contain a secret, such as a key or password.".into());
    }
    Ok((evidence, asked))
}

fn delete_mode_fact(
    mode: &str,
    include: crate::UnlistedInclude,
) -> hangar_intelligence::EvidenceFact {
    let how = match mode {
        "backupThenDelete" => "Back up, then delete: Code Hangar first copies every file to a backup folder and checks each copy, then deletes them from the project. The backup stays.",
        "recycleBin" => "Send to the Windows Recycle Bin: they can be restored from there until it's emptied. Code Hangar keeps no copy.",
        _ => "Delete permanently, with no backup: Code Hangar keeps no copy, they don't go to the Recycle Bin, and they can't be restored.",
    };
    fact(
        "choice",
        "the delete the person is choosing (Review & clean)",
        format!(
            "{how} {}",
            match (include.private, include.protected) {
                (false, false) => "Private files, protected files and files shared with other projects stay.",
                (true, false) => "The person ticked the project's private files too, so they are deleted with the rest. Protected files and files shared with other projects stay.",
                (false, true) => "The person ticked the project's protected files too, so they are deleted with the rest. Private files and files shared with other projects stay.",
                (true, true) => "The person ticked the project's private and protected files too, so they are deleted with the rest. Files shared with other projects stay.",
            }
        ),
    )
}

const NO_LINK_HOLD: &str = "No link keeps every file in this list any more, or one can't be read, so there's nothing to ask about. Nothing was sent. Press Check again.";

/// The link hold of a cleanup check (link_hold.rs), and the key an advisory Yes about it is
/// recorded under: the target, its fingerprint, the way to delete and every link with where it
/// points. Mutation code never consults this answer store.
/// Read-only. Refused when no readable link holds the whole list, or when any link can't be
/// read (such a list is never passed).
fn link_hold_key(
    state: &AppState,
    plan_job_id: &str,
    mode: &str,
    include: crate::UnlistedInclude,
) -> Result<(crate::link_hold::PlanLinkFacts, LinkHoldAsked), String> {
    let preview = state
        .plan_jobs
        .status(plan_job_id)
        .ok_or("Code Hangar can't find that cleanup check. Press Check again.")?;
    if preview.state != "completed" {
        return Err("Wait for the cleanup check to finish.".into());
    }
    let plan = preview.plan.ok_or("Run the cleanup check first.")?;
    // The list as a delete past the hold would treat it.
    let facts = crate::link_hold::plan_link_facts(state, &plan, include, true)?;
    let subject = facts
        .hold
        .subject
        .clone()
        .filter(|_| !facts.hold.is_empty())
        .ok_or(NO_LINK_HOLD)?;
    let key =
        crate::link_hold::pass_key(facts.node_id, &facts.fingerprint, mode, &subject, include);
    let asked = LinkHoldAsked {
        key,
        subject,
        list: facts.files.pass_digest(),
        links: u32::try_from(facts.hold.links.len()).unwrap_or(u32::MAX),
        outward: facts.outward.clone(),
    };
    Ok((facts, asked))
}

/// The link hold a Second opinion was asked about, exactly as its findings were built: the key
/// an advisory Yes is recorded under, the links it was about, the files of the list (each with its size
/// and last change, `ListFiles::pass_digest`), and the list's other links that point outside the
/// project with what each names. The answer is recorded under this, never under the links or
/// files as read again after the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LinkHoldAsked {
    key: String,
    subject: String,
    list: String,
    links: u32,
    outward: crate::link_hold::OutwardLinks,
}

/// What the links are and where they point, in fixed words and counts only: never a name
/// or a path.
fn link_hold_fact(hold: &crate::link_hold::LinkHold) -> hangar_intelligence::EvidenceFact {
    let to_itself = hold
        .links
        .iter()
        .filter(|link| link.levels_above == 0)
        .count() as u64;
    let above = hold.links.len() as u64 - to_itself;
    let highest = hold
        .links
        .iter()
        .map(|link| link.levels_above)
        .max()
        .unwrap_or(0) as u64;
    let mut parts = Vec::new();
    if to_itself > 0 {
        parts.push(format!(
            "{} back to the folder being cleaned itself",
            plural(to_itself, "link points", "links point")
        ));
    }
    if above > 0 {
        parts.push(format!(
            "{} to a folder that holds it (up to {} above it)",
            plural(above, "link points", "links point"),
            plural(highest, "level", "levels")
        ));
    }
    fact(
        "links",
        "the links in this list (Review & clean)",
        format!(
            "{}. A link is a junction or symbolic link: an entry that shows another folder's contents. Code Hangar read where each one points without following it. Deleting the files in this list would also empty what such a link shows, so Code Hangar kept every file. Every link in this list could be read.",
            parts.join("; ")
        ),
    )
}

/// The list's other readable links that point outside the project, in fixed words and a
/// count: kept like every link, never followed or deleted.
/// `None` when there is none.
fn outward_links_fact(
    outward: &crate::link_hold::OutwardLinks,
) -> Option<hangar_intelligence::EvidenceFact> {
    let count = outward.links.len() as u64;
    (count > 0).then(|| {
        fact(
            "outside_links",
            "the links in this list (Review & clean)",
            if count == 1 {
                "1 other link in this list points outside the project. Code Hangar read where it points without following it; like every link, it is kept, never followed or deleted, and what it points to isn't touched.".into()
            } else {
                format!("{count} other links in this list point outside the project. Code Hangar read where each one points without following it; like every link, they are kept, never followed or deleted, and what they point to isn't touched.")
            },
        )
    })
}

/// What the live check did with the holding links, in fixed words: they are kept and never
/// followed. It says only what the live check (`live_inventory`) does: the size and
/// last-changed date of every other recorded entry are compared with the scan's record now;
/// no file's contents are read for a second opinion.
fn links_kept_fact(links_kept: u64, live_complete: bool) -> hangar_intelligence::EvidenceFact {
    let kept = if links_kept == 1 {
        "The link is kept and never followed"
    } else {
        "The links are kept and never followed"
    };
    let rest = if live_complete {
        "; the size and last-changed date of every other recorded entry were checked now."
    } else {
        ". Not every other recorded entry could be checked now."
    };
    fact(
        "live_check",
        "Code Hangar's live check of this list (Review & clean)",
        format!("{kept}{rest}"),
    )
}

/// The folders the scan keeps as one item (node_modules, target, .git and the like), in fixed
/// words, counts and sizes only: never a name or a path. `None` when the list has none.
fn unlisted_fact(
    unlisted: &[crate::DeleteUnlistedFolder],
) -> Option<hangar_intelligence::EvidenceFact> {
    if unlisted.is_empty() {
        return None;
    }
    // `shared_cache`: None counts every folder of that kind; Some(false) only the ones that are
    // not a shared cache, Some(true) only the shared caches, which are described apart because
    // other programs use them and download the files again.
    let sum = |kind: &str, shared_cache: Option<bool>| {
        unlisted
            .iter()
            .filter(|folder| {
                folder.included
                    && folder.kind == kind
                    && shared_cache.is_none_or(|wanted| {
                        crate::unlisted::is_inside_cache_folder(&folder.path) == wanted
                    })
            })
            .fold(
                (0u64, 0u64, 0u64, 0u64),
                |(count, files, bytes, links), folder| {
                    (
                        count + 1,
                        // The files that can join the list, with their size (not every
                        // file found: private and shared ones stay).
                        files + folder.eligible_files,
                        bytes.saturating_add(folder.bytes),
                        links + folder.links,
                    )
                },
            )
    };
    let mut parts = Vec::new();
    let (count, files, bytes, links) = sum("rebuildable", Some(false));
    if count > 0 {
        parts.push(format!(
            "The person chose to include {} that the scan keeps as one item (package, build or tool folders, which tools such as npm install or cargo build usually rebuild): {} ({}), listed now one by one without following anything; {} inside {} kept.",
            plural(count, "folder", "folders"),
            plural(files, "file", "files"),
            crate::review_evidence::size_text(bytes),
            plural(links, "link", "links"),
            if links == 1 { "is" } else { "are" }
        ));
    }
    let (count, files, bytes, links) = sum("rebuildable", Some(true));
    if count > 0 {
        parts.push(format!(
            "The person chose to include {} that other programs use as a cache ({} files, {}), listed now one by one: {} inside {} kept. Those programs download the files again the next time they need them.",
            plural(count, "folder", "folders"),
            files,
            crate::review_evidence::size_text(bytes),
            plural(links, "link", "links"),
            if links == 1 { "is" } else { "are" }
        ));
    }
    let (count, files, bytes, links) = sum("git", None);
    if count > 0 {
        parts.push(format!(
            "The person chose to include {} ({}, {}; {} inside kept). Deleting them loses the project's history, which no tool rebuilds.",
            plural(count, "Git history folder", "Git history folders"),
            plural(files, "file", "files"),
            crate::review_evidence::size_text(bytes),
            plural(links, "link", "links")
        ));
    }
    let staying = unlisted.iter().filter(|folder| !folder.included).count() as u64;
    // What a delete's list takes from inside folders that stay: only files an earlier scan
    // recorded there (the list-based findings count them; see `delete_list_facts`).
    let recorded = unlisted
        .iter()
        .filter(|folder| !folder.included)
        .fold(0u64, |files, folder| files + folder.eligible_files);
    if staying > 0 && recorded == 0 {
        parts.push(format!(
            "{} the scan keeps as one item {} as {}: nothing in {} is deleted.",
            plural(staying, "folder", "folders"),
            if staying == 1 { "stays" } else { "stay" },
            if staying == 1 { "it is" } else { "they are" },
            if staying == 1 { "it" } else { "them" }
        ));
    } else if staying > 0 {
        parts.push(format!(
            "{} the scan keeps as one item {} unlisted: Code Hangar lists nothing new inside {}, and only the {} its scan recorded there earlier {} in this list.",
            plural(staying, "folder", "folders"),
            if staying == 1 { "stays" } else { "stay" },
            if staying == 1 { "it" } else { "them" },
            plural(recorded, "file", "files"),
            if recorded == 1 { "is" } else { "are" }
        ));
    }
    Some(fact(
        "unlisted",
        "folders the scan keeps as one item (Review & clean)",
        parts.join(" "),
    ))
}

/// Review & clean › Delete with folders the scan keeps as one item ticked (unlisted.rs): list
/// them now the way the delete check does, describe the list the delete would take from that
/// list itself (the files found inside them included, so no fact contradicts another), and add
/// the same anonymous counts-only fact the link-hold question carries. The ticks and the list
/// are bound into the evidence identity, so an answer about the list without them (or about
/// other files) never stands for the list with them. Read-only.
fn ticked_delete_evidence(
    state: &AppState,
    plan_job_id: &str,
    mode: &str,
    include: crate::UnlistedInclude,
) -> Result<EvidenceBundle, String> {
    let preview = state
        .plan_jobs
        .status(plan_job_id)
        .ok_or("Code Hangar can't find that cleanup check. Press Check again.")?;
    if preview.state != "completed" {
        return Err("Wait for the cleanup check to finish.".into());
    }
    let plan = preview.plan.ok_or("Run the cleanup check first.")?;
    // The cleanup check's own findings first, so a check that changed is refused in their words.
    let built = plan_evidence_keeping(
        state,
        plan_job_id,
        Some(delete_mode_fact(mode, include)),
        &[],
        &Default::default(),
    )?;
    let checked = crate::link_hold::plan_link_facts(state, &plan, include, false)?;
    let mut evidence = built.evidence;
    let unlisted_complete = checked.unlisted.iter().all(|folder| !folder.unreadable);
    if !unlisted_complete {
        evidence.limitations.push("A folder the person chose to include couldn't be listed completely, so it stays as one item.".into());
        evidence.coverage_complete = false;
    }
    let (list, unlisted, list_complete) = delete_list_facts(
        &checked,
        built.shared_objects,
        built.affected_references,
        built.live_complete && unlisted_complete,
    );
    // A list not every file of which could be checked is
    // incomplete evidence, and no file is opened to count it.
    if !list_complete {
        evidence.limitations.push(LIST_NOT_COMPLETE.into());
        evidence.coverage_complete = false;
    }
    evidence.limitations.push(IN_USE_NOT_CHECKED.into());
    splice_list_facts(&mut evidence.facts, list);
    evidence.facts.extend(unlisted_fact(&unlisted));
    evidence.target_fingerprint = blake3::hash(
        format!(
            "{}:{}:{}",
            evidence.target_fingerprint,
            include.key(),
            checked.files.digest()
        )
        .as_bytes(),
    )
    .to_hex()
    .to_string();
    Ok(evidence)
}

/// The facts about what a delete's list holds, built from that list itself (link_hold.rs
/// `ListFiles`): the files the delete would take and the files that stay, those found now inside
/// ticked folders the scan keeps as one item included (review_evidence.rs `list_facts`). Also
/// the folders the scan keeps as one item, each ticked one with the files the delete would take
/// from it, so its own fact agrees with the rest. Counts, sizes and times only. The last value
/// says whether every file of the list could be checked (its last change and its number of
/// names read); when not, the caller's evidence isn't complete.
fn delete_list_facts(
    checked: &crate::link_hold::PlanLinkFacts,
    shared_objects: u64,
    affected_references: u64,
    complete: bool,
) -> (
    Vec<hangar_intelligence::EvidenceFact>,
    Vec<crate::DeleteUnlistedFolder>,
    bool,
) {
    let files = &checked.files;
    let staying = |kept: fn(&hangar_mutation::KeptReason) -> bool| {
        files
            .staying
            .iter()
            .filter(|(_, reason)| kept(reason))
            .count() as u64
    };
    let private_or_protected = staying(|reason| {
        matches!(
            reason,
            hangar_mutation::KeptReason::Private | hangar_mutation::KeptReason::Protected
        )
    });
    let multi_name = staying(|reason| *reason == hangar_mutation::KeptReason::MultiName);
    let held: Vec<&crate::link_hold::ListFile> = files
        .taken
        .iter()
        .chain(files.staying.iter().map(|(file, _)| file))
        .collect();
    let counts = ListCounts {
        taken_files: files.taken.len() as u64,
        taken_bytes: files
            .taken
            .iter()
            .fold(0u64, |bytes, file| bytes.saturating_add(file.bytes)),
        private_or_protected,
        multi_name,
        other_staying: files.staying.len() as u64 - private_or_protected - multi_name,
        folders: folders_holding(
            std::path::Path::new(&checked.target.path),
            held.iter().map(|file| file.path.as_path()),
        ),
        uncounted_folders: checked
            .unlisted
            .iter()
            .filter(|folder| !folder.included)
            .count() as u64,
    };
    let members: Vec<MemberFile> = held
        .iter()
        .map(|file| MemberFile {
            name: file
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            modified_unix: file.modified_unix,
        })
        .collect();
    let files_checked =
        files.unchecked == 0 && held.iter().all(|file| file.modified_unix.is_some());
    let complete = complete && files_checked;
    // Each folder the scan keeps as one item: the files of this list inside it that the delete
    // may take (those that stay only because a link points to them included, as the listing
    // counts them). For a ticked one, those it listed now; for one that stays, only what Code
    // Hangar's scan recorded inside it (normally nothing: the scan doesn't list inside them).
    let joinable: Vec<&crate::link_hold::ListFile> = files
        .taken
        .iter()
        .chain(
            files
                .staying
                .iter()
                .filter(|(_, reason)| {
                    matches!(
                        reason,
                        hangar_mutation::KeptReason::LinkTarget
                            | hangar_mutation::KeptReason::BesideUnreadLink
                    )
                })
                .map(|(file, _)| file),
        )
        .collect();
    let unlisted = checked
        .unlisted
        .iter()
        .cloned()
        .map(|mut folder| {
            if let Some(root) = checked.project_root.as_deref() {
                let key = path_key(&root.join(&folder.path));
                let inside: Vec<&&crate::link_hold::ListFile> = joinable
                    .iter()
                    .filter(|file| at_or_inside(&path_key(&file.path), &key))
                    .collect();
                folder.eligible_files = inside.len() as u64;
                folder.bytes = inside
                    .iter()
                    .fold(0u64, |bytes, file| bytes.saturating_add(file.bytes));
            }
            folder
        })
        .collect();
    (
        list_facts(
            &checked.target.kind,
            &counts,
            &members,
            shared_objects,
            affected_references,
            complete,
            unix_now(),
        ),
        unlisted,
        files_checked,
    )
}

/// Review & clean › Delete when a link keeps every file: the delete's evidence, the links'
/// facts, and what deleting past the link would do. The link key is bound into the evidence
/// identity, so an answer about one list and its links never counts for another.
fn link_hold_evidence(
    state: &AppState,
    plan_job_id: &str,
    mode: &str,
    include: crate::UnlistedInclude,
) -> Result<(EvidenceBundle, LinkHoldAsked), String> {
    let (checked, asked) = link_hold_key(state, plan_job_id, mode, include)?;
    // Each holding link with where it pointed when the findings were built: the live check
    // counts it as kept only while it still points there. The list's other links that point
    // outside the project count the same way while each still names what it named.
    let held: Vec<(std::path::PathBuf, std::path::PathBuf)> = checked
        .hold
        .links
        .iter()
        .map(|link| (link.path.clone(), link.target.clone()))
        .collect();
    let built = plan_evidence_keeping(
        state,
        plan_job_id,
        Some(delete_mode_fact(mode, include)),
        &held,
        &checked.outward,
    )?;
    let mut evidence = built.evidence;
    // AI advice boundary: no file, folder or link name or path reaches this question,
    // so names in a repository can't steer the answer. Only facts in fixed words, counts, sizes
    // and levels stay; the target's and entries' names, the folder-name clue, file-type
    // extensions and the names of the project's own files are left out.
    evidence
        .facts
        .retain(|fact| LINK_HOLD_FACTS.contains(&fact.id.as_str()));
    // No preview entry is sent at all, so the note about the first 24 doesn't apply. The two
    // general limitations are replaced below by narrower ones: what Code Hangar's link index
    // doesn't read always stays, and the folder-name clue stays unless this question's own
    // facts show more.
    evidence.limitations.retain(|limitation| {
        !limitation.starts_with("Only the first 24 preview entries")
            && limitation != SCOPE_LIMITATION
    });
    // The holding links are the one thing Code Hangar deliberately never follows, and the other
    // links that point outside the project are kept the same way. They were read now as links
    // (where each points, without following it), so they don't make the live check incomplete;
    // anything else that couldn't be verified still does (an unreadable link refuses the
    // question outright), and keeps its limitation and blocker from `plan_evidence_keeping`.
    // A ticked folder the scan keeps as one item that couldn't be listed completely stays as one
    // item: a link inside it can't be seen, so that is reported as incomplete too.
    let unlisted_complete = checked.unlisted.iter().all(|folder| !folder.unreadable);
    if !unlisted_complete {
        evidence.limitations.push("A folder the person chose to include couldn't be listed completely, so it stays as one item and a link inside it can't be seen.".into());
    }
    let live_complete = built.live_complete && unlisted_complete;

    // What the host checked beyond the names: Code Hangar's own link index, and the package
    // tool files next to each package or build folder of the list.
    // The index is read before the list's facts: the inventory's known affected references and
    // the references fact are the same count, so they can never contradict each other.
    let target = &checked.target;
    let whole_project = target.kind == "project";
    #[cfg(test)]
    before_link_index_read();
    let index = match checked.project_root.as_deref() {
        Some(root) => {
            let unindexed: Vec<std::path::PathBuf> = checked
                .unlisted
                .iter()
                .filter(|folder| folder.included)
                .map(|folder| root.join(&folder.path))
                .collect();
            link_index_facts(
                state,
                target.project_id,
                root,
                std::path::Path::new(&target.path),
                &unindexed,
            )?
        }
        None => LinkIndexFacts {
            complete: false,
            files_linking_in: 0,
        },
    };
    // What the list holds, from the list a delete past the hold would take (the files found now
    // inside ticked folders included), in place of the scan record's counts: no fact says
    // "0 files" next to files listed now. A list not every file of which could be checked
    // leaves the findings incomplete.
    let (list, unlisted, list_complete) = delete_list_facts(
        &checked,
        built.shared_objects,
        index.files_linking_in,
        live_complete,
    );
    evidence.coverage_complete = built.plan_complete && live_complete && list_complete;
    splice_list_facts(
        &mut evidence.facts,
        list.into_iter()
            .filter(|fact| LINK_HOLD_FACTS.contains(&fact.id.as_str()))
            .collect(),
    );
    let unlisted = &unlisted;
    let (tools, list_files) = tool_folder_checks(
        checked.project_root.as_deref(),
        target,
        &checked.files,
        unlisted,
    );
    // What the index doesn't read always stays a limitation, and so does what the list's
    // counting doesn't open.
    let mut limitations: Vec<String> = Vec::new();
    if !index.complete {
        evidence.coverage_complete = false;
        limitations.push(REFERENCES_MAY_BE_UNKNOWN.into());
    }
    limitations.push(REFERENCES_INDEX_SCOPE.into());
    limitations.push(
        if rebuild_established(&tools, list_files) {
            NOT_COMPARED_WITH_LOCKFILE
        } else {
            NAMES_ARE_CLUES
        }
        .into(),
    );
    limitations.push(IN_USE_NOT_CHECKED.into());
    if !list_complete {
        limitations.push(LIST_NOT_COMPLETE.into());
    }
    limitations.append(&mut evidence.limitations);
    evidence.limitations = limitations;

    evidence.facts.push(link_hold_fact(&checked.hold));
    evidence.facts.extend(outward_links_fact(&checked.outward));
    evidence
        .facts
        .push(links_kept_fact(built.links_kept, live_complete));
    evidence.facts.extend(unlisted_fact(unlisted));
    evidence.facts.extend(rebuild_fact(&tools, list_files));
    evidence.facts.push(references_fact(index, whole_project));
    evidence.facts.push(fact(
        "past_link",
        "what deleting past the link would do (Review & clean)",
        "If the person goes ahead, every file in this list that Code Hangar can delete is deleted, except the links themselves. A link is never followed or deleted, and nothing outside the folder being cleaned is touched. The person still confirms the delete themselves.".into(),
    ));
    // The links (and what each of the others names) and the list itself are bound into the
    // evidence identity: an answer about one list and its links never counts for another.
    evidence.target_fingerprint = blake3::hash(
        format!(
            "{}:link-hold:{}:{}:{}",
            evidence.target_fingerprint,
            asked.key,
            asked.outward.digest(),
            checked.files.digest()
        )
        .as_bytes(),
    )
    .to_hex()
    .to_string();
    Ok((evidence, asked))
}

/// The package or build folders of a link hold's list (the folder being cleaned itself when it
/// is one, otherwise each ticked folder the scan keeps as one item that was listed), each
/// checked now for the fixed names of its tool's manifest and lockfile in the folder that holds
/// it: nothing is opened and nothing is followed, and a name that couldn't be checked is never
/// said to be missing ([`presence_now`]). Also how many files the delete would take (`files`,
/// the list itself), all of them and from each such folder.
fn tool_folder_checks(
    project_root: Option<&std::path::Path>,
    target: &hangar_core::OperationPlanTarget,
    files: &crate::link_hold::ListFiles,
    unlisted: &[crate::DeleteUnlistedFolder],
) -> (Vec<ToolFolderCheck>, u64) {
    let list_files = files.taken.len() as u64;
    let taken_inside = |folder: &std::path::Path| {
        let key = path_key(folder);
        files
            .taken
            .iter()
            .filter(|file| at_or_inside(&path_key(&file.path), &key))
            .count() as u64
    };
    let included: Vec<&crate::DeleteUnlistedFolder> =
        unlisted.iter().filter(|folder| folder.included).collect();
    let Some(root) = project_root else {
        return (Vec::new(), list_files);
    };
    let target_path = std::path::Path::new(&target.path);
    let target_key = path_key(target_path);
    let root_key = path_key(root);
    let check = |folder: &std::path::Path, is_target: bool, files: u64| {
        let tool = ToolFolder::of(&folder.file_name()?.to_string_lossy())?;
        let holder = folder.parent()?;
        // Only a folder of the project is looked in.
        let holder_key = path_key(holder);
        if !at_or_inside(&holder_key, &root_key) {
            return None;
        }
        let found = rebuild_files(tool, |name| presence_now(&holder.join(name)))?;
        Some(ToolFolderCheck {
            tool,
            files: found,
            inside_list: at_or_inside(&holder_key, &target_key),
            is_target,
            list_files: files,
        })
    };
    if target.kind == "directory" {
        if let Some(found) = check(target_path, true, list_files) {
            return (vec![found], list_files);
        }
    }
    let checks = included
        .iter()
        .filter_map(|folder| {
            let path = root.join(&folder.path);
            let is_target = path_key(&path) == target_key;
            check(&path, is_target, taken_inside(&path))
        })
        .collect();
    (checks, list_files)
}

// Test-only: runs once, after a link hold question's other facts were read and before its link
// index is (the moment the index can stop being complete under the findings).
#[cfg(test)]
thread_local! {
    static BEFORE_LINK_INDEX_READ: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
fn before_link_index_read() {
    if let Some(hook) = BEFORE_LINK_INDEX_READ.with(|hook| hook.borrow_mut().take()) {
        hook();
    }
}

/// Code Hangar's own link index for the project (the relations "Files with no known links"
/// reads): whether both of its families are ready, and how many of the project's files outside
/// the folder being cleaned (`target`) link by path into it. The index keeps what it matched as
/// edges; a Markdown link to a file it doesn't hold, such as one inside a folder the scan keeps
/// as one item, stays unmatched with its own text. Only SELECTs run.
fn link_index_facts(
    state: &AppState,
    project_id: i64,
    project_root: &std::path::Path,
    target: &std::path::Path,
    unindexed: &[std::path::PathBuf],
) -> Result<LinkIndexFacts, String> {
    let (complete, links) = state
        .db()?
        .with_recovery_writer(|conn| {
            let changes = conn.total_changes();
            let ready: i64 = conn.query_row(
                "SELECT COUNT(DISTINCT family) FROM relationship_index_state
                 WHERE project_id = ?1 AND schema_version = 2 AND state = 'ready'
                   AND family IN ('markdown', 'workflow')",
                rusqlite::params![project_id],
                |row| row.get(0),
            )?;
            let mut links = Vec::new();
            {
                let mut matched = conn.prepare(
                    "SELECT source.node_id, COALESCE(source_node.path, ''),
                            COALESCE(target_node.path, '')
                     FROM edge e
                     JOIN nav_item source ON source.id = e.source_nav_id
                     JOIN node source_node ON source_node.id = source.node_id
                     JOIN node target_node ON target_node.id = e.target_node_id
                     WHERE source.project_id = ?1",
                )?;
                let rows = matched.query_map(rusqlite::params![project_id], |row| {
                    Ok(IndexLink::Matched {
                        source: row.get(0)?,
                        source_path: row.get(1)?,
                        target_path: row.get(2)?,
                    })
                })?;
                for row in rows {
                    links.push(row?);
                }
                let mut unmatched = conn.prepare(
                    "SELECT source.node_id, COALESCE(source_node.path, ''),
                            COALESCE(source.path, ''), ri.target
                     FROM relationship_issue ri
                     JOIN nav_item source ON source.id = ri.source_nav_id
                     JOIN node source_node ON source_node.id = source.node_id
                     WHERE source.project_id = ?1 AND ri.kind = 'unresolved_markdown_link'",
                )?;
                let rows = unmatched.query_map(rusqlite::params![project_id], |row| {
                    Ok(IndexLink::Unmatched {
                        source: row.get(0)?,
                        source_path: row.get(1)?,
                        source_relative: row.get(2)?,
                        text: row.get(3)?,
                    })
                })?;
                for row in rows {
                    links.push(row?);
                }
            }
            // Only SELECTs ran: this connection changed no row.
            if conn.total_changes() != changes {
                return Err(hangar_db::DbError::Message(
                    "the Second opinion evidence changed the database".into(),
                ));
            }
            Ok((ready == 2, links))
        })
        .map_err(crate::to_message)?;
    Ok(LinkIndexFacts {
        complete,
        files_linking_in: files_linking_in(target, project_root, unindexed, &links),
    })
}

/// The only plan facts a question about a link hold carries: none of them holds a name or a
/// path (see `link_hold_evidence`).
const LINK_HOLD_FACTS: &[&str] = &["inventory", "choice", "contents", "last-changes"];

/// After an answer about a link hold: an advisory Yes is recorded for exactly the links the
/// findings were built from and checked against after the answer (`asked`, never read again
/// here), and any other answer removes a Yes recorded before. It may be shown to the person;
/// mutation code reads the separate local-approval store and never this answer.
fn record_link_hold_answer(
    state: &AppState,
    asked: Option<&LinkHoldAsked>,
    advice: &DecisionAdvice,
) {
    let Some(asked) = asked else {
        return;
    };
    if advice.choice == "yes" {
        state.link_hold_answers.record_yes_from(
            &asked.key,
            &asked.subject,
            &asked.list,
            asked.outward.clone(),
            crate::link_hold::LinkHoldRecordFacts {
                answered_by: advice.answered_by.clone(),
                answered_at: chrono::Utc::now().to_rfc3339(),
                answer_id: advice.evidence_fingerprint.clone(),
                links: asked.links,
            },
        );
    } else {
        state.link_hold_answers.forget(&asked.key);
    }
}

fn plan_evidence(
    state: &AppState,
    plan_job_id: &str,
    choice: Option<hangar_intelligence::EvidenceFact>,
) -> Result<EvidenceBundle, String> {
    plan_evidence_keeping(state, plan_job_id, choice, &[], &Default::default())
        .map(|built| built.evidence)
}

/// A cleanup check's evidence and what its live check found.
struct PlanEvidence {
    evidence: EvidenceBundle,
    /// The preview's own inventory and reference evidence is complete.
    plan_complete: bool,
    /// Every recorded entry of the list had its size and last-changed date checked now, except
    /// the holding links and the links outside the project passed in.
    live_complete: bool,
    /// How many of those links were found now, still links, and kept unfollowed.
    links_kept: u64,
    /// The rebuilt plan's known shared objects and known affected references, for a delete's
    /// own inventory built from its list (`list_facts`).
    shared_objects: u64,
    affected_references: u64,
}

/// [`plan_evidence`]. `held_links` are the links that keep the whole list (link_hold.rs), each
/// with where it pointed: readable, recorded, never followed and never deleted. Such a link,
/// found now still a link where the scan recorded it and still pointing to that same target
/// (read again from its own data, never followed), doesn't make the live check incomplete; nor
/// does one of `outward`, the list's other links that point outside the project, found now
/// still naming exactly what it named and still pointing outside it. Anything else does.
fn plan_evidence_keeping(
    state: &AppState,
    plan_job_id: &str,
    choice: Option<hangar_intelligence::EvidenceFact>,
    held_links: &[(std::path::PathBuf, std::path::PathBuf)],
    outward: &crate::link_hold::OutwardLinks,
) -> Result<PlanEvidence, String> {
    let preview = state
        .plan_jobs
        .status(plan_job_id)
        .ok_or("Code Hangar can't find that cleanup check. Press Check again.")?;
    if preview.state != "completed" {
        return Err("Wait for the cleanup check to finish.".into());
    }
    let plan = preview.plan.ok_or("Run the cleanup check first.")?;
    if plan.plan_stale {
        return Err(
            "Files changed since the cleanup check. Press Check again before you ask for a second opinion."
                .into(),
        );
    }
    let rebuilt =
        crate::operation_plan_build(state, plan.target.node_id, plan.action_label.clone(), None)?;
    if rebuilt.target_fingerprint != plan.target_fingerprint || rebuilt.plan_stale {
        return Err("Files changed since the cleanup check, so nothing was sent. Press Check again, then ask again.".into());
    }
    let rebuilt = crate::review_evidence::plan_for_this_answer(state, rebuilt)?;
    let mut evidence = evidence_from_plan(&rebuilt);
    let inventory = state
        .db()?
        .operation_plan_watch_fingerprints(plan.target.node_id)
        .map_err(crate::to_message)?;
    let live = live_inventory(
        &inventory,
        plan.target.node_id,
        std::path::Path::new(&plan.target.path),
        held_links,
        outward,
    )?;
    evidence.target_fingerprint =
        blake3::hash(format!("{}:{}", evidence.target_fingerprint, live.fingerprint).as_bytes())
            .to_hex()
            .to_string();
    if !live.complete {
        evidence.coverage_complete = false;
        evidence.limitations.push("Some live identities could not be inspected without crossing a local path boundary; inventory facts may be outdated.".into());
        evidence
            .blockers
            .push("Live target verification is incomplete.".into());
    }
    // Facts that help the answer (what the target's name suggests, what's inside it, whether
    // Git ignores it and whether the project can recreate it). Only fixed words and counts.
    // Every place that asks about a cleanup check (the check itself, Delete and Move) gets
    // them, for a folder, a file or a whole project alike.
    let mut extra = Vec::new();
    extra.extend(choice);
    extra.extend(folder_kind_fact(
        &rebuilt.target.kind,
        &rebuilt.target.display_name,
    ));
    // A single file has nothing inside it to count. A folder kept as one item (a dependency
    // or build folder) isn't listed file by file: say that, with its size, not "0 files".
    if rebuilt.target.kind != "file" {
        if live.files.is_empty() && rebuilt.mutation_scope.unlisted_folder_count > 0 {
            extra.push(fact(
                "contents",
                "Code Hangar's scan (metadata only)",
                format!(
                    "It is kept as one item and not listed file by file, as Code Hangar does for dependency, environment and build folders: {} in all.",
                    crate::review_evidence::size_text(rebuilt.recoverable_bytes.owned)
                ),
            ));
        } else {
            extra.push(contents_fact(
                live.files.len() as u64,
                live.folders,
                live.complete,
            ));
            extra.extend(member_facts(&live.files, live.complete, unix_now()));
        }
    }
    // Who uses it: the files that link to it from outside it, by name (untrusted), so a
    // reviewer can see what would break. Problems already inside it (the link check's local
    // rows) get their own fact, worded as the page words them, never "outside it … would
    // break". Both share one budget of 6 names, as the single list did before (22v review).
    if !rebuilt.dangling_after.is_empty()
        && rebuilt.protected_hits.is_empty()
        && rebuilt.sensitive_files.is_empty()
    {
        extra.extend(crate::review_evidence::link_facts(&rebuilt.dangling_after));
    }
    if let Some(root) = state
        .db()?
        .project_path(rebuilt.target.project_id)
        .map_err(crate::to_message)?
    {
        let root = std::path::Path::new(&root);
        if rebuilt.target.kind == "project" {
            // Git ignoring a whole project means nothing, and its own lockfile never
            // recreates it: only say which manifests sit at its root.
            let (present, unchecked) = recreate_files_present(root, root, presence_now);
            extra.push(project_root_manifest_fact(&present, unchecked));
        } else {
            let target = std::path::Path::new(&rebuilt.target.path);
            let gitignore = gitignore_status(
                root,
                target,
                rebuilt.target.kind == "directory",
                read_gitignore,
            );
            if gitignore == crate::review_evidence::GitignoreStatus::Listed {
                // Git keeps none of it, so there's no history to lose there.
                evidence
                    .blockers
                    .retain(|blocker| blocker != "Git evidence requires review.");
            }
            let (recreate, unchecked) = recreate_files_present(root, target, presence_now);
            extra.extend(project_marker_facts(gitignore, &recreate, unchecked));
            // A package or build folder: which tool rebuilds it (its manifest and lockfile next
            // to it), and the file that tool writes inside it when it creates it. Both checked
            // on disk just now, by fixed names only.
            if rebuilt.target.kind == "directory" {
                extra.extend(tool_folder_facts(target));
            }
            // What a careful person reads before deleting it: files that mention it by name,
            // an identical copy, its kinds of files, autosave copies and the build that writes
            // it. Read on this PC; only names and counts are sent.
            extra.extend(crate::deletion_facts::deletion_facts(
                root,
                target,
                rebuilt.target.kind == "directory",
            ));
        }
    }
    evidence.facts.extend(extra);
    Ok(PlanEvidence {
        evidence,
        plan_complete: crate::review_evidence::plan_evidence_complete(&rebuilt),
        live_complete: live.complete,
        links_kept: live.links_kept,
        shared_objects: rebuilt.shared_assets.len() as u64,
        // Only links that would break: problems already inside the checked files are
        // counted in their own fact, never as "affected" (22v review).
        affected_references: crate::review_evidence::would_break_count(&rebuilt.dangling_after)
            as u64,
    })
}

/// A stored check's link rows, split as the page splits them (`isAlreadyBrokenLink`): rows
/// that would break, rows already inside the moved files, and whether every one of those is
/// a missing target. A row saved without a kind (an older check) counts as one that would
/// break, the cautious reading.
fn recovery_link_rows(plan: &serde_json::Value) -> (u64, u64, bool) {
    let (mut would_break, mut local, mut all_missing) = (0u64, 0u64, true);
    for row in plan["danglingAfter"].as_array().into_iter().flatten() {
        let kind = row["dependencyKind"].as_str();
        let cross = row["crossProject"].as_bool().unwrap_or(false);
        if !cross && kind.is_some_and(|kind| kind != "markdown_link" && kind != "workflow") {
            local += 1;
            all_missing &= matches!(
                kind,
                Some("unresolved_markdown_link" | "missing_model_reference")
            );
        } else {
            would_break += 1;
        }
    }
    (would_break, local, all_missing)
}

/// Recovery delete's words for the rows already inside the moved files ("" when none):
/// "links already broken" only when every one is a missing target.
fn recovery_already_there_sentence(count: u64, all_missing: bool) -> String {
    match (count, all_missing) {
        (0, _) => String::new(),
        (1, true) => " It also found 1 link already broken inside them, which deleting them doesn't break.".to_string(),
        (n, true) => format!(" It also found {n} links already broken inside them, which deleting them doesn't break."),
        (1, false) => " It also found 1 link problem already there inside them, which deleting them doesn't break.".to_string(),
        (n, false) => format!(" It also found {n} link problems already there inside them, which deleting them doesn't break."),
    }
}

/// Recovery delete's blocker for those rows, with the same care: "already broken" only when
/// every one is a missing target; otherwise it names the other kinds too, a link that
/// matches more than one file and a file that couldn't be read.
fn recovery_already_there_blocker(all_missing: bool) -> &'static str {
    if all_missing {
        "Links inside these files were already broken when they were moved. Nothing outside them is known to break, but check them before deleting."
    } else {
        "Some links inside these files were already broken, matched more than one file or couldn't be read when they were moved. Nothing outside them is known to break, but check them before deleting."
    }
}

/// The facts about a package or build folder that is the target itself: the rebuild fact (its
/// tool's manifest and lockfile next to it) and the marker file its tool writes inside it.
fn tool_folder_facts(target: &std::path::Path) -> Vec<hangar_intelligence::EvidenceFact> {
    let mut facts = Vec::new();
    let Some(tool) = target
        .file_name()
        .and_then(|name| ToolFolder::of(&name.to_string_lossy()))
    else {
        return facts;
    };
    let Some(holder) = target.parent() else {
        return facts;
    };
    if let Some(files) = rebuild_files(tool, |name| presence_now(&holder.join(name))) {
        facts.extend(rebuild_fact(
            &[ToolFolderCheck {
                tool,
                files,
                inside_list: false,
                is_target: true,
                list_files: 0,
            }],
            0,
        ));
    }
    let (markers, writer): (&[&str], &str) = match tool {
        ToolFolder::PythonEnvironment => (
            &["pyvenv.cfg"],
            "Python writes when it creates an environment",
        ),
        ToolFolder::CargoBuild => (
            &["CACHEDIR.TAG", ".rustc_info.json"],
            "Cargo writes in its build folder",
        ),
        ToolFolder::JavaScriptPackages => (
            &[
                ".package-lock.json",
                ".modules.yaml",
                ".yarn-integrity",
                ".yarn-state.yml",
            ],
            "the package tool writes when it installs packages",
        ),
    };
    let found: Vec<&str> = markers
        .iter()
        .copied()
        .filter(|name| presence_now(&target.join(name)) == Presence::Found)
        .collect();
    facts.push(fact(
        "tool-marker",
        "files inside it, checked just now (fixed names only)",
        if found.is_empty() {
            "It holds none of the files its tool writes inside such a folder when it creates it."
                .to_string()
        } else {
            format!(
                "It holds {}, the file {writer}: the tool created this folder.",
                found.join(" and ")
            )
        },
    ));
    facts
}

/// A .gitignore, read locally without following links or recalling online-only files, only to
/// decide whether it lists the target. `None` means there is none: only a provable "not found";
/// one that couldn't be checked is unreadable.
fn read_gitignore(path: &std::path::Path) -> Option<Result<String, ()>> {
    match presence_now(path) {
        Presence::Absent => None,
        Presence::Unknown => Some(Err(())),
        Presence::Found => {
            Some(hangar_fs::read_local_text_no_recall(path, MAX_GITIGNORE_BYTES).map_err(|_| ()))
        }
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

fn recovery_refusal(error: FinalRemoveFactsError) -> String {
    match error {
        FinalRemoveFactsError::NotFound => {
            "Code Hangar can't find that check any more. Press Check again, then ask again. Nothing was sent."
        }
        FinalRemoveFactsError::Used => {
            "That check was already used to delete files. Press Check again, then ask again. Nothing was sent."
        }
        FinalRemoveFactsError::Expired => {
            "This check is more than 5 minutes old. Press Check again, then ask again. Nothing was sent."
        }
        FinalRemoveFactsError::GroupNotInPreview => {
            "That project isn't part of this check. Press Check again, then ask again. Nothing was sent."
        }
        FinalRemoveFactsError::Database(_) => {
            "Code Hangar couldn't read that check. Press Check again, then ask again. Nothing was sent."
        }
    }
    .into()
}

/// Recovery › Delete permanently, one project at a time. Reads the stored preview and the
/// operation that moved these files; never builds, claims or changes a preview.
fn recovery_evidence(
    state: &AppState,
    preview_id: &str,
    digest: &str,
    group_id: &str,
) -> Result<EvidenceBundle, String> {
    let read = state
        .db()?
        .with_recovery_writer(|conn| {
            let changes = conn.total_changes();
            let facts = hangar_mutation::final_remove_group_facts(
                conn,
                preview_id,
                digest,
                group_id,
                chrono::Utc::now(),
            );
            // Only SELECTs ran: this connection changed no row.
            if conn.total_changes() != changes {
                return Err(hangar_db::DbError::Message(
                    "the Second opinion evidence changed the database".into(),
                ));
            }
            Ok(facts)
        })
        .map_err(crate::to_message)?;
    let facts = read.map_err(recovery_refusal)?;
    const UNKNOWN_ORIGIN: &str = "Code Hangar can't tell which project these files came from, so it can't ask for a second opinion about them. Nothing was sent.";
    let mut origin: Option<(i64, i64)> = None;
    let mut targets = Vec::new();
    let mut protected_or_private = false;
    let mut shared = 0u64;
    let mut references = 0u64;
    // Link rows inside the moved files: broken already (or unreadable/ambiguous), so
    // deleting them doesn't break a link because of them (22v review).
    let mut already_there = 0u64;
    let mut already_all_missing = true;
    for operation in &facts.operations {
        let plan: serde_json::Value =
            serde_json::from_str(&operation.plan_json).map_err(|_| UNKNOWN_ORIGIN)?;
        let target = &plan["target"];
        let ids = (
            target["projectId"].as_i64().ok_or(UNKNOWN_ORIGIN)?,
            target["nodeId"].as_i64().ok_or(UNKNOWN_ORIGIN)?,
        );
        match origin {
            None => origin = Some(ids),
            // One project at a time: a group from two projects is never described as one.
            Some((project, _)) if project != ids.0 => return Err(UNKNOWN_ORIGIN.into()),
            Some(_) => {}
        }
        let count = |key: &str| plan[key].as_array().map_or(0, |list| list.len() as u64);
        let private = count("protectedHits") + count("sensitiveFiles") > 0;
        protected_or_private |= private;
        shared += count("sharedAssets");
        let (would_break, local, local_all_missing) = recovery_link_rows(&plan);
        references += would_break;
        already_there += local;
        already_all_missing &= local_all_missing;
        targets.push((
            target["kind"].as_str().unwrap_or("folder").to_string(),
            (!private)
                .then(|| target["displayName"].as_str().map(bounded_label))
                .flatten(),
            operation.created_at.clone(),
        ));
    }
    let (project_id, node_id) = origin.ok_or(UNKNOWN_ORIGIN)?;
    let source = "the stored check for Delete permanently (Recovery)";
    let mut evidence_facts = vec![
        fact(
            "choice",
            "the delete the person is choosing (Recovery)",
            "These files were moved out of their project into a recovery folder earlier. The person is choosing to delete them permanently: nothing can be restored after that.".into(),
        ),
        fact(
            "inventory",
            source,
            format!(
                "{} in this project's recovery folder ({}): {} can be deleted now, {} need a complete archive first, {} stay.",
                plural(facts.objects, "item", "items"),
                size_words(facts.bytes),
                facts.ready,
                facts.needs_archive,
                facts.blocked
            ),
        ),
        fact(
            "backup",
            source,
            format!(
                "{} of {} were backed up, with every copy checked, before they were moved. Deleting them here never deletes that backup.",
                facts.with_verified_backup, facts.objects
            ),
        ),
    ];
    if !facts.blocked_reasons.is_empty() {
        evidence_facts.push(fact(
            "kept-reasons",
            source,
            format!(
                "Why some stay (reason codes): {}.",
                facts
                    .blocked_reasons
                    .iter()
                    .map(|(code, count)| format!("{} ({count})", bounded_label(code)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
    let now = chrono::Utc::now();
    for (index, (kind, name, moved_at)) in targets.iter().take(8).enumerate() {
        let when = chrono::DateTime::parse_from_rfc3339(moved_at)
            .map(|at| age_words((now - at.with_timezone(&chrono::Utc)).num_seconds().max(0)))
            .unwrap_or("at an unknown time");
        let what = match kind.as_str() {
            "project" => "the whole project",
            "file" => "one file of the project",
            _ => "a folder of the project",
        };
        evidence_facts.push(fact(
            &format!("moved-{index}"),
            "the move that put them in the recovery folder",
            format!("Moved {when}: {what}."),
        ));
        if let Some(name) = name {
            evidence_facts.push(fact(
                &format!("moved-{index}-name"),
                "inventory name (untrusted)",
                name.clone(),
            ));
        }
    }
    evidence_facts.push(fact(
        "relationships",
        "the cleanup check made before the move",
        format!(
            "When they were moved, the check found {} shared with other projects and {} that would be affected.{}",
            plural(shared, "object", "objects"),
            plural(references, "known reference", "known references"),
            recovery_already_there_sentence(already_there, already_all_missing)
        ),
    ));
    let mut blockers = Vec::new();
    if protected_or_private {
        blockers.push("Protected or private files were part of this move.".into());
    }
    if references > 0 {
        blockers.push("Removing these files would affect known references.".into());
    } else if already_there > 0 {
        // The same rows as before still block, worded truly: nothing outside breaks, but
        // they are a reason to look first (22v review; same gating as before).
        blockers.push(recovery_already_there_blocker(already_all_missing).into());
    }
    Ok(EvidenceBundle {
        schema: hangar_intelligence::SCHEMA.into(),
        project_id,
        target_node_id: node_id,
        target_fingerprint: blake3::hash(format!("recovery:{digest}:{group_id}").as_bytes())
            .to_hex()
            .to_string(),
        facts: evidence_facts,
        limitations: vec![
            "Only counts, sizes and the names of what was moved (never a private or protected one) were supplied, from the stored check. The files in the recovery folder weren't opened.".into(),
            SCOPE_LIMITATION.into(),
        ],
        blockers,
        coverage_complete: facts.operations.len() == targets.len() && targets.len() <= 8,
        plan_eligible: false,
    })
}

fn size_words(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} bytes")
    } else {
        format!("about {value:.1} {}", UNITS[unit])
    }
}

/// The AI apps Code Hangar can remove a project from, by the names people know them by.
fn app_label(app: &str) -> Option<&'static str> {
    match app.to_ascii_lowercase().as_str() {
        "antigravity" => Some("Antigravity"),
        "cursor" => Some("Cursor"),
        "codex" | "chatgpt" => Some("ChatGPT / Codex"),
        "claude" | "claude_code" => Some("Claude Code"),
        "hermes" => Some("Hermes"),
        "opencode" => Some("OpenCode"),
        _ => None,
    }
}

/// Remove… › Remove from AI apps. Only fixed app names, yes/no facts and counts: the project's
/// name and folder are never sent.
fn app_list_evidence(
    state: &AppState,
    project_id: i64,
    from_hangar: bool,
) -> Result<EvidenceBundle, String> {
    let project = crate::projects_list_lite_current(state)?
        .into_iter()
        .find(|project| project.id == project_id)
        .ok_or("Code Hangar can't find that project any more. Nothing was sent.")?;
    let mut apps = Vec::new();
    for app in project.app.iter().chain(project.apps.iter()) {
        if let Some(label) = app_label(app) {
            if !apps.contains(&label) {
                apps.push(label);
            }
        }
    }
    let source = "Code Hangar's project list";
    let folder_present =
        hangar_fs::local_metadata_directory_exists(std::path::Path::new(&project.path));
    let facts = vec![
        fact(
            "choice",
            "the action the person is choosing (Remove…)",
            "Remove this project from the AI apps' project lists. Only those lists change: the project's files and its conversations stay. Code Hangar keeps a copy of each list it changes, so the project can be put back.".into(),
        ),
        fact(
            "apps",
            source,
            if apps.is_empty() {
                "No AI app that Code Hangar can change lists this project.".into()
            } else {
                format!("AI apps that list this project: {}.", apps.join(", "))
            },
        ),
        fact(
            "recent-use",
            source,
            if project.is_current {
                "It was used in one of these AI apps recently.".into()
            } else {
                "Code Hangar saw no recent use of it in these AI apps.".into()
            },
        ),
        fact(
            "folder",
            source,
            if folder_present {
                "The project folder is still on this PC.".into()
            } else {
                "The project folder wasn't found on this PC.".into()
            },
        ),
        fact(
            "docs",
            source,
            format!(
                "It has {} (such as a README or instructions for AI agents).",
                plural(project.context_count.max(0) as u64, "project doc", "project docs")
            ),
        ),
        fact(
            "code-hangar-list",
            "the choices in Remove…",
            if from_hangar {
                "The person also chose to remove it from Code Hangar's own list.".into()
            } else {
                "It stays in Code Hangar's own list.".into()
            },
        ),
    ];
    let fingerprint = blake3::hash(&serde_json::to_vec(&facts).map_err(crate::to_message)?)
        .to_hex()
        .to_string();
    let mut blockers = Vec::new();
    if project.is_current {
        blockers.push("The project was used in an AI app recently.".into());
    }
    Ok(EvidenceBundle {
        schema: hangar_intelligence::SCHEMA.into(),
        project_id,
        target_node_id: project_id,
        target_fingerprint: format!("app-lists:{fingerprint}"),
        facts,
        limitations: vec!["Recent use is only what the AI apps record where Code Hangar can read it; an app may have been used without leaving that record.".into()],
        blockers,
        coverage_complete: !apps.is_empty(),
        plan_eligible: false,
    })
}

/// What the live check over the target's files found.
struct LiveInventory {
    fingerprint: String,
    complete: bool,
    /// The target's files (never the target itself), for the facts about what's inside.
    files: Vec<MemberFile>,
    /// How many folders are inside the target (never the target itself).
    folders: u64,
    /// How many holding links and links outside the project were found now, still links, and
    /// left out of `complete`.
    links_kept: u64,
}

/// Where a holding link points now, read from its own reparse data without following it, the
/// same way the link hold read it (link_hold.rs). `None` when it no longer points to the
/// reviewed folder or above, or can't be read.
fn held_link_target_now(
    target_root: &std::path::Path,
    link: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let kept = [hangar_mutation::ReviewDeleteKept {
        path: link.to_path_buf(),
        relative: String::new(),
        reason: hangar_mutation::KeptReason::Link,
    }];
    hangar_mutation::LinkTargetKeeps::read(target_root, &kept)
        .whole_list_links()
        .first()
        .map(|held| held.target.clone())
}

#[cfg(test)]
fn live_inventory_fingerprint(
    inventory: &[hangar_db::NodeWatchFingerprint],
) -> Result<(String, bool), String> {
    let live = live_inventory(
        inventory,
        0,
        std::path::Path::new(""),
        &[],
        &Default::default(),
    )?;
    Ok((live.fingerprint, live.complete))
}

fn live_inventory(
    inventory: &[hangar_db::NodeWatchFingerprint],
    target_node_id: i64,
    target_root: &std::path::Path,
    held_links: &[(std::path::PathBuf, std::path::PathBuf)],
    outward: &crate::link_hold::OutwardLinks,
) -> Result<LiveInventory, String> {
    let mut hash = blake3::Hasher::new();
    let mut complete = true;
    let mut links_kept = 0u64;
    let mut files = Vec::new();
    let mut folders = 0u64;
    for entry in inventory {
        hash.update(&entry.node_id.to_le_bytes());
        let path = std::path::Path::new(&entry.path);
        if !hangar_fs::local_metadata_probe_allowed(path)
            || hangar_fs::validate_local_content_ancestors(path).is_err()
        {
            hash.update(b"unverified-local-boundary");
            complete = false;
            continue;
        }
        let identity = hangar_fs::inspect_path_identity(path);
        if identity.inaccessible || identity.is_reparse || identity.is_symlink {
            hash.update(&serde_json::to_vec(&identity).map_err(crate::to_message)?);
            // A link that keeps the whole list, still a readable link where the scan recorded
            // it and still pointing where it did when the findings were built (read again from
            // its own data, never followed): kept, so there is nothing behind it to verify here.
            // So is one of the list's other links that point outside the project, still naming
            // exactly what it named and still pointing outside it. Any other link, one of those
            // that changed, or anything that can't be read, leaves the check incomplete.
            if !identity.inaccessible
                && entry.node_id != target_node_id
                && (held_links.iter().any(|(held, target)| {
                    held.as_path() == path
                        && held_link_target_now(target_root, path).as_deref()
                            == Some(target.as_path())
                }) || outward.still_outward(path))
            {
                links_kept += 1;
            } else {
                complete = false;
            }
            continue;
        }
        let metadata = std::fs::symlink_metadata(path)
            .map_err(|_| "Files changed since the cleanup check, so nothing was sent. Re-scan the project and press Check again, then ask again.")?;
        if (metadata.is_file() && entry.stored_size != Some(metadata.len()))
            || entry
                .stored_mtime
                .as_ref()
                .is_some_and(|mtime| Some(mtime) != identity.modified_at.as_ref())
        {
            return Err("Files changed since the last scan, so nothing was sent. Re-scan the project and press Check again, then ask again.".into());
        }
        hash.update(&serde_json::to_vec(&identity).map_err(crate::to_message)?);
        // Preserve sub-second changes even where the persisted inventory time is
        // rounded to seconds. No file bodies are read for this metadata binding.
        let modified = metadata
            .modified()
            .map_err(|_| "Live modification time is unavailable.")?;
        let since_epoch = modified
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "Live modification time is invalid.")?;
        hash.update(&since_epoch.as_nanos().to_le_bytes());
        if metadata.is_file() && entry.node_id != target_node_id {
            files.push(MemberFile {
                name: entry.display_name.clone(),
                modified_unix: i64::try_from(since_epoch.as_secs()).ok(),
            });
        } else if metadata.is_dir() && entry.node_id != target_node_id {
            folders += 1;
        }
    }
    Ok(LiveInventory {
        fingerprint: hash.finalize().to_hex().to_string(),
        complete,
        files,
        folders,
        links_kept,
    })
}
/// The General AI (Explain with AI) provider, resolved only when General AI is asked. Its own
/// settings, key and loopback rules apply unchanged; nothing is inherited the other way.
fn explain_ai_provider(
    state: &AppState,
    entry: &AskedEntry,
) -> Result<Option<hangar_ai::ProviderConfig>, String> {
    if *entry != AskedEntry::General {
        return Ok(None);
    }
    crate::resolve_ai_provider_with_model(state, "")
        .map(Some)
        .map_err(|error| {
            format!("Second opinion uses the AI you set up for Explain with AI. {error} Nothing was sent.")
        })
}
/// The exact request for one ask about a cleanup check (see `decision_provider_preview_in`).
pub fn decision_provider_preview(
    state: &AppState,
    plan_job_id: String,
    ask: Option<String>,
) -> Result<DecisionDisclosure, String> {
    decision_provider_preview_in(state, &DecisionContext::CleanupCheck { plan_job_id }, ask)
}
/// The exact request for one ask from one place. `ask` is the entry picked for this ask (`jev`
/// or `general`); `None` asks the saved default. Off, or an entry that isn't set up, is
/// refused: nothing is ever prepared for the other entry instead.
pub fn decision_provider_preview_in(
    state: &AppState,
    context: &DecisionContext,
    ask: Option<String>,
) -> Result<DecisionDisclosure, String> {
    let config = decision_provider_get(state)?;
    let entry = hangar_ai::decision::asked_entry(&config, ask.as_deref())?;
    let ai = explain_ai_provider(state, &entry)?;
    hangar_ai::decision::preview_for(
        &entry,
        ai.as_ref(),
        &evidence(state, context)?,
        context.question(),
    )
}
pub fn decision_provider_send(
    state: &AppState,
    plan_job_id: String,
    approved: DecisionDisclosure,
) -> Result<DecisionAdvice, String> {
    decision_provider_send_in(
        state,
        &DecisionContext::CleanupCheck { plan_job_id },
        approved,
    )
}
pub fn decision_provider_send_in(
    state: &AppState,
    context: &DecisionContext,
    approved: DecisionDisclosure,
) -> Result<DecisionAdvice, String> {
    decision_provider_send_as(state, context, approved, None)
}
/// [`decision_provider_send_in`] for one send the webview named `send_id`, so a Stop pressed
/// before this send was registered still reaches it (see [`decision_provider_cancel_send`]).
pub fn decision_provider_send_as(
    state: &AppState,
    context: &DecisionContext,
    approved: DecisionDisclosure,
    send_id: Option<&str>,
) -> Result<DecisionAdvice, String> {
    let question = context.question();
    send_with_id_in(
        state,
        context,
        approved,
        send_id,
        |entry, ai, evidence, approved, stop| {
            hangar_ai::decision::send_stoppable_for(entry, ai, evidence, question, approved, stop)
        },
    )
}

/// The injected transport: the entry, the General AI provider, the evidence, the approved
/// request and the Stop.
type Transport<'a> = dyn FnOnce(
        &AskedEntry,
        Option<&hangar_ai::ProviderConfig>,
        &EvidenceBundle,
        &DecisionDisclosure,
        &SendStop,
    ) -> Result<DecisionAdvice, String>
    + 'a;

// Injection is private to this module; IPC always uses the real transport.
#[cfg(test)]
fn send_with(
    state: &AppState,
    plan_job_id: String,
    approved: DecisionDisclosure,
    send: impl FnOnce(
        &AskedEntry,
        Option<&hangar_ai::ProviderConfig>,
        &EvidenceBundle,
        &DecisionDisclosure,
        &SendStop,
    ) -> Result<DecisionAdvice, String>,
) -> Result<DecisionAdvice, String> {
    send_with_in(
        state,
        &DecisionContext::CleanupCheck { plan_job_id },
        approved,
        send,
    )
}
#[cfg(test)]
fn send_with_in(
    state: &AppState,
    context: &DecisionContext,
    approved: DecisionDisclosure,
    send: impl FnOnce(
        &AskedEntry,
        Option<&hangar_ai::ProviderConfig>,
        &EvidenceBundle,
        &DecisionDisclosure,
        &SendStop,
    ) -> Result<DecisionAdvice, String>,
) -> Result<DecisionAdvice, String> {
    send_with_id_in(state, context, approved, None, send)
}
fn send_with_id_in(
    state: &AppState,
    context: &DecisionContext,
    approved: DecisionDisclosure,
    send_id: Option<&str>,
    send: impl FnOnce(
        &AskedEntry,
        Option<&hangar_ai::ProviderConfig>,
        &EvidenceBundle,
        &DecisionDisclosure,
        &SendStop,
    ) -> Result<DecisionAdvice, String>,
) -> Result<DecisionAdvice, String> {
    // Registered first, so a Stop pressed while the findings are rebuilt still counts.
    let registered = RegisteredSend::with_id(state, &context.stop_key(), send_id);
    send_registered_in(state, context, approved, Box::new(send), &registered.stop)
}
/// Audit status of a stop that provably came before anything was sent.
const STOPPED_BEFORE_SENDING: &str = "stopped_before_sending";
/// Audit status of a finished send. Only the transport's own "nothing was sent" stop is
/// `stopped_before_sending`; a stop after the request may have left is `cancelled`, so an
/// `approved` then `cancelled` pair never reads as "nothing left this PC".
fn send_status(response: &Result<DecisionAdvice, String>, stopped: bool) -> &'static str {
    match (response, stopped) {
        (Ok(_), _) => "received_advice",
        (Err(error), true) if error == hangar_ai::decision::STOPPED_NOTHING_SENT => {
            STOPPED_BEFORE_SENDING
        }
        (Err(_), true) => "cancelled",
        (Err(_), false) => "failed",
    }
}
#[cfg(test)]
fn send_registered(
    state: &AppState,
    plan_job_id: String,
    approved: DecisionDisclosure,
    send: impl FnOnce(
        &AskedEntry,
        Option<&hangar_ai::ProviderConfig>,
        &EvidenceBundle,
        &DecisionDisclosure,
        &SendStop,
    ) -> Result<DecisionAdvice, String>,
    stop: &SendStop,
) -> Result<DecisionAdvice, String> {
    send_registered_in(
        state,
        &DecisionContext::CleanupCheck { plan_job_id },
        approved,
        Box::new(send),
        stop,
    )
}
/// What an evidence failure after the wait means: the answer is ignored.
fn changed_while_waiting(context: &DecisionContext) -> String {
    match context {
        DecisionContext::RecoveryDelete { .. } => "This check was used, changed or became more than 5 minutes old while waiting for the answer, so Code Hangar ignored the answer. Press Check again, then ask again.",
        DecisionContext::AppListRemoval { .. } => "The project changed while waiting for the answer, so Code Hangar ignored the answer. Ask again.",
        _ => "The findings changed while waiting for the answer, so Code Hangar ignored the answer. Press Check again, then ask again.",
    }
    .into()
}
// Test-only: runs once, after the answer was checked against the findings and before it is
// recorded (the moment a link could change under a recorded advisory answer).
#[cfg(test)]
thread_local! {
    static AFTER_ANSWER_CHECKED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
fn after_answer_checked() {
    if let Some(hook) = AFTER_ANSWER_CHECKED.with(|hook| hook.borrow_mut().take()) {
        hook();
    }
}
fn send_registered_in(
    state: &AppState,
    context: &DecisionContext,
    approved: DecisionDisclosure,
    send: Box<Transport<'_>>,
    stop: &SendStop,
) -> Result<DecisionAdvice, String> {
    const CHANGED: &str = "The request changed since you saw it, so nothing was sent. Look at the request again, then send.";
    let config = decision_provider_get(state)?;
    let ai_settings = state
        .db()?
        .ai_provider_config()
        .map_err(crate::to_message)?;
    // The request is rebuilt for the entry the person approved (the default or the entry picked
    // for this ask), from its settings as saved now, and for this place's question.
    let asked = hangar_ai::decision::entry_of_source(&approved.source).ok_or(CHANGED)?;
    let entry = hangar_ai::decision::asked_entry(&config, Some(asked))?;
    let ai = explain_ai_provider(state, &entry)?;
    let (evidence, asked) = evidence_asked(state, context)?;
    // Audit only destination source and evidence identity, never names or snippets.
    let exact =
        hangar_ai::decision::preview_for(&entry, ai.as_ref(), &evidence, context.question())?;
    if exact != approved {
        return Err(CHANGED.into());
    }
    let detail = format!("{}:{}", entry.source(), evidence.fingerprint());
    state
        .db()?
        .automation_log(None, "decision_provider", "approved", &detail)
        .map_err(crate::to_message)?;
    // The last moment a Stop keeps everything on this PC.
    if stop.is_stopped() {
        state
            .db()?
            .automation_log(None, "decision_provider", STOPPED_BEFORE_SENDING, &detail)
            .map_err(crate::to_message)?;
        return Err(hangar_ai::decision::STOPPED_NOTHING_SENT.into());
    }
    let response = send(&entry, ai.as_ref(), &evidence, &approved, stop);
    state
        .db()?
        .automation_log(
            None,
            "decision_provider",
            send_status(&response, stop.is_stopped()),
            &detail,
        )
        .map_err(crate::to_message)?;
    let response = response?;
    if stop.is_stopped() {
        return Err(
            "Stopped. The request had already been sent, so Code Hangar ignored the answer.".into(),
        );
    }
    // The same place is checked again: a Recovery check that was used or expired meanwhile,
    // or findings that changed, void the answer.
    // For a link hold, the links read now must be the ones the findings were built from: the
    // answer is recorded under exactly those (checked here), never read again after this.
    let (now, asked_now) =
        evidence_asked(state, context).map_err(|_| changed_while_waiting(context))?;
    if now.fingerprint() != evidence.fingerprint() || asked_now != asked {
        return Err(changed_while_waiting(context));
    }
    // Only the entry that answered is compared: a new default or a change to the other entry
    // keeps the answer.
    if hangar_ai::decision::current_entry(&decision_provider_get(state)?, entry.entry()).as_ref()
        != Some(&entry)
    {
        return Err(match entry {
            AskedEntry::General => "The Second opinion settings changed while waiting for the answer (General AI is no longer offered), so Code Hangar ignored the answer. Ask again.",
            _ => "The Second opinion settings changed while waiting for the answer (where Jev runs is different now), so Code Hangar ignored the answer. Ask again.",
        }
        .into());
    }
    if entry == AskedEntry::General
        && state
            .db()?
            .ai_provider_config()
            .map_err(crate::to_message)?
            != ai_settings
    {
        return Err("The Explain with AI settings changed while waiting for the answer, so Code Hangar ignored the answer. Ask again.".into());
    }
    #[cfg(test)]
    after_answer_checked();
    record_link_hold_answer(state, asked_now.as_ref(), &response);
    Ok(response)
}
/// `slot` is `jev` (Jev at TypeSafe, the default), `jev_openrouter` (Jev at OpenRouter, kept
/// for https://openrouter.ai only) or `jev_compatible` (Jev at another address, bound to the
/// origin of `address` and only ever sent there).
#[derive(Clone, Debug, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DecisionProviderKeySetFacts {
    pub slot: String,
    pub label: String,
    pub destination_origin: Option<String>,
    pub previous_fingerprint: Option<String>,
    pub new_key_fingerprint: String,
}

fn decision_key_slot_parts(slot: KeySlot) -> (&'static str, &'static str) {
    match slot {
        KeySlot::Jev => ("jev", "Jev at TypeSafe"),
        KeySlot::JevOpenRouter => ("jev_openrouter", "Jev at OpenRouter"),
        KeySlot::JevCompatible => ("jev_compatible", "Jev at another address"),
    }
}

pub fn decision_provider_key_set_facts(
    key: &str,
    slot: Option<&str>,
    address: Option<&str>,
) -> Result<DecisionProviderKeySetFacts, String> {
    let slot = KeySlot::from_tag(slot)?;
    let destination_origin = hangar_ai::decision::key_check(slot, key, address)?;
    let (tag, label) = decision_key_slot_parts(slot);
    let mut digest = blake3::Hasher::new();
    digest.update(b"code-hangar-decision-key-set-v1\0");
    digest.update(tag.as_bytes());
    if let Some(origin) = destination_origin.as_deref() {
        digest.update(origin.as_bytes());
    }
    digest.update(key.trim().as_bytes());
    Ok(DecisionProviderKeySetFacts {
        slot: tag.to_string(),
        label: label.to_string(),
        destination_origin,
        previous_fingerprint: hangar_ai::decision::key_fingerprint(slot),
        new_key_fingerprint: digest.finalize().to_hex().to_string(),
    })
}

pub fn decision_provider_key_set(
    key: String,
    slot: Option<String>,
    address: Option<String>,
) -> Result<(), String> {
    hangar_ai::decision::key_set(
        KeySlot::from_tag(slot.as_deref())?,
        &key,
        address.as_deref(),
    )
}
pub fn decision_provider_key_set_exact(
    key: String,
    slot: Option<String>,
    address: Option<String>,
    expected_previous: Option<String>,
) -> Result<(), String> {
    hangar_ai::decision::key_set_exact(
        KeySlot::from_tag(slot.as_deref())?,
        &key,
        address.as_deref(),
        expected_previous,
    )
}
pub fn decision_provider_key_clear(slot: Option<String>) -> Result<(), String> {
    hangar_ai::decision::key_clear(KeySlot::from_tag(slot.as_deref())?)
}
pub fn decision_provider_key_fingerprint(slot: Option<String>) -> Result<Option<String>, String> {
    Ok(hangar_ai::decision::key_fingerprint(KeySlot::from_tag(
        slot.as_deref(),
    )?))
}
pub fn decision_provider_key_clear_exact(
    slot: Option<String>,
    expected: &str,
) -> Result<(), String> {
    hangar_ai::decision::key_clear_exact(KeySlot::from_tag(slot.as_deref())?, expected)
}
pub fn decision_provider_key_status(slot: Option<String>, address: Option<String>) -> bool {
    KeySlot::from_tag(slot.as_deref())
        .map(|slot| hangar_ai::decision::key_status(slot, address.as_deref()))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn jev_at(runs_at: &str, address: &str, model: &str) -> Option<JevEntryConfig> {
        Some(JevEntryConfig {
            runs_at: runs_at.into(),
            address: address.into(),
            model: model.into(),
        })
    }
    fn second_opinion(source: &str, jev: Option<JevEntryConfig>) -> SecondOpinionConfig {
        SecondOpinionConfig {
            source: source.into(),
            jev,
        }
    }
    fn jev_typesafe() -> SecondOpinionConfig {
        second_opinion("jev", jev_at("typesafe", "", ""))
    }
    #[test]
    fn approved_plan_transport_failure_is_audited_without_advice_or_config_change() {
        let state = AppState::memory().unwrap();
        let config = jev_typesafe();
        decision_provider_set(&state, config.clone()).unwrap();
        let general = state.db().unwrap().ai_provider_config().unwrap();
        let plan = crate::operation_plan_build(&state, 1, "review".into(), None).unwrap();
        let report = crate::risk_report_build(&state, plan.clone(), None).unwrap();
        let (id, _) = state.plan_jobs.create_running(1, "review".into());
        state.plan_jobs.complete(&id, plan, report);
        let approved = decision_provider_preview(&state, id.clone(), None).unwrap();
        let mut calls = 0;
        let error = send_with(&state, id, approved, |actual, _, _, _, _| {
            calls += 1;
            assert_eq!(actual, &AskedEntry::JevTypeSafe);
            Err("Synthetic transport failure".into())
        })
        .unwrap_err();
        assert_eq!(calls, 1);
        assert_eq!(error, "Synthetic transport failure");
        let activity = state.db().unwrap().automation_activity(10).unwrap();
        let statuses: Vec<_> = activity
            .iter()
            .filter(|entry| entry.method == "decision_provider")
            .map(|entry| entry.status.as_str())
            .collect();
        assert_eq!(statuses, vec!["failed", "approved"]);
        assert_eq!(decision_provider_get(&state).unwrap(), config);
        assert_eq!(
            serde_json::to_value(state.db().unwrap().ai_provider_config().unwrap()).unwrap(),
            serde_json::to_value(general).unwrap()
        );
    }
    #[test]
    fn live_metadata_binds_subsecond_edits_and_rejects_stale_inventory_size() {
        let root = std::env::temp_dir().join(format!(
            "hangar-jev-freshness-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("README.md");
        std::fs::write(&path, b"one").unwrap();
        let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(base))
            .unwrap();
        let entry = hangar_db::NodeWatchFingerprint {
            node_id: 1,
            project_id: Some(1),
            path: path.to_string_lossy().into_owned(),
            display_name: "README.md".into(),
            is_markdown: true,
            is_context: false,
            stored_mtime: hangar_fs::inspect_path_identity(&path).modified_at,
            stored_size: Some(3),
        };
        let (first, complete) = live_inventory_fingerprint(std::slice::from_ref(&entry)).unwrap();
        assert!(complete);
        std::fs::write(&path, b"two").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new().set_modified(base + std::time::Duration::from_millis(10)),
            )
            .unwrap();
        let (second, _) = live_inventory_fingerprint(std::slice::from_ref(&entry)).unwrap();
        assert_ne!(
            first, second,
            "same-size, same-second edit must change advice identity"
        );
        std::fs::write(&path, b"longer").unwrap();
        assert!(live_inventory_fingerprint(&[entry])
            .unwrap_err()
            .contains("nothing was sent"));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn settings_default_off_and_general_settings_do_not_enable_jev() {
        let state = AppState::memory().unwrap();
        assert_eq!(
            decision_provider_get(&state).unwrap(),
            SecondOpinionConfig::default()
        );
        assert_eq!(decision_provider_get(&state).unwrap().source, "off");
        for refused in [
            second_opinion("local", None),
            second_opinion("explain_ai", None),
            second_opinion("jev", None),
            second_opinion("jev", jev_at("typesafe", "http://127.0.0.1:8000", "")),
        ] {
            assert!(
                decision_provider_set(&state, refused.clone()).is_err(),
                "{refused:?}"
            );
        }
        assert_eq!(decision_provider_get(&state).unwrap().source, "off");
        decision_provider_set(&state, jev_typesafe()).unwrap();
        assert_eq!(decision_provider_get(&state).unwrap(), jev_typesafe());
        assert_eq!(
            state.db().unwrap().ai_provider_config().unwrap().mode,
            "off"
        );
    }
    #[test]
    fn completed_host_plan_can_be_previewed_and_forged_identity_is_refused() {
        let state = AppState::memory().unwrap();
        decision_provider_set(&state, jev_typesafe()).unwrap();
        let plan = crate::operation_plan_build(&state, 1, "review".into(), None).unwrap();
        let report = crate::risk_report_build(&state, plan.clone(), None).unwrap();
        let (id, _) = state.plan_jobs.create_running(1, "review".into());
        state.plan_jobs.complete(&id, plan.clone(), report.clone());
        let preview = decision_provider_preview(&state, id.clone(), None).unwrap();
        assert_eq!(preview.url, hangar_ai::decision::ENDPOINT);
        assert!(preview.request_body.contains("needs_user_review"));
        assert!(preview.request_body.contains("limitations"));
        let mut changed = plan;
        changed.target_fingerprint = "not-the-current-target".into();
        let (bad, _) = state.plan_jobs.create_running(1, "review".into());
        state.plan_jobs.complete(&bad, changed, report);
        assert!(decision_provider_preview(&state, bad, None)
            .unwrap_err()
            .contains("nothing was sent"));
    }
    fn completed_plan(state: &AppState) -> String {
        let plan = crate::operation_plan_build(state, 1, "review".into(), None).unwrap();
        let report = crate::risk_report_build(state, plan.clone(), None).unwrap();
        let (id, _) = state.plan_jobs.create_running(1, "review".into());
        state.plan_jobs.complete(&id, plan, report);
        id
    }
    fn explain_ai() -> SecondOpinionConfig {
        second_opinion("general", None)
    }
    #[test]
    fn compatible_service_settings_are_checked_and_trimmed_before_saving() {
        let state = AppState::memory().unwrap();
        for address in [
            "http://evil.com",
            "http://evil.com\\@127.0.0.1",
            "https://user@jev.example.com",
            "",
        ] {
            assert!(
                decision_provider_set(
                    &state,
                    second_opinion("jev", jev_at("address", address, ""))
                )
                .is_err(),
                "{address}"
            );
        }
        assert_eq!(decision_provider_get(&state).unwrap().source, "off");
        decision_provider_set(
            &state,
            second_opinion(
                " jev ",
                jev_at(" address ", " http://localhost:8000 ", " openjev-0.3 "),
            ),
        )
        .unwrap();
        assert_eq!(
            decision_provider_get(&state).unwrap(),
            second_opinion(
                "jev",
                jev_at("address", "http://localhost:8000", "openjev-0.3")
            )
        );
        let id = completed_plan(&state);
        let preview = decision_provider_preview(&state, id, None).unwrap();
        assert_eq!(preview.url, "http://127.0.0.1:8000/v1/systemone");
        assert_eq!(preview.answered_by, "Jev-compatible (127.0.0.1:8000)");
        assert!(preview.request_body.contains("openjev-0.3"));
        // An unknown key slot is refused and reports no saved key.
        assert!(decision_provider_key_set("k".into(), Some("explain_ai".into()), None).is_err());
        assert!(!decision_provider_key_status(
            Some("other".into()),
            Some("https://x".into())
        ));
    }
    #[test]
    fn explain_ai_source_follows_explain_with_ai_and_ignores_answers_after_it_changes() {
        let state = AppState::memory().unwrap();
        decision_provider_set(&state, explain_ai()).unwrap();
        let id = completed_plan(&state);
        let off = decision_provider_preview(&state, id.clone(), None).unwrap_err();
        assert!(off.contains("Second opinion uses the AI you set up for Explain with AI"));
        assert!(off.contains("isn't set up yet"));
        assert!(off.ends_with("Nothing was sent."));
        crate::ai_provider_set(
            &state,
            "local",
            "http://127.0.0.1:9/v1",
            "tiny",
            "chat_completions",
        )
        .unwrap();
        let approved = decision_provider_preview(&state, id.clone(), None).unwrap();
        assert_eq!(approved.url, "http://127.0.0.1:9/v1/chat/completions");
        assert_eq!(approved.source, "explain_ai");
        assert_eq!(approved.destination, "this_pc");
        let mut calls = 0;
        let error = send_with(
            &state,
            id.clone(),
            approved.clone(),
            |config, ai, _, _, _| {
                calls += 1;
                assert_eq!(*config, AskedEntry::General);
                assert_eq!(ai.unwrap().model, "tiny");
                // The person changes Explain with AI while the answer is on its way.
                crate::ai_provider_set(
                    &state,
                    "local",
                    "http://127.0.0.1:9/v1",
                    "other",
                    "chat_completions",
                )
                .unwrap();
                Ok(DecisionAdvice {
                    source: "explain_ai".into(),
                    answered_by: "General AI (127.0.0.1:9)".into(),
                    model: "tiny".into(),
                    choice: "yes".into(),
                    probabilities: Default::default(),
                    confidence: None,
                    reason: Some("Synthetic".into()),
                    evidence_fingerprint: String::new(),
                    next_action: "inspect".into(),
                    limitations: vec![],
                    blockers: vec![],
                })
            },
        )
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(
            error.contains("The Explain with AI settings changed"),
            "{error}"
        );
        // A changed Explain with AI model is a different request: nothing is sent.
        let refused = send_with(&state, id, approved, |_, _, _, _, _| {
            panic!("a changed request must never be sent")
        })
        .unwrap_err();
        assert!(refused.contains("changed since you saw it"));
        let activity = state.db().unwrap().automation_activity(10).unwrap();
        let statuses: Vec<_> = activity
            .iter()
            .filter(|entry| entry.method == "decision_provider")
            .map(|entry| entry.status.as_str())
            .collect();
        assert_eq!(statuses, vec!["received_advice", "approved"]);
    }
    /// Product contract: Second opinion's "General AI" is whichever General AI option is
    /// active; a one-click switch changes where it goes (with that option's own saved details),
    /// and an answer that arrives after a switch is ignored.
    #[test]
    fn general_ai_second_opinion_uses_the_active_option_and_follows_a_switch() {
        hangar_ai::vault::fake_vault_reset();
        let state = AppState::memory().unwrap();
        decision_provider_set(&state, explain_ai()).unwrap();
        crate::ai_provider_set(
            &state,
            "api",
            "https://api.openai.com/v1",
            "online-model",
            "chat_completions",
        )
        .unwrap();
        crate::ai_provider_set(
            &state,
            "local",
            "http://127.0.0.1:9/v1",
            "tiny",
            "chat_completions",
        )
        .unwrap();
        let id = completed_plan(&state);
        let on_this_pc = decision_provider_preview(&state, id.clone(), None).unwrap();
        assert_eq!(on_this_pc.url, "http://127.0.0.1:9/v1/chat/completions");
        assert_eq!(on_this_pc.destination, "this_pc");
        // One click to the online service: its own address and model, nothing typed.
        crate::ai_general_option_use(&state, "api").unwrap();
        let online = decision_provider_preview(&state, id.clone(), None).unwrap();
        assert_eq!(online.url, "https://api.openai.com/v1/chat/completions");
        assert!(
            online.request_body.contains("online-model"),
            "{}",
            online.request_body
        );
        assert_ne!(online, on_this_pc);
        // An approval shown for the server on this PC is never sent to the online service.
        let refused = send_with(&state, id.clone(), on_this_pc, |_, _, _, _, _| {
            panic!("an approval for another option must never be sent")
        })
        .unwrap_err();
        assert!(refused.contains("changed since you saw it"), "{refused}");
        // A switch while the answer is on its way: the answer is ignored.
        let mut calls = 0;
        let error = send_with(&state, id, online, |config, ai, _, _, _| {
            calls += 1;
            assert_eq!(*config, AskedEntry::General);
            let ai = ai.unwrap();
            assert!(!ai.local);
            assert_eq!(ai.base_url, "https://api.openai.com/v1");
            assert_eq!(ai.model, "online-model");
            crate::ai_general_option_use(&state, "local").unwrap();
            Ok(DecisionAdvice {
                source: "explain_ai".into(),
                answered_by: "General AI (api.openai.com)".into(),
                model: "online-model".into(),
                choice: "yes".into(),
                probabilities: Default::default(),
                confidence: None,
                reason: Some("Synthetic".into()),
                evidence_fingerprint: String::new(),
                next_action: "inspect".into(),
                limitations: vec![],
                blockers: vec![],
            })
        })
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(
            error.contains("The Explain with AI settings changed"),
            "{error}"
        );
        hangar_ai::vault::fake_vault_reset();
    }
    #[test]
    fn old_jev_settings_keep_working_after_the_upgrade() {
        let state = AppState::memory().unwrap();
        state
            .db()
            .unwrap()
            .set_decision_provider_config(&hangar_core::DecisionProviderConfig {
                mode: "jev".into(),
                base_url: hangar_ai::decision::ENDPOINT.into(),
                model: String::new(),
            })
            .unwrap();
        let id = completed_plan(&state);
        let preview = decision_provider_preview(&state, id, None).unwrap();
        assert_eq!(preview.url, hangar_ai::decision::ENDPOINT);
        assert_eq!(preview.answered_by, "Jev");
    }
    fn statuses(state: &AppState) -> Vec<String> {
        state
            .db()
            .unwrap()
            .automation_activity(10)
            .unwrap()
            .iter()
            .filter(|entry| entry.method == "decision_provider")
            .map(|entry| entry.status.clone())
            .collect()
    }
    fn synthetic_advice() -> DecisionAdvice {
        DecisionAdvice {
            source: "jev".into(),
            answered_by: "Jev".into(),
            model: "jev-1.13.0".into(),
            choice: "no".into(),
            probabilities: Default::default(),
            confidence: None,
            reason: None,
            evidence_fingerprint: String::new(),
            next_action: "keep".into(),
            limitations: vec![],
            blockers: vec![],
        }
    }
    fn jev_ready() -> (AppState, String, DecisionDisclosure) {
        let state = AppState::memory().unwrap();
        decision_provider_set(&state, jev_typesafe()).unwrap();
        let id = completed_plan(&state);
        let approved = decision_provider_preview(&state, id.clone(), None).unwrap();
        (state, id, approved)
    }
    #[test]
    fn a_stop_pressed_before_sending_is_audited_and_sends_nothing() {
        let (state, id, approved) = jev_ready();
        // Nothing on its way yet: Stop finds nothing to stop.
        assert!(!decision_provider_cancel(&state, &id));
        let registered = RegisteredSend::new(&state, &id);
        // Another state's cleanup check with the same number is a different send.
        let other = AppState::memory().unwrap();
        assert!(!decision_provider_cancel(&other, &id));
        assert!(!registered.stop.is_stopped());
        // The person presses Stop while the findings are being rebuilt.
        assert!(decision_provider_cancel(&state, &id));
        let error = send_registered(
            &state,
            id.clone(),
            approved,
            |_, _, _, _, _| panic!("a stopped send must never go out"),
            &registered.stop,
        )
        .unwrap_err();
        assert_eq!(error, "Stopped. Nothing was sent.");
        assert_eq!(statuses(&state), vec!["stopped_before_sending", "approved"]);
        drop(registered);
        // Over: nothing is left to stop.
        assert!(!decision_provider_cancel(&state, &id));
    }
    #[test]
    fn a_stop_pressed_while_the_request_is_out_reaches_it_and_its_answer_is_ignored() {
        let (state, id, approved) = jev_ready();
        let error = send_with(&state, id.clone(), approved.clone(), |_, _, _, _, stop| {
            assert!(!stop.is_stopped());
            assert!(decision_provider_cancel(&state, &id));
            // The transport sees the stop (a Codex session is told to stop from it).
            assert!(stop.is_stopped());
            Ok(synthetic_advice())
        })
        .unwrap_err();
        assert!(
            error.starts_with("Stopped. The request had already been sent"),
            "{error}"
        );
        assert_eq!(statuses(&state), vec!["received_advice", "approved"]);
        // A request the stop ended is recorded as cancelled, not as a failure.
        let error = send_with(&state, id.clone(), approved, |_, _, _, _, _| {
            decision_provider_cancel(&state, &id);
            Err("Codex request cancelled. Already sent content cannot be recalled.".into())
        })
        .unwrap_err();
        assert!(error.contains("cancelled"), "{error}");
        assert_eq!(statuses(&state)[..2], ["cancelled", "approved"]);
        assert!(!decision_provider_cancel(&state, &id));
    }
    #[test]
    fn only_a_stop_that_provably_came_before_sending_is_audited_as_nothing_sent() {
        let (state, id, approved) = jev_ready();
        // Stop lands after the host's own check but before the transport's last check: the
        // transport says nothing was sent, and the audit says so too.
        let error = send_with(&state, id.clone(), approved.clone(), |_, _, _, _, stop| {
            assert!(decision_provider_cancel(&state, &id));
            assert!(stop.is_stopped());
            Err(hangar_ai::decision::STOPPED_NOTHING_SENT.into())
        })
        .unwrap_err();
        assert_eq!(error, hangar_ai::decision::STOPPED_NOTHING_SENT);
        assert_eq!(statuses(&state), vec!["stopped_before_sending", "approved"]);
        // A request that was already out when Stop came, then failed, may have left this PC:
        // it is `cancelled`, never "stopped before sending".
        let error = send_with(&state, id.clone(), approved.clone(), |_, _, _, _, _| {
            decision_provider_cancel(&state, &id);
            Err("Jev couldn't be reached. No other AI was asked.".into())
        })
        .unwrap_err();
        assert!(error.starts_with("Jev couldn't be reached"), "{error}");
        assert_eq!(statuses(&state)[..2], ["cancelled", "approved"]);
        // The same failure with no stop is `failed`.
        send_with(&state, id, approved, |_, _, _, _, _| {
            Err("Jev couldn't be reached. No other AI was asked.".into())
        })
        .unwrap_err();
        assert_eq!(statuses(&state)[..2], ["failed", "approved"]);
        // Only the transport's exact "nothing was sent" counts, and only after a stop.
        let failed: Result<DecisionAdvice, String> =
            Err(hangar_ai::decision::STOPPED_NOTHING_SENT.into());
        assert_eq!(send_status(&failed, false), "failed");
        let other: Result<DecisionAdvice, String> = Err(format!(
            "{} Later.",
            hangar_ai::decision::STOPPED_NOTHING_SENT
        ));
        assert_eq!(send_status(&other, true), "cancelled");
        assert_eq!(
            send_status(&Ok(synthetic_advice()), true),
            "received_advice"
        );
    }
    #[test]
    fn an_answer_after_the_second_opinion_settings_changed_is_ignored() {
        let (state, id, approved) = jev_ready();
        let error = send_with(&state, id, approved, |_, _, _, _, _| {
            decision_provider_set(&state, SecondOpinionConfig::default()).unwrap();
            Ok(synthetic_advice())
        })
        .unwrap_err();
        assert!(
            error.starts_with("The Second opinion settings changed while waiting for the answer"),
            "{error}"
        );
    }
    #[test]
    fn settings_and_the_typed_key_are_checked_before_anything_is_saved() {
        let state = AppState::memory().unwrap();
        let a = second_opinion("jev", jev_at("address", "https://a.example.com", ""));
        decision_provider_set(&state, a.clone()).unwrap();
        let b =
            |model: &str| second_opinion("jev", jev_at("address", "https://b.example.com", model));
        // A model name that would be refused stops the save before the key is looked at…
        assert!(
            decision_provider_set_checking_key(&state, b("open jev"), Some("key-b".into()))
                .unwrap_err()
                .contains("can't contain spaces")
        );
        // …and a key that would be refused stops it before the settings are written.
        let refused =
            decision_provider_set_checking_key(&state, b(""), Some("key with space".into()))
                .unwrap_err();
        assert!(
            refused.contains("Enter a valid API key") && refused.ends_with("Nothing was saved."),
            "{refused}"
        );
        assert!(
            decision_provider_set_checking_key(&state, explain_ai(), Some("key".into()))
                .unwrap_err()
                .contains("Only Jev uses a key here")
        );
        assert!(
            decision_provider_set_checking_key(&state, jev_typesafe(), Some("short".into()))
                .unwrap_err()
                .contains("Enter a valid Jev API key")
        );
        // Jev at OpenRouter: its key is checked by its own rules, for its own slot.
        let refused = decision_provider_set_checking_key(
            &state,
            second_opinion("jev", jev_at("openrouter", "", "")),
            Some("short".into()),
        )
        .unwrap_err();
        assert!(
            refused.starts_with("Enter a valid OpenRouter key for Jev.")
                && refused.ends_with("Nothing was saved."),
            "{refused}"
        );
        assert_eq!(decision_provider_get(&state).unwrap(), a);
        // Accepted: the settings are saved; the key itself is saved next, by key_set.
        decision_provider_set_checking_key(&state, b("openjev-0.3"), Some(" key-b ".into()))
            .unwrap();
        assert_eq!(decision_provider_get(&state).unwrap(), b("openjev-0.3"));
        decision_provider_set_checking_key(
            &state,
            second_opinion("jev", jev_at("openrouter", "", "")),
            Some("synthetic-openrouter-key-0000".into()),
        )
        .unwrap();
        // An empty key box adds no check.
        decision_provider_set_checking_key(&state, explain_ai(), Some("  ".into())).unwrap();
        assert_eq!(decision_provider_get(&state).unwrap().source, "general");
    }
    #[test]
    fn saving_writes_what_an_earlier_build_reads() {
        let state = AppState::memory().unwrap();
        for (config, mode) in [
            (jev_typesafe(), "jev"),
            (
                second_opinion("jev", jev_at("openrouter", "", "")),
                "disabled",
            ),
            (
                second_opinion("jev", jev_at("address", "http://127.0.0.1:8080", "")),
                "jev_compatible",
            ),
            (
                second_opinion("general", jev_at("openrouter", "", "")),
                "explain_ai",
            ),
            (
                second_opinion("off", jev_at("typesafe", "", "")),
                "disabled",
            ),
        ] {
            decision_provider_set(&state, config.clone()).unwrap();
            assert_eq!(decision_provider_get(&state).unwrap(), config);
            assert_eq!(
                state.db().unwrap().decision_provider_config().unwrap().mode,
                mode,
                "{config:?}"
            );
        }
    }
    #[test]
    fn each_ask_goes_to_the_default_or_the_entry_picked_and_off_refuses_both() {
        let state = AppState::memory().unwrap();
        let id = completed_plan(&state);
        // Off: nothing is prepared, whichever entry is picked.
        decision_provider_set(&state, second_opinion("off", jev_at("openrouter", "", ""))).unwrap();
        for ask in [None, Some("jev"), Some("general")] {
            assert!(
                decision_provider_preview(&state, id.clone(), ask.map(str::to_string))
                    .unwrap_err()
                    .contains("Second opinion is off"),
                "{ask:?}"
            );
        }
        // General AI is the default; Jev (at OpenRouter) can be picked for one ask.
        decision_provider_set(
            &state,
            second_opinion("general", jev_at("openrouter", "", "")),
        )
        .unwrap();
        assert!(decision_provider_preview(&state, id.clone(), None)
            .unwrap_err()
            .contains("isn't set up yet"));
        let jev = decision_provider_preview(&state, id.clone(), Some("jev".into())).unwrap();
        assert_eq!(jev.url, hangar_ai::decision::OPENROUTER_ENDPOINT);
        assert_eq!(jev.source, "jev_openrouter");
        assert_eq!(jev.destination, "openrouter");
        // The send rebuilds the request for the entry that was approved, not the default.
        let mut asked = None;
        send_with(&state, id.clone(), jev.clone(), |entry, ai, _, _, _| {
            asked = Some(entry.clone());
            assert!(ai.is_none(), "General AI's settings never reach Jev");
            Ok(synthetic_advice())
        })
        .unwrap();
        assert_eq!(asked, Some(AskedEntry::JevOpenRouter));
        // An entry that isn't set up is refused, never replaced by the other one.
        decision_provider_set(&state, second_opinion("general", None)).unwrap();
        assert!(
            decision_provider_preview(&state, id.clone(), Some("jev".into()))
                .unwrap_err()
                .contains("Jev isn't set up yet")
        );
        assert!(send_with(&state, id.clone(), jev, |_, _, _, _, _| {
            panic!("a request for an entry that isn't set up must never be sent")
        })
        .is_err());
        // An unknown pick or a forged source sends nothing.
        assert!(decision_provider_preview(&state, id.clone(), Some("explain_ai".into())).is_err());
        let (state, id, mut forged) = jev_ready();
        forged.source = "somewhere".into();
        assert!(send_with(&state, id, forged, |_, _, _, _, _| {
            panic!("a forged source must never be sent")
        })
        .unwrap_err()
        .contains("changed since you saw it"));
    }
    #[test]
    fn after_the_wait_only_the_entry_that_answered_is_compared() {
        // Jev answered: a new default, or General AI changing, keeps the answer.
        let (state, id, approved) = jev_ready();
        send_with(&state, id.clone(), approved.clone(), |_, _, _, _, _| {
            decision_provider_set(
                &state,
                second_opinion("general", jev_at("typesafe", "", "")),
            )
            .unwrap();
            crate::ai_provider_set(
                &state,
                "local",
                "http://127.0.0.1:9/v1",
                "tiny",
                "chat_completions",
            )
            .unwrap();
            Ok(synthetic_advice())
        })
        .unwrap();
        // Where Jev runs changed while it answered: the answer is dropped.
        let (state, id, approved) = jev_ready();
        let error = send_with(&state, id, approved, |_, _, _, _, _| {
            decision_provider_set(&state, second_opinion("jev", jev_at("openrouter", "", "")))
                .unwrap();
            Ok(synthetic_advice())
        })
        .unwrap_err();
        assert!(error.contains("where Jev runs is different now"), "{error}");
        // General AI answered: Jev's settings changing keeps the answer.
        let state = AppState::memory().unwrap();
        decision_provider_set(
            &state,
            second_opinion("general", jev_at("typesafe", "", "")),
        )
        .unwrap();
        crate::ai_provider_set(
            &state,
            "local",
            "http://127.0.0.1:9/v1",
            "tiny",
            "chat_completions",
        )
        .unwrap();
        let id = completed_plan(&state);
        let approved = decision_provider_preview(&state, id.clone(), None).unwrap();
        send_with(&state, id, approved, |_, _, _, _, _| {
            decision_provider_set(&state, second_opinion("jev", jev_at("openrouter", "", "")))
                .unwrap();
            Ok(synthetic_advice())
        })
        .unwrap();
    }
    #[test]
    fn unknown_or_unfinished_plan_cannot_be_sent() {
        let state = AppState::memory().unwrap();
        let cleanup = |plan_job_id: &str| DecisionContext::CleanupCheck {
            plan_job_id: plan_job_id.into(),
        };
        assert!(evidence(&state, &cleanup("missing"))
            .unwrap_err()
            .contains("can't find that cleanup check"));
        let (id, _) = state.plan_jobs.create_running(1, "review".into());
        assert!(evidence(&state, &cleanup(&id))
            .unwrap_err()
            .contains("Wait for the cleanup check to finish"));
    }

    // ---- Second opinion in each place (P2a) -------------------------------------------------

    use rusqlite::params;

    const PROJECT: i64 = 93_000;
    const MODULES: i64 = PROJECT + 1;
    const PROJECT_NAME: &str = "acme-private-client";
    const FILE_BYTES: &str = "TOPSECRETBYTES-never-sent";

    thread_local! {
        static OWNED_TEST_SCRATCH: std::cell::RefCell<Vec<hangar_test_fixtures::scratch::ScratchDir>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn unique_temp_dir(name: &str) -> std::path::PathBuf {
        let scratch =
            hangar_test_fixtures::scratch::ScratchDir::in_root(&std::env::temp_dir(), name)
                .unwrap();
        let path = scratch.path().to_path_buf();
        OWNED_TEST_SCRATCH.with(|owned| owned.borrow_mut().push(scratch));
        path
    }

    // Keep ownership until the test thread ends, after AppState and scan jobs
    // have dropped; ScratchDir then performs identity-checked cleanup.
    fn finish_owned_test_dir(root: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        let root = root.as_ref();
        OWNED_TEST_SCRATCH.with(|owned| {
            let owned = owned.borrow();
            owned
                .iter()
                .any(|scratch| scratch.path() == root)
                .then_some(())
                .ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::NotFound, "test scratch was not owned")
                })
        })
    }

    /// A scanned project `acme-private-client` with a `node_modules` folder that holds
    /// JavaScript packages, a .gitignore that lists it and an npm lockfile, recorded as a
    /// completed scan would record them. Returns the state, the temp root and a completed
    /// cleanup check of `node_modules`.
    fn dependency_folder() -> (AppState, std::path::PathBuf, String) {
        let state = AppState::memory().unwrap();
        let root = unique_temp_dir("hangar-so-evidence");
        let project = root.join(PROJECT_NAME);
        let modules = project.join("node_modules");
        std::fs::create_dir_all(modules.join("left-pad")).unwrap();
        std::fs::write(project.join(".gitignore"), "# deps\nnode_modules/\n").unwrap();
        std::fs::write(project.join("package-lock.json"), "{}").unwrap();
        let files = [
            "left-pad/index.js",
            "left-pad/package.json",
            "left-pad/notes.js",
        ];
        let now = "2026-01-01T00:00:00Z";
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
                     VALUES(?1, 'project', ?2, ?3, ?4, ?4, 1)",
                    params![PROJECT, project.to_string_lossy().as_ref(), PROJECT_NAME, now],
                )?;
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
                     VALUES(?1, 'directory', ?2, 'node_modules', ?3, ?3, 1)",
                    params![MODULES, modules.to_string_lossy().as_ref(), now],
                )?;
                conn.execute(
                    "INSERT INTO nav_item(id, project_id, node_id, path, display_path, display_name,
                                          item_kind, priority, sort_key, fully_scanned)
                     VALUES(?1, ?2, ?1, 'node_modules', 'node_modules', 'node_modules',
                            'directory', 0, 'node_modules', 1)",
                    params![MODULES, PROJECT],
                )?;
                for (index, relative) in files.iter().enumerate() {
                    let id = MODULES + 1 + index as i64;
                    let path = modules.join(relative);
                    std::fs::write(&path, FILE_BYTES).unwrap();
                    let identity = hangar_fs::inspect_path_identity(&path);
                    let name = relative.rsplit('/').next().unwrap();
                    conn.execute(
                        "INSERT INTO node(id, kind, path, name, size_apparent, size_allocated, mtime,
                                          first_seen_at, last_seen_at, present)
                         VALUES(?1, 'file', ?2, ?3, ?4, ?4, ?5, ?6, ?6, 1)",
                        params![
                            id,
                            path.to_string_lossy().as_ref(),
                            name,
                            FILE_BYTES.len() as i64,
                            identity.modified_at,
                            now
                        ],
                    )?;
                    let nav_path = format!("node_modules/{relative}");
                    conn.execute(
                        "INSERT INTO nav_item(id, project_id, node_id, parent_nav_id, path,
                                              display_path, display_name, item_kind, priority,
                                              sort_key, fully_scanned)
                         VALUES(?1, ?2, ?1, ?3, ?4, ?4, ?5, 'file', 0, ?4, 1)",
                        params![id, PROJECT, MODULES, nav_path, name],
                    )?;
                }
                for family in ["markdown", "workflow"] {
                    conn.execute(
                        "INSERT INTO relationship_index_state(
                           project_id, family, schema_version, state, built_at, error
                         ) VALUES(?1, ?2, 2, 'ready', ?3, NULL)
                         ON CONFLICT(project_id, family) DO UPDATE SET
                           schema_version = excluded.schema_version,
                           state = excluded.state,
                           built_at = excluded.built_at,
                           error = NULL",
                        params![PROJECT, family, now],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let plan = crate::operation_plan_build(&state, MODULES, "review".into(), None).unwrap();
        let report = crate::risk_report_build(&state, plan.clone(), None).unwrap();
        let (id, _) = state.plan_jobs.create_running(MODULES, "review".into());
        state.plan_jobs.complete(&id, plan, report);
        decision_provider_set(&state, jev_typesafe()).unwrap();
        (state, root, id)
    }

    /// Nothing that identifies the person's files crosses: no folder, no project name, no
    /// file bytes, no drive path.
    fn assert_carries_no_path_name_or_bytes(body: &str, root: &std::path::Path) {
        let root_text = root.to_string_lossy();
        let json_root = serde_json::to_string(root_text.as_ref()).unwrap();
        assert!(!body.contains(root_text.as_ref()), "{body}");
        assert!(!body.contains(json_root.trim_matches('"')), "{body}");
        assert!(!body.contains(PROJECT_NAME), "{body}");
        assert!(!body.contains("TOPSECRETBYTES"), "{body}");
        assert!(!body.contains(":\\\\"), "a drive path in {body}");
        assert!(!body.contains("# deps"), "a .gitignore line in {body}");
    }

    fn review_delete(plan_job_id: &str, mode: &str) -> DecisionContext {
        DecisionContext::ReviewDelete {
            plan_job_id: plan_job_id.into(),
            mode: mode.into(),
            unlisted: Default::default(),
        }
    }

    #[test]
    fn every_place_is_named_by_the_host_contract_and_nothing_else() {
        let parse = |value: serde_json::Value| decision_context(None, Some(value));
        assert_eq!(
            parse(serde_json::json!({"kind": "reviewDelete", "planJobId": "plan-3", "mode": "noBackup"}))
                .unwrap(),
            review_delete("plan-3", "noBackup")
        );
        assert_eq!(
            parse(serde_json::json!({"kind": "recoveryDelete", "previewId": "p", "digest": "d", "groupId": "operation:4"}))
                .unwrap(),
            DecisionContext::RecoveryDelete {
                preview_id: "p".into(),
                digest: "d".into(),
                group_id: "operation:4".into()
            }
        );
        assert_eq!(
            parse(
                serde_json::json!({"kind": "appListRemoval", "projectId": 7, "fromHangar": true})
            )
            .unwrap(),
            DecisionContext::AppListRemoval {
                project_id: 7,
                from_hangar: true
            }
        );
        assert_eq!(
            parse(serde_json::json!({"kind": "reviewMove", "planJobId": "plan-1"})).unwrap(),
            DecisionContext::ReviewMove {
                plan_job_id: "plan-1".into()
            }
        );
        // The Review & clean card's plain cleanup check id keeps working.
        assert_eq!(
            decision_context(Some("plan-2".into()), None).unwrap(),
            DecisionContext::CleanupCheck {
                plan_job_id: "plan-2".into()
            }
        );
        assert_eq!(
            parse(serde_json::json!({"kind": "reviewDeleteLinks", "planJobId": "plan-3", "mode": "recycleBin"}))
                .unwrap(),
            DecisionContext::ReviewDeleteLinks {
                plan_job_id: "plan-3".into(),
                mode: "recycleBin".into(),
                unlisted: Default::default(),
            }
        );
        // The folders the scan keeps as one item that the person ticked, bound into the Yes.
        assert_eq!(
            parse(serde_json::json!({"kind": "reviewDeleteLinks", "planJobId": "plan-3", "mode": "noBackup", "unlisted": {"rebuildable": true}}))
                .unwrap(),
            DecisionContext::ReviewDeleteLinks {
                plan_job_id: "plan-3".into(),
                mode: "noBackup".into(),
                unlisted: crate::UnlistedInclude {
                    rebuildable: true,
                    git: false,
                    caches: false,
                    private: false,
                    protected: false,
                },
            }
        );
        // The shared caches are its own tick, and travel the same way.
        assert_eq!(
            parse(serde_json::json!({"kind": "reviewDeleteLinks", "planJobId": "plan-3", "mode": "noBackup", "unlisted": {"caches": true}}))
                .unwrap(),
            DecisionContext::ReviewDeleteLinks {
                plan_job_id: "plan-3".into(),
                mode: "noBackup".into(),
                unlisted: crate::UnlistedInclude {
                    rebuildable: false,
                    git: false,
                    caches: true,
                    private: false,
                    protected: false,
                },
            }
        );
        for refused in [
            serde_json::json!({"kind": "reviewDeleteLinks", "planJobId": "plan-3", "mode": "noBackup", "unlisted": {"everything": true}}),
            serde_json::json!({"kind": "reviewDelete", "planJobId": "plan-3", "mode": "shred"}),
            serde_json::json!({"kind": "reviewDeleteLinks", "planJobId": "plan-3", "mode": "shred"}),
            serde_json::json!({"kind": "reviewDelete", "planJobId": "plan-3"}),
            serde_json::json!({"kind": "reviewMove", "planJobId": "plan-1", "question": "anything"}),
            serde_json::json!({"kind": "deleteEverything", "planJobId": "plan-1"}),
            serde_json::json!({"kind": "recoveryDelete", "previewId": "", "digest": "d", "groupId": "g"}),
            serde_json::json!({"kind": "appListRemoval", "projectId": 0, "fromHangar": false}),
            serde_json::json!("plan-1"),
        ] {
            assert!(parse(refused.clone()).is_err(), "{refused}");
        }
        assert!(decision_context(None, None).is_err());
        // Each place has its own Stop; a cleanup check keeps its plain id.
        let keys = [
            DecisionContext::CleanupCheck {
                plan_job_id: "plan-1".into(),
            },
            review_delete("plan-1", "noBackup"),
            review_delete("plan-1", "recycleBin"),
            DecisionContext::ReviewDeleteLinks {
                plan_job_id: "plan-1".into(),
                mode: "noBackup".into(),
                unlisted: Default::default(),
            },
            DecisionContext::ReviewMove {
                plan_job_id: "plan-1".into(),
            },
        ]
        .map(|context| context.stop_key());
        assert_eq!(keys[0], "plan-1");
        let unique = keys.iter().collect::<std::collections::HashSet<_>>();
        assert_eq!(unique.len(), keys.len());
    }

    /// A Stop pressed before the send was registered found nothing and
    /// was lost, so the send still went out. A Stop that names its send is now kept for it.
    #[test]
    fn a_stop_that_names_a_send_not_registered_yet_still_stops_it() {
        let state = AppState::memory().unwrap();
        let asked = review_delete("plan-7", "noBackup");
        // Nothing is registered yet, so the Stop says nothing was on its way...
        assert!(!decision_provider_cancel_send(
            &state,
            &asked,
            Some("send-early")
        ));
        // ...but the send it named starts stopped, so it sends nothing.
        let early = RegisteredSend::with_id(&state, &asked.stop_key(), Some("send-early"));
        assert!(early.stop.is_stopped());
        drop(early);
        // The Stop is used up: the next send, even with the same id, isn't stopped by it.
        let again = RegisteredSend::with_id(&state, &asked.stop_key(), Some("send-early"));
        assert!(!again.stop.is_stopped());
        drop(again);
        // Another send, another place or another app state is never reached by it.
        assert!(!decision_provider_cancel_send(
            &state,
            &asked,
            Some("send-a")
        ));
        let other_send = RegisteredSend::with_id(&state, &asked.stop_key(), Some("send-b"));
        assert!(!other_send.stop.is_stopped());
        let other_state = AppState::memory().unwrap();
        let elsewhere = RegisteredSend::with_id(&other_state, &asked.stop_key(), Some("send-a"));
        assert!(!elsewhere.stop.is_stopped());
        // A Stop for a registered send reaches it and leaves nothing behind.
        assert!(decision_provider_cancel_send(
            &state,
            &asked,
            Some("send-b")
        ));
        assert!(other_send.stop.is_stopped());
        drop(other_send);
        let after = RegisteredSend::with_id(&state, &asked.stop_key(), Some("send-b"));
        assert!(!after.stop.is_stopped());
    }

    #[test]
    fn stop_reaches_only_the_send_for_its_own_place() {
        let state = AppState::memory().unwrap();
        let asked = review_delete("plan-1", "noBackup");
        let registered = RegisteredSend::new(&state, &asked.stop_key());
        assert!(!decision_provider_cancel(&state, "plan-1"));
        assert!(!decision_provider_cancel_in(
            &state,
            &review_delete("plan-1", "backupThenDelete")
        ));
        assert!(!registered.stop.is_stopped());
        assert!(decision_provider_cancel_in(&state, &asked));
        assert!(registered.stop.is_stopped());
        drop(registered);
        assert!(!decision_provider_cancel_in(&state, &asked));
    }

    #[test]
    fn review_evidence_names_the_choice_and_the_facts_that_help_without_paths_names_or_bytes() {
        let (state, root, id) = dependency_folder();
        let mut bodies = Vec::new();
        for context in [
            DecisionContext::CleanupCheck {
                plan_job_id: id.clone(),
            },
            review_delete(&id, "backupThenDelete"),
            review_delete(&id, "recycleBin"),
            review_delete(&id, "noBackup"),
            DecisionContext::ReviewMove {
                plan_job_id: id.clone(),
            },
        ] {
            let preview = decision_provider_preview_in(&state, &context, None).unwrap();
            let body = preview.request_body;
            assert_carries_no_path_name_or_bytes(&body, &root);
            // The facts the live calibration showed Jev needs.
            for expected in [
                "The project's .gitignore lists it",
                "package-lock.json",
                "Contains source-code files: yes",
                "usual name of a folder of downloaded packages",
                "no file was changed after that",
            ] {
                assert!(body.contains(expected), "{expected} missing from {body}");
            }
            let request: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(
                request["questions"]["removal_review"]["instructions"],
                context.question().instructions()
            );
            bodies.push(body);
        }
        assert!(bodies[1].contains("Back up, then delete"));
        assert!(bodies[2].contains("Send to the Windows Recycle Bin"));
        assert!(bodies[3].contains("Delete permanently, with no backup"));
        assert!(bodies[4].contains("Move these files out of the project"));
        assert!(!bodies[0].contains("the person is choosing"));
        let unique = bodies.iter().collect::<std::collections::HashSet<_>>();
        assert_eq!(
            unique.len(),
            bodies.len(),
            "every place asks its own request"
        );
        finish_owned_test_dir(root).unwrap();
    }

    /// The facts that help (what's inside, source code, last changes, lockfiles) reach every
    /// place that asks about a whole project too, and the counts are real files and sizes
    /// instead of preview rows.
    #[test]
    fn a_whole_project_gets_the_facts_that_help_in_every_place() {
        let (state, root, _) = dependency_folder();
        let plan = crate::operation_plan_build(&state, PROJECT, "review".into(), None).unwrap();
        let report = crate::risk_report_build(&state, plan.clone(), None).unwrap();
        let (id, _) = state.plan_jobs.create_running(PROJECT, "review".into());
        state.plan_jobs.complete(&id, plan, report);
        for context in [
            DecisionContext::CleanupCheck {
                plan_job_id: id.clone(),
            },
            review_delete(&id, "backupThenDelete"),
            DecisionContext::ReviewMove {
                plan_job_id: id.clone(),
            },
        ] {
            let body = decision_provider_preview_in(&state, &context, None)
                .unwrap()
                .request_body;
            for expected in [
                "Target kind: project.",
                "Files a delete or move would take: 3 files",
                "It holds 3 files in",
                "Contains source-code files: yes",
                "no file was changed after that",
                "At the project root: package-lock.json.",
            ] {
                assert!(body.contains(expected), "{expected} missing from {body}");
            }
            assert!(!body.contains("Preview entries"), "{body}");
            assert!(!body.contains(root.to_string_lossy().as_ref()), "{body}");
        }
        finish_owned_test_dir(root).unwrap();
    }

    #[test]
    fn the_place_and_the_source_are_bound_into_the_approval() {
        let (state, root, id) = dependency_folder();
        let asked = review_delete(&id, "noBackup");
        let approved = decision_provider_preview_in(&state, &asked, None).unwrap();
        assert_eq!(approved.source, "jev");
        // Approved for one place, never sent for another place or another delete mode.
        for other in [
            review_delete(&id, "recycleBin"),
            DecisionContext::ReviewMove {
                plan_job_id: id.clone(),
            },
            DecisionContext::CleanupCheck {
                plan_job_id: id.clone(),
            },
        ] {
            let refused = send_with_in(&state, &other, approved.clone(), |_, _, _, _, _| {
                panic!("an approval for another place must never be sent")
            })
            .unwrap_err();
            assert!(refused.contains("changed since you saw it"), "{refused}");
        }
        // A disclosure relabelled to another source is refused before anything is sent.
        let mut relabelled = approved.clone();
        relabelled.source = "jev_openrouter".into();
        assert!(send_with_in(&state, &asked, relabelled, |_, _, _, _, _| {
            panic!("a relabelled request must never be sent")
        })
        .is_err());
        let mut forged = approved.clone();
        forged.source = "anything".into();
        assert!(send_with_in(&state, &asked, forged, |_, _, _, _, _| {
            panic!("a forged request must never be sent")
        })
        .is_err());
        // The exact approval goes to the entry it names, for the place it was built for.
        let mut calls = 0;
        send_with_in(&state, &asked, approved, |entry, _, evidence, _, _| {
            calls += 1;
            assert_eq!(entry, &AskedEntry::JevTypeSafe);
            assert!(evidence
                .facts
                .iter()
                .any(|fact| fact.text.starts_with("Delete permanently")));
            Ok(synthetic_advice())
        })
        .unwrap();
        assert_eq!(calls, 1);
        finish_owned_test_dir(root).unwrap();
    }

    #[test]
    fn recovery_counts_only_rows_that_would_break_as_affected() {
        let plan = serde_json::json!({ "danglingAfter": [
            {"dependencyKind": "markdown_link", "crossProject": false},
            {"dependencyKind": "unresolved_markdown_link", "crossProject": false},
            {"dependencyKind": "missing_model_reference", "crossProject": true},
            {"crossProject": false}
        ]});
        // Forward, cross-project and kind-less rows would break; the local missing link doesn't.
        assert_eq!(super::recovery_link_rows(&plan), (3, 1, true));
        let unreadable = serde_json::json!({ "danglingAfter": [
            {"dependencyKind": "workflow_unparsed", "crossProject": false},
            {"dependencyKind": "unresolved_markdown_link", "crossProject": false}
        ]});
        assert_eq!(super::recovery_link_rows(&unreadable), (0, 2, false));
        assert_eq!(super::recovery_already_there_sentence(0, true), "");
        assert_eq!(
            super::recovery_already_there_sentence(1, true),
            " It also found 1 link already broken inside them, which deleting them doesn't break."
        );
        assert_eq!(
            super::recovery_already_there_sentence(2, false),
            " It also found 2 link problems already there inside them, which deleting them doesn't break."
        );
        assert_eq!(
            super::recovery_already_there_blocker(true),
            "Links inside these files were already broken when they were moved. Nothing outside them is known to break, but check them before deleting."
        );
        assert!(super::recovery_already_there_blocker(false)
            .starts_with("Some links inside these files were already broken, matched more than one file or couldn't be read"));
    }

    const HELD_GROUP: &str = "operation:41";

    /// One earlier move of a `build` folder from project 7, held in a recovery folder, and the
    /// stored Recovery check (built here as Recovery builds it) that covers it.
    fn recovery_check(state: &AppState) -> (String, String) {
        let plan = serde_json::json!({
            "target": {"nodeId": 8, "projectId": 7, "kind": "directory",
                       "path": "C:\\Users\\someone\\acme-private-client\\build", "displayName": "build"},
            "protectedHits": [], "sensitiveFiles": [], "sharedAssets": [], "danglingAfter": []
        })
        .to_string();
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                hangar_mutation::ensure_journal_schema(conn)
                    .map_err(|error| hangar_db::DbError::Message(error.to_string()))?;
                conn.execute(
                    "INSERT INTO operation(id, kind, status, plan_json, target_fingerprint, created_at)
                     VALUES(41, 'quarantine', 'done', ?1, ?2, '2026-08-23T00:00:00Z')",
                    params![plan, format!("v2:{}", "ab".repeat(32))],
                )?;
                conn.execute(
                    "INSERT INTO backup(id, level, destination, manifest_path, verified, created_at)
                     VALUES(41, 'full', 'D:\\Backups\\acme-private-client', 'D:\\Backups\\m.json', 1,
                            '2026-08-23T00:00:00Z')",
                    [],
                )?;
                crate::record_held_entry_for_tests(
                    conn,
                    41,
                    "C:\\Users\\someone\\acme-private-client\\build\\app.bin",
                    "D:\\Holding\\acme-private-client\\app.bin",
                    4096,
                    HELD_GROUP,
                )?;
                conn.execute(
                    "INSERT INTO operation_item(
                        operation_id, action, from_path, to_path, bytes, checksum_after,
                        result_volume_id, result_file_id, result_blake3,
                        result_modified_unix_seconds, status
                     ) VALUES(41, 'move', 'C:\\Users\\someone\\acme-private-client\\build\\app.bin',
                              'D:\\Holding\\acme-private-client\\app.bin', 4096, ?1, 'volume-c',
                              'file-41', ?1, 42, 'done')",
                    params!["12".repeat(32)],
                )?;
                let preview = hangar_mutation::build_final_remove_preview(
                    conn,
                    hangar_mutation::FinalRemoveScope::Project {
                        group_id: HELD_GROUP.into(),
                    },
                )
                .map_err(|error| hangar_db::DbError::Message(error.to_string()))?;
                Ok((preview.preview_id, preview.preview_digest))
            })
            .unwrap()
    }

    fn journal_rows(state: &AppState) -> Vec<(String, i64)> {
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                let tables = conn
                    .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                tables
                    .into_iter()
                    .filter(|table| !table.starts_with("sqlite_") && !table.contains("fts"))
                    .map(|table| {
                        let count = conn.query_row(
                            &format!("SELECT COUNT(*) FROM \"{table}\""),
                            [],
                            |row| row.get::<_, i64>(0),
                        )?;
                        Ok((table, count))
                    })
                    .collect()
            })
            .unwrap()
    }

    fn set_preview(state: &AppState, sql: &str, preview_id: &str) {
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                conn.execute(sql, params![preview_id])?;
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn recovery_evidence_reads_the_stored_check_and_writes_nothing() {
        let state = AppState::memory().unwrap();
        decision_provider_set(&state, jev_typesafe()).unwrap();
        let (preview_id, digest) = recovery_check(&state);
        let asked = DecisionContext::RecoveryDelete {
            preview_id: preview_id.clone(),
            digest: digest.clone(),
            group_id: HELD_GROUP.into(),
        };
        let before = journal_rows(&state);
        let preview = decision_provider_preview_in(&state, &asked, None).unwrap();
        assert_eq!(
            journal_rows(&state),
            before,
            "reading the evidence wrote a row"
        );
        let body = preview.request_body;
        for expected in [
            "delete them permanently",
            "1 item in this project's recovery folder",
            "1 of 1 were backed up",
            "a folder of the project",
            // The findings name what was moved, and the limits say so.
            "the names of what was moved",
        ] {
            assert!(body.contains(expected), "{expected} missing from {body}");
        }
        for never in [
            "acme-private-client",
            "Holding",
            "Backups",
            "someone",
            ":\\\\",
            &preview_id,
            &digest,
        ] {
            assert!(!body.contains(never), "{never} in {body}");
        }
        let request: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            request["questions"]["removal_review"]["instructions"],
            DecisionQuestion::RecoveryDelete.instructions()
        );
        // Another project's group or another digest reads nothing.
        for (group, digest) in [("operation:99", digest.as_str()), (HELD_GROUP, "other")] {
            assert!(decision_provider_preview_in(
                &state,
                &DecisionContext::RecoveryDelete {
                    preview_id: preview_id.clone(),
                    digest: digest.into(),
                    group_id: group.into(),
                },
                None
            )
            .unwrap_err()
            .ends_with("Nothing was sent."));
        }
        assert_eq!(journal_rows(&state), before);
    }

    #[test]
    fn recovery_evidence_refuses_a_used_or_old_check_before_and_after_the_wait() {
        let state = AppState::memory().unwrap();
        decision_provider_set(&state, jev_typesafe()).unwrap();
        let (preview_id, digest) = recovery_check(&state);
        let asked = DecisionContext::RecoveryDelete {
            preview_id: preview_id.clone(),
            digest,
            group_id: HELD_GROUP.into(),
        };
        const USE: &str = "UPDATE permanent_delete_preview SET consumed_at = '2026-08-23T00:00:00Z' WHERE preview_id = ?1";
        const UNUSE: &str =
            "UPDATE permanent_delete_preview SET consumed_at = NULL WHERE preview_id = ?1";
        const AGE: &str = "UPDATE permanent_delete_preview SET expires_at = '2020-01-01T00:00:00+00:00' WHERE preview_id = ?1";
        const RENEW: &str = "UPDATE permanent_delete_preview SET expires_at = '2999-01-01T00:00:00+00:00' WHERE preview_id = ?1";
        // Before: a used or old check isn't read.
        set_preview(&state, USE, &preview_id);
        let used = decision_provider_preview_in(&state, &asked, None).unwrap_err();
        assert!(used.contains("already used"), "{used}");
        set_preview(&state, UNUSE, &preview_id);
        set_preview(&state, AGE, &preview_id);
        let old = decision_provider_preview_in(&state, &asked, None).unwrap_err();
        assert!(old.contains("more than 5 minutes old"), "{old}");
        set_preview(&state, RENEW, &preview_id);
        // After: the check is used, or gets old, while the answer is on its way.
        for (during, undo) in [(USE, UNUSE), (AGE, RENEW)] {
            let approved = decision_provider_preview_in(&state, &asked, None).unwrap();
            let error = send_with_in(&state, &asked, approved, |_, _, _, _, _| {
                set_preview(&state, during, &preview_id);
                Ok(synthetic_advice())
            })
            .unwrap_err();
            assert!(error.contains("ignored the answer"), "{error}");
            set_preview(&state, undo, &preview_id);
        }
        // Unchanged, the answer is kept.
        let approved = decision_provider_preview_in(&state, &asked, None).unwrap();
        send_with_in(&state, &asked, approved, |_, _, _, _, _| {
            Ok(synthetic_advice())
        })
        .unwrap();
    }

    #[test]
    fn app_list_evidence_uses_fixed_app_words_and_never_the_project_name_or_folder() {
        let (state, root, _) = dependency_folder();
        for from_hangar in [true, false] {
            let asked = DecisionContext::AppListRemoval {
                project_id: PROJECT,
                from_hangar,
            };
            let body = decision_provider_preview_in(&state, &asked, None)
                .unwrap()
                .request_body;
            assert_carries_no_path_name_or_bytes(&body, &root);
            assert!(body.contains("Only those lists change"), "{body}");
            assert!(
                body.contains("The project folder is still on this PC."),
                "{body}"
            );
            assert!(body.contains(if from_hangar {
                "also chose to remove it from Code Hangar's own list"
            } else {
                "It stays in Code Hangar's own list."
            }));
            let request: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(
                request["questions"]["removal_review"]["instructions"],
                DecisionQuestion::AppListRemoval.instructions()
            );
        }
        assert!(decision_provider_preview_in(
            &state,
            &DecisionContext::AppListRemoval {
                project_id: 123_456_789,
                from_hangar: false
            },
            None
        )
        .unwrap_err()
        .contains("can't find that project"));
        assert_eq!(app_label("claude"), Some("Claude Code"));
        assert_eq!(app_label("something-else"), None);
        finish_owned_test_dir(root).unwrap();
    }

    /// Recent use is a reason against removing the project from the AI apps, so it is what they
    /// say now, not what the window still shows from a while ago.
    #[test]
    fn app_list_evidence_never_rests_on_an_old_answer_about_recent_use() {
        let (state, root, _) = dependency_folder();
        let project = root.join(PROJECT_NAME);
        crate::remember_past_app_use(&state, &project.to_string_lossy());
        let shown = crate::projects_list_lite(&state)
            .unwrap()
            .into_iter()
            .find(|item| item.id == PROJECT)
            .unwrap();
        assert!(shown.is_current, "the window shows what it knew");

        let evidence = app_list_evidence(&state, PROJECT, false).unwrap();
        assert!(evidence.blockers.is_empty(), "{:?}", evidence.blockers);
        assert!(
            !evidence.coverage_complete,
            "no AI app lists the project now"
        );
        finish_owned_test_dir(root).unwrap();
    }

    /// Record the dependency folder's files with the identities a completed scan records, so the
    /// delete's own reading of the list (which a link hold is read with) accepts them.
    fn with_identities(state: &AppState) {
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                let files: Vec<(i64, String)> = conn
                    .prepare("SELECT id, path FROM node WHERE kind = 'file' AND id > ?1")?
                    .query_map([MODULES], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                for (id, path) in files {
                    let path = std::path::PathBuf::from(path);
                    let identity = hangar_fs::inspect_path_identity(&path);
                    conn.execute(
                        "UPDATE node SET volume_id = ?2, inode_key = ?3, link_count = 1
                         WHERE id = ?1",
                        params![
                            id,
                            identity.volume_id.as_deref(),
                            identity.inode_key.as_deref()
                        ],
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }

    /// A fresh completed cleanup check of the dependency folder, as it is now.
    fn fresh_check(state: &AppState) -> String {
        let plan = crate::operation_plan_build(state, MODULES, "review".into(), None).unwrap();
        let report = crate::risk_report_build(state, plan.clone(), None).unwrap();
        let (id, _) = state.plan_jobs.create_running(MODULES, "review".into());
        state.plan_jobs.complete(&id, plan, report);
        id
    }

    /// A real junction at `link` to `target`.
    #[cfg(windows)]
    fn junction(link: &std::path::Path, target: &std::path::Path) {
        let status = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// A real junction `node_modules\left-pad\up` back to the project (one level above the
    /// folder being cleaned), recorded as a scan records a link. Returns the link.
    #[cfg(windows)]
    fn link_up_to_the_project(state: &AppState, root: &std::path::Path) -> std::path::PathBuf {
        let project = root.join(PROJECT_NAME);
        let link = project.join("node_modules").join("left-pad").join("up");
        junction(&link, &project);
        let link_id = MODULES + 40;
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, is_reparse, reparse_kind,
                                      size_apparent, first_seen_at, last_seen_at, present)
                     VALUES(?1, 'directory', ?2, 'up', 1, 'junction', 0,
                            '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
                    params![link_id, link.to_string_lossy().as_ref()],
                )?;
                conn.execute(
                    "INSERT INTO nav_item(id, project_id, node_id, parent_nav_id, path, display_path,
                                          display_name, item_kind, priority, sort_key, fully_scanned)
                     VALUES(?1, ?2, ?1, ?3, 'node_modules/left-pad/up', 'node_modules/left-pad/up',
                            'up', 'directory', 10, 'node_modules/left-pad/up', 1)",
                    params![link_id, PROJECT, MODULES],
                )?;
                Ok(())
            })
            .unwrap();
        with_identities(state);
        link
    }

    /// The AI only advises: the question about a link hold carries no file, folder
    /// or link name and no path, only fixed words, counts, sizes and levels, so names in a
    /// repository can't steer the answer. The plain Delete question shows the fixture's names
    /// are there to leak. The other facts (what rebuilds the folder, what the link index
    /// found, a link that points outside the project) are fixed words and counts too.
    #[cfg(windows)]
    #[test]
    fn a_link_hold_question_carries_no_name_or_path() {
        let (state, root, _) = dependency_folder();
        let link = link_up_to_the_project(&state, &root);
        std::fs::write(root.join(PROJECT_NAME).join("package.json"), "{}").unwrap();
        let elsewhere = root.join("elsewhere-private-share");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let out = recorded_link(&state, &root, MODULES + 41, "left-pad/out", &elsewhere);
        let id = fresh_check(&state);
        let names = [
            PROJECT_NAME,
            "node_modules",
            "left-pad",
            "index.js",
            "notes.js",
            "package.json",
            "package-lock.json",
            ".gitignore",
            "elsewhere-private-share",
        ];
        let plain = decision_provider_preview_in(&state, &review_delete(&id, "noBackup"), None)
            .unwrap()
            .request_body;
        assert!(
            plain.contains("node_modules") && plain.contains("package-lock.json"),
            "{plain}"
        );
        let body = decision_provider_preview_in(
            &state,
            &DecisionContext::ReviewDeleteLinks {
                plan_job_id: id,
                mode: "noBackup".into(),
                unlisted: Default::default(),
            },
            None,
        )
        .unwrap()
        .request_body;
        for name in names {
            assert!(!body.contains(name), "{name} in {body}");
        }
        assert_carries_no_path_name_or_bytes(&body, &root);
        // What stays: counts, sizes and levels in fixed words.
        assert!(
            body.contains("Files the delete would take: 3 files"),
            "{body}"
        );
        assert!(body.contains("It holds 3 files"), "{body}");
        assert!(body.contains("up to 1 level above it"), "{body}");
        for fact in [
            "The project has the manifest and the lockfile its package tool uses to rebuild the folder being cleaned (ecosystem: npm).",
            "Code Hangar's link index for this project, as of the last scan (project docs and workflow files only), found 0 files outside the folder being cleaned",
            "1 other link in this list points outside the project.",
            REFERENCES_INDEX_SCOPE,
        ] {
            assert!(body.contains(fact), "{fact} missing from {body}");
        }
        std::fs::remove_dir(&out).unwrap();
        std::fs::remove_dir(&link).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    /// A Yes is recorded under the links the answer was checked against, never under the
    /// links as read again after it. A link retargeted right after the check leaves the Yes on
    /// the list the AI answered about, which the new links never match.
    #[cfg(windows)]
    #[test]
    fn a_link_hold_yes_is_recorded_under_the_links_it_was_checked_against() {
        let (state, root, _) = dependency_folder();
        let link = link_up_to_the_project(&state, &root);
        let id = fresh_check(&state);
        let context = DecisionContext::ReviewDeleteLinks {
            plan_job_id: id.clone(),
            mode: "noBackup".into(),
            unlisted: Default::default(),
        };
        let asked = link_hold_key(&state, &id, "noBackup", Default::default())
            .unwrap()
            .1;
        let approved = decision_provider_preview_in(&state, &context, None).unwrap();
        let (moved, modules) = (link.clone(), root.join(PROJECT_NAME).join("node_modules"));
        AFTER_ANSWER_CHECKED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::remove_dir(&moved).unwrap();
                junction(&moved, &modules);
            }))
        });
        let mut yes = synthetic_advice();
        yes.choice = "yes".into();
        send_with_in(&state, &context, approved, move |_, _, _, _, _| Ok(yes)).unwrap();
        let now = link_hold_key(&state, &id, "noBackup", Default::default())
            .unwrap()
            .1;
        assert_ne!(now.key, asked.key, "the link was retargeted");
        assert!(state.link_hold_answers.has_yes(&asked.key));
        assert!(!state.link_hold_approvals.has_available(&asked.key));
        assert_eq!(
            state.link_hold_answers.subject_of(&asked.key),
            Some(asked.subject)
        );
        assert!(!state.link_hold_answers.has_yes(&now.key));
        std::fs::remove_dir(&link).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    /// Product contract: a second opinion about a link hold carries what the links
    /// are and where they point in fixed words (never a path or a name). Only a Yes is recorded,
    /// for that exact list and way to delete; any other answer removes it, and no other place's
    /// Yes ever counts.
    #[cfg(windows)]
    #[test]
    fn a_link_hold_answer_is_recorded_only_as_a_yes_for_its_own_list() {
        let (state, root, _) = dependency_folder();
        let link = link_up_to_the_project(&state, &root);
        let id = fresh_check(&state);

        let links = |mode: &str| DecisionContext::ReviewDeleteLinks {
            plan_job_id: id.clone(),
            mode: mode.into(),
            unlisted: Default::default(),
        };
        let approved = decision_provider_preview_in(&state, &links("noBackup"), None).unwrap();
        assert!(
            approved
                .request_body
                .contains("1 link points to a folder that holds it (up to 1 level above it)"),
            "{}",
            approved.request_body
        );
        assert!(approved
            .request_body
            .contains("keeping only the links themselves"));
        assert_carries_no_path_name_or_bytes(&approved.request_body, &root);
        // The link's own name is never sent either.
        assert!(!approved.request_body.contains("left-pad\\\\up"));
        assert!(!approved.request_body.contains("left-pad/up"));

        let key = link_hold_key(&state, &id, "noBackup", Default::default())
            .unwrap()
            .1
            .key;
        let recycle_key = link_hold_key(&state, &id, "recycleBin", Default::default())
            .unwrap()
            .1
            .key;
        let answer = |choice: &str| {
            let mut advice = synthetic_advice();
            advice.choice = choice.into();
            advice
        };
        let send = |context: &DecisionContext, approved: DecisionDisclosure, choice: &str| {
            let advice = answer(choice);
            send_with_in(&state, context, approved, move |_, _, _, _, _| Ok(advice)).unwrap();
        };
        send(&links("noBackup"), approved.clone(), "yes");
        assert!(state.link_hold_answers.has_yes(&key));
        assert!(!state.link_hold_approvals.has_available(&key));
        assert!(!state.link_hold_answers.has_yes(&recycle_key));
        // "Check this yourself" and "No" remove it.
        send(&links("noBackup"), approved.clone(), "needs_user_review");
        assert!(!state.link_hold_answers.has_yes(&key));
        send(&links("noBackup"), approved.clone(), "yes");
        send(&links("noBackup"), approved.clone(), "no");
        assert!(!state.link_hold_answers.has_yes(&key));
        // A Yes about the plain Delete place records nothing.
        let plain =
            decision_provider_preview_in(&state, &review_delete(&id, "noBackup"), None).unwrap();
        send(&review_delete(&id, "noBackup"), plain.clone(), "yes");
        assert!(!state.link_hold_answers.has_yes(&key));
        // An approval for the plain Delete place never sends for the link place.
        let error = send_with_in(&state, &links("noBackup"), plain, |_, _, _, _, _| {
            Ok(answer("yes"))
        })
        .unwrap_err();
        assert!(error.contains("changed since you saw it"), "{error}");
        assert!(!state.link_hold_answers.has_yes(&key));
        // A Yes for another way to delete counts for that way only.
        let recycle = decision_provider_preview_in(&state, &links("recycleBin"), None).unwrap();
        send(&links("recycleBin"), recycle, "yes");
        assert!(state.link_hold_answers.has_yes(&recycle_key));
        assert!(!state.link_hold_answers.has_yes(&key));
        std::fs::remove_dir(&link).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    /// Record a real junction at `relative` under `node_modules`, pointing to `target`, as a
    /// scan records a link.
    #[cfg(windows)]
    fn recorded_link(
        state: &AppState,
        root: &std::path::Path,
        id: i64,
        relative: &str,
        target: &std::path::Path,
    ) -> std::path::PathBuf {
        let link = relative.split('/').fold(
            root.join(PROJECT_NAME).join("node_modules"),
            |path, part| path.join(part),
        );
        junction(&link, target);
        let name = relative.rsplit('/').next().unwrap();
        let nav_path = format!("node_modules/{relative}");
        state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                conn.execute(
                    "INSERT INTO node(id, kind, path, name, is_reparse, reparse_kind,
                                      size_apparent, first_seen_at, last_seen_at, present)
                     VALUES(?1, 'directory', ?2, ?3, 1, 'junction', 0,
                            '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 1)",
                    params![id, link.to_string_lossy().as_ref(), name],
                )?;
                conn.execute(
                    "INSERT INTO nav_item(id, project_id, node_id, parent_nav_id, path, display_path,
                                          display_name, item_kind, priority, sort_key, fully_scanned)
                     VALUES(?1, ?2, ?1, ?3, ?4, ?4, ?5, 'directory', 10, ?4, 1)",
                    params![id, PROJECT, MODULES, nav_path, name],
                )?;
                Ok(())
            })
            .unwrap();
        link
    }

    /// The link that holds the list is the one thing Code Hangar deliberately never follows.
    /// Read as a link, it is stated as a fixed fact and never makes the live check
    /// "incomplete", which would leave Jev only "Check this yourself" to answer. The
    /// coverage is complete when the size and last-changed date of every other recorded entry
    /// were checked now (never "read and verified"; no contents are read).
    #[cfg(windows)]
    #[test]
    fn the_holding_link_alone_never_makes_the_live_check_incomplete() {
        let (state, root, _) = dependency_folder();
        let link = link_up_to_the_project(&state, &root);
        let id = fresh_check(&state);
        let links = DecisionContext::ReviewDeleteLinks {
            plan_job_id: id.clone(),
            mode: "noBackup".into(),
            unlisted: Default::default(),
        };
        let bundle = evidence(&state, &links).unwrap();
        assert!(bundle.coverage_complete, "{bundle:?}");
        assert!(
            !bundle
                .blockers
                .contains(&"Live target verification is incomplete.".to_string()),
            "{:?}",
            bundle.blockers
        );
        assert!(
            !bundle
                .limitations
                .iter()
                .any(|limitation| limitation.contains("live identities")
                    || limitation.contains("incomplete")),
            "{:?}",
            bundle.limitations
        );
        let live = bundle
            .facts
            .iter()
            .find(|fact| fact.id == "live_check")
            .unwrap();
        assert_eq!(
            live.text,
            "The link is kept and never followed; the size and last-changed date of every other recorded entry were checked now."
        );
        let body = decision_provider_preview_in(&state, &links, None)
            .unwrap()
            .request_body;
        assert!(
            !body.contains("Live target verification is incomplete"),
            "{body}"
        );
        assert_carries_no_path_name_or_bytes(&body, &root);
        // Every other place still reports the link as something it couldn't verify.
        let plain = evidence(&state, &review_delete(&id, "noBackup")).unwrap();
        assert!(!plain.coverage_complete);
        assert!(plain
            .blockers
            .contains(&"Live target verification is incomplete.".to_string()));
        std::fs::remove_dir(&link).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    /// A holding link counts as kept only while it points where it did when the
    /// findings were built. Retargeted since (still a link, still holding the list), it is
    /// something the live check couldn't verify.
    #[cfg(windows)]
    #[test]
    fn a_held_link_counts_as_kept_only_while_it_points_where_it_did() {
        use std::os::windows::process::CommandExt;

        let root = unique_temp_dir("ch-held-target-");
        let project = root.join("project");
        std::fs::create_dir_all(project.join("lib")).unwrap();
        let link = project.join("lib").join("up");
        let junction = |target: &std::path::Path| {
            let _ = std::fs::remove_dir(&link);
            let status = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&link)
                .arg(target)
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
        };
        junction(&root);
        let entry = hangar_db::NodeWatchFingerprint {
            node_id: 2,
            project_id: Some(1),
            path: link.to_string_lossy().to_string(),
            display_name: "up".into(),
            is_markdown: false,
            is_context: false,
            stored_mtime: None,
            stored_size: None,
        };
        let target = held_link_target_now(&project, &link).expect("it holds the list");
        let held = [(link.clone(), target)];
        let none = crate::link_hold::OutwardLinks::default();
        let live = live_inventory(std::slice::from_ref(&entry), 1, &project, &held, &none).unwrap();
        assert!(live.complete);
        assert_eq!(live.links_kept, 1);
        // Pointed at the folder being cleaned itself: still a hold, not the one asked about.
        junction(&project);
        let live = live_inventory(&[entry], 1, &project, &held, &none).unwrap();
        assert!(!live.complete);
        assert_eq!(live.links_kept, 0);
        std::fs::remove_dir(&link).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    /// A second readable link in the list that points outside
    /// the project (not one that holds the list) is kept like every link, stated in fixed
    /// words, and doesn't make the live check incomplete by itself. Any other thing the
    /// live check couldn't verify is still reported: here a link to a folder elsewhere in the
    /// project, which is neither.
    #[cfg(windows)]
    #[test]
    fn a_link_outside_the_project_is_kept_and_any_other_unverified_entry_still_reported() {
        let (state, root, _) = dependency_folder();
        let hold = link_up_to_the_project(&state, &root);
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let out = recorded_link(&state, &root, MODULES + 41, "left-pad/out", &elsewhere);
        let links = |id: String| DecisionContext::ReviewDeleteLinks {
            plan_job_id: id,
            mode: "noBackup".into(),
            unlisted: Default::default(),
        };
        let fact_text = |bundle: &EvidenceBundle, id: &str| {
            bundle
                .facts
                .iter()
                .find(|fact| fact.id == id)
                .map(|fact| fact.text.clone())
                .unwrap_or_default()
        };
        let bundle = evidence(&state, &links(fresh_check(&state))).unwrap();
        assert!(bundle.coverage_complete, "{bundle:?}");
        assert!(
            !bundle
                .blockers
                .contains(&"Live target verification is incomplete.".to_string()),
            "{:?}",
            bundle.blockers
        );
        assert!(
            !bundle
                .limitations
                .iter()
                .any(|limitation| limitation.contains("live identities")),
            "{:?}",
            bundle.limitations
        );
        assert_eq!(
            fact_text(&bundle, "live_check"),
            "The links are kept and never followed; the size and last-changed date of every other recorded entry were checked now."
        );
        assert_eq!(
            fact_text(&bundle, "outside_links"),
            "1 other link in this list points outside the project. Code Hangar read where it points without following it; like every link, it is kept, never followed or deleted, and what it points to isn't touched."
        );

        // A link to a folder elsewhere in the project is neither: still unverified.
        let src = root.join(PROJECT_NAME).join("src");
        std::fs::create_dir_all(&src).unwrap();
        let inside = recorded_link(&state, &root, MODULES + 42, "left-pad/in", &src);
        let bundle = evidence(&state, &links(fresh_check(&state))).unwrap();
        assert!(!bundle.coverage_complete);
        assert!(bundle
            .blockers
            .contains(&"Live target verification is incomplete.".to_string()));
        assert!(bundle
            .limitations
            .iter()
            .any(|limitation| limitation.contains("live identities")));
        assert_eq!(
            fact_text(&bundle, "live_check"),
            "The links are kept and never followed. Not every other recorded entry could be checked now."
        );
        assert!(fact_text(&bundle, "outside_links").starts_with("1 other link in this list"));
        std::fs::remove_dir(&inside).unwrap();
        std::fs::remove_dir(&out).unwrap();
        std::fs::remove_dir(&hold).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    /// The live check counts a link outside the project as kept only while it names what it
    /// named when the findings were read, the way a holding link must still point where it did.
    #[cfg(windows)]
    #[test]
    fn a_link_outside_the_project_counts_as_kept_only_while_it_names_what_it_did() {
        let root = unique_temp_dir("ch-outward-live");
        let project = root.join("project");
        std::fs::create_dir_all(project.join("lib")).unwrap();
        for folder in ["elsewhere", "other"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let link = project.join("lib").join("out");
        let point = |to: &std::path::Path| {
            let _ = std::fs::remove_dir(&link);
            junction(&link, to);
        };
        point(&root.join("elsewhere"));
        let outward = crate::link_hold::OutwardLinks::read(
            Some(&project),
            &[hangar_mutation::ReviewDeleteKept {
                path: link.clone(),
                relative: "lib\\out".into(),
                reason: hangar_mutation::KeptReason::Link,
            }],
        );
        assert_eq!(outward.links.len(), 1);
        let entry = hangar_db::NodeWatchFingerprint {
            node_id: 2,
            project_id: Some(1),
            path: link.to_string_lossy().to_string(),
            display_name: "out".into(),
            is_markdown: false,
            is_context: false,
            stored_mtime: None,
            stored_size: None,
        };
        let live =
            live_inventory(std::slice::from_ref(&entry), 1, &project, &[], &outward).unwrap();
        assert!(live.complete);
        assert_eq!(live.links_kept, 1);
        // Pointed somewhere else outside the project since: another link now.
        point(&root.join("other"));
        let live =
            live_inventory(std::slice::from_ref(&entry), 1, &project, &[], &outward).unwrap();
        assert!(!live.complete);
        assert_eq!(live.links_kept, 0);
        // Without the links read for the findings, it is unverified too.
        point(&root.join("elsewhere"));
        let none = crate::link_hold::OutwardLinks::default();
        assert!(
            !live_inventory(&[entry], 1, &project, &[], &none)
                .unwrap()
                .complete
        );
        std::fs::remove_dir(&link).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    /// The link index fact follows Code Hangar's own index: a link from a file outside the
    /// folder being cleaned is counted and moves the findings, and an index that stops being
    /// complete while the findings are read is said to be incomplete, with the limitation kept.
    #[cfg(windows)]
    #[test]
    fn the_link_index_fact_follows_the_index_and_moves_the_findings() {
        let (state, root, _) = dependency_folder();
        let link = link_up_to_the_project(&state, &root);
        let id = fresh_check(&state);
        let links = DecisionContext::ReviewDeleteLinks {
            plan_job_id: id,
            mode: "noBackup".into(),
            unlisted: Default::default(),
        };
        let references = |bundle: &EvidenceBundle| {
            bundle
                .facts
                .iter()
                .find(|fact| fact.id == "references")
                .unwrap()
                .text
                .clone()
        };
        let before = evidence(&state, &links).unwrap();
        assert_eq!(
            references(&before),
            "Code Hangar's link index for this project, as of the last scan (project docs and workflow files only), found 0 files outside the folder being cleaned that link by path to something in it. It doesn't read program imports."
        );
        assert!(before.coverage_complete);
        assert!(!before
            .limitations
            .contains(&REFERENCES_MAY_BE_UNKNOWN.to_string()));
        assert!(!before.limitations.contains(&SCOPE_LIMITATION.to_string()));
        // What the index doesn't read always stays.
        assert_eq!(before.limitations[0], REFERENCES_INDEX_SCOPE);

        // A README outside node_modules that links to a file in it, indexed while the findings
        // are read: only the link index fact changes, and the findings with it.
        let readme = root.join(PROJECT_NAME).join("README.md");
        std::fs::write(&readme, "[pad](node_modules/left-pad/index.js)").unwrap();
        let add_readme = {
            let state = state.clone();
            let readme = readme.to_string_lossy().to_string();
            move || {
                state
                    .db()
                    .unwrap()
                    .with_recovery_writer(|conn| {
                        conn.execute(
                            "INSERT INTO node(id, kind, path, name, first_seen_at, last_seen_at, present)
                             VALUES(?1, 'file', ?2, 'README.md', '2026-01-01T00:00:00Z',
                                    '2026-01-01T00:00:00Z', 1)",
                            params![MODULES + 50, readme],
                        )?;
                        conn.execute(
                            "INSERT INTO nav_item(id, project_id, node_id, path, display_path,
                                                  display_name, item_kind, priority, sort_key,
                                                  fully_scanned)
                             VALUES(?1, ?2, ?1, 'README.md', 'README.md', 'README.md', 'file', 0,
                                    'README.md', 1)",
                            params![MODULES + 50, PROJECT],
                        )?;
                        conn.execute(
                            "INSERT INTO edge(source_nav_id, target_node_id, matched_target_nav_id,
                                              kind, confidence, evidence)
                             VALUES(?1, ?2, ?2, 'markdown_links_to', 'High', 'pad')",
                            params![MODULES + 50, MODULES + 1],
                        )?;
                        Ok(())
                    })
                    .unwrap();
            }
        };
        BEFORE_LINK_INDEX_READ.with(|hook| *hook.borrow_mut() = Some(Box::new(add_readme)));
        let linked = evidence(&state, &links).unwrap();
        assert_eq!(
            references(&linked),
            "Code Hangar's link index for this project, as of the last scan (project docs and workflow files only), found 1 file outside the folder being cleaned that links by path to something in it. It doesn't read program imports."
        );
        // The inventory's known affected references come from the same count: only these two
        // facts change, and the findings with them.
        let fact_text = |bundle: &EvidenceBundle, id: &str| {
            bundle
                .facts
                .iter()
                .find(|fact| fact.id == id)
                .unwrap()
                .text
                .clone()
        };
        assert!(
            fact_text(&before, "inventory").ends_with("Known affected references: 0."),
            "{before:?}"
        );
        assert!(
            fact_text(&linked, "inventory").ends_with("Known affected references: 1."),
            "{linked:?}"
        );
        let others = |bundle: &EvidenceBundle| {
            bundle
                .facts
                .iter()
                .filter(|fact| fact.id != "references" && fact.id != "inventory")
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(others(&linked), others(&before));
        assert_ne!(linked.fingerprint(), before.fingerprint());

        // The index stops being complete while the findings are read: said so, the limitation
        // kept, and the coverage no longer complete.
        let pending = {
            let state = state.clone();
            move || {
                state
                    .db()
                    .unwrap()
                    .with_recovery_writer(|conn| {
                        conn.execute(
                            "UPDATE relationship_index_state SET state = 'pending'
                             WHERE project_id = ?1 AND family = 'markdown'",
                            params![PROJECT],
                        )?;
                        Ok(())
                    })
                    .unwrap();
            }
        };
        // The README now links into the folder, so the cleanup check itself counts it as a link
        // that would break: the earlier check no longer
        // matches, and a fresh one is taken first.
        let links = DecisionContext::ReviewDeleteLinks {
            plan_job_id: fresh_check(&state),
            mode: "noBackup".into(),
            unlisted: Default::default(),
        };
        BEFORE_LINK_INDEX_READ.with(|hook| *hook.borrow_mut() = Some(Box::new(pending)));
        let incomplete = evidence(&state, &links).unwrap();
        assert_eq!(
            references(&incomplete),
            "Code Hangar's link index for this project (project docs and workflow files only) isn't complete, so it may be missing links: so far it found 1 file outside the folder being cleaned that links by path to something in it. It doesn't read program imports."
        );
        assert_eq!(incomplete.limitations[0], REFERENCES_MAY_BE_UNKNOWN);
        assert_eq!(incomplete.limitations[1], REFERENCES_INDEX_SCOPE);
        assert!(!incomplete.coverage_complete);
        assert_ne!(incomplete.fingerprint(), linked.fingerprint());
        std::fs::remove_dir(&link).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    // ---- A link hold in a project the real scanner recorded ------------------------------

    #[cfg(windows)]
    const PACKAGES: crate::UnlistedInclude = crate::UnlistedInclude {
        rebuildable: true,
        git: false,
        caches: false,
        private: false,
        protected: false,
    };

    /// The app's own file-backed data (the scan writer needs a real file), once it is ready.
    #[cfg(windows)]
    fn scanned_state(root: &std::path::Path) -> AppState {
        let state = AppState::open(root.join("data").join("code-hangar.db")).unwrap();
        let started = std::time::Instant::now();
        loop {
            let status = state.startup_status();
            assert_ne!(status.state, "failed", "{}", status.message);
            if status.state == "ready" {
                return state;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(60));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Register `project` and scan it as the app does; the node the tree shows for
    /// `relative` in it.
    #[cfg(windows)]
    fn scan_for_node(state: &AppState, project: &std::path::Path, relative: &str) -> i64 {
        let root = crate::roots_add(state, project.to_string_lossy().to_string()).unwrap();
        let job = crate::scan_start(state, Some(vec![root.id]), Some("balanced".into())).unwrap();
        let started = std::time::Instant::now();
        loop {
            let status = crate::scan_status(state, job.clone()).unwrap();
            if matches!(
                status.state.as_str(),
                "completed" | "cancelled" | "partial" | "failed"
            ) {
                assert_eq!(status.state, "completed", "{status:?}");
                break;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(120));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // The scan's finishing work holds the inventory lock; wait for it.
        let started = std::time::Instant::now();
        while state.inventory_mutation_gate.try_write().is_err() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // And the scan thread itself has ended, so none outlives the test.
        assert_eq!(
            state.wait_for_background_work(std::time::Duration::from_secs(60)),
            0
        );
        let project_id = state
            .db()
            .unwrap()
            .project_id_for_root_path(&root.path)
            .unwrap()
            .expect("the scanned project");
        fn find(items: &[hangar_core::NavItem], relative: &str) -> Option<i64> {
            items.iter().find_map(|item| {
                if item.path.replace('/', "\\") == relative {
                    item.node_id
                } else {
                    find(&item.children, relative)
                }
            })
        }
        find(
            &crate::project_nav_tree(state, project_id).unwrap(),
            relative,
        )
        .unwrap_or_else(|| panic!("{relative} is not in the tree"))
    }

    /// The link outside the project in [`scanned_linkhold`]. It sits one folder down, so pointing
    /// it elsewhere never changes node_modules itself, which the scan recorded.
    #[cfg(windows)]
    fn tool_link(project: &std::path::Path) -> std::path::PathBuf {
        project.join("node_modules").join("kind-of").join("tool")
    }

    /// C:\Projects\linkhold, rebuilt in a temp folder and scanned for real: package.json (no
    /// lockfile), src\index.js, a README that links into node_modules and to src\index.js, two
    /// packages in node_modules, the junction node_modules\self back to the project, and the
    /// junction node_modules\kind-of\tool to a folder outside the project. Returns the state,
    /// the temp root, the project and a completed cleanup check of node_modules, with Jev set up.
    #[cfg(windows)]
    fn scanned_linkhold(name: &str) -> (AppState, std::path::PathBuf, std::path::PathBuf, String) {
        let root = unique_temp_dir(name);
        let project = root.join("linkhold");
        let files = [
            ("package.json", "{\"name\": \"linkhold\"}"),
            ("src\\index.js", "// index"),
            (
                "README.md",
                "# linkhold\n\nSee [left-pad](node_modules/left-pad/f1.js) and [the code](src/index.js).\n",
            ),
            ("node_modules\\left-pad\\f1.js", "// pad"),
            ("node_modules\\left-pad\\f2.js", "// pad"),
            ("node_modules\\left-pad\\f3.js", "// pad"),
            ("node_modules\\kind-of\\g1.js", "// kind"),
            ("node_modules\\kind-of\\g2.js", "// kind"),
        ];
        for (relative, text) in files {
            let path = project.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        for folder in ["elsewhere", "other"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        junction(&project.join("node_modules").join("self"), &project);
        junction(&tool_link(&project), &root.join("elsewhere"));
        let state = scanned_state(&root);
        let modules = scan_for_node(&state, &project, "node_modules");
        let plan =
            crate::operation_plan_build(&state, modules, "Review & clean".into(), None).unwrap();
        let report = crate::risk_report_build(&state, plan.clone(), None).unwrap();
        let (id, _) = state
            .plan_jobs
            .create_running(modules, "Review & clean".into());
        state.plan_jobs.complete(&id, plan, report);
        decision_provider_set(&state, jev_typesafe()).unwrap();
        (state, root, project, id)
    }

    #[cfg(windows)]
    fn point_tool_at(project: &std::path::Path, to: &std::path::Path) {
        let link = tool_link(project);
        std::fs::remove_dir(&link).unwrap();
        junction(&link, to);
    }

    #[cfg(windows)]
    fn remove_linkhold(root: std::path::PathBuf, project: &std::path::Path) {
        let _ = std::fs::remove_dir(project.join("node_modules").join("self"));
        let _ = std::fs::remove_dir(tool_link(project));
        finish_owned_test_dir(root).unwrap();
    }

    /// On a scanned project, the question about the link hold says
    /// what rebuilds node_modules (the manifest alone, then with npm's lockfile), what Code
    /// Hangar's own link index found (the README's link into node_modules, not the one to
    /// src\index.js), and that a second link points outside the project, in fixed words and
    /// counts only. Each of these moves the findings when it changes.
    #[cfg(windows)]
    #[test]
    fn a_scanned_link_hold_question_says_what_rebuilds_the_folder_and_what_links_into_it() {
        let (state, root, project, id) = scanned_linkhold("ch-jev-facts");
        let links = DecisionContext::ReviewDeleteLinks {
            plan_job_id: id,
            mode: "noBackup".into(),
            unlisted: PACKAGES,
        };
        let text = |bundle: &EvidenceBundle, id: &str| {
            bundle
                .facts
                .iter()
                .find(|fact| fact.id == id)
                .map(|fact| fact.text.clone())
                .unwrap_or_default()
        };
        let without = evidence(&state, &links).unwrap();
        assert_eq!(
            text(&without, "rebuild"),
            "The project has the manifest its package tool uses to rebuild the folder being cleaned, but no lockfile, so a rebuild may pick different versions (ecosystem: JavaScript packages)."
        );
        assert_eq!(
            text(&without, "references"),
            "Code Hangar's link index for this project, as of the last scan (project docs and workflow files only), found 1 file outside the folder being cleaned that links by path to something in it. It doesn't read program imports."
        );
        // The inventory counts the same file from the same
        // index, never "Known affected references: 0" next to it.
        assert!(
            text(&without, "inventory").ends_with("Known affected references: 1."),
            "{without:?}"
        );
        assert_eq!(
            text(&without, "outside_links"),
            "1 other link in this list points outside the project. Code Hangar read where it points without following it; like every link, it is kept, never followed or deleted, and what it points to isn't touched."
        );
        assert!(
            text(&without, "unlisted").contains("5 files"),
            "{without:?}"
        );
        assert!(without.coverage_complete, "{without:?}");
        // The link index is ready: the general references limitation goes, but what the index
        // doesn't read always stays, then the folder-name one.
        assert_eq!(without.limitations[0], REFERENCES_INDEX_SCOPE);
        assert_eq!(without.limitations[1], NAMES_ARE_CLUES);
        assert!(!without
            .limitations
            .iter()
            .any(|limitation| limitation.contains("References outside")));

        // npm's lockfile next to package.json: the rebuild is stated, and only what Code Hangar
        // didn't compare stays as a limitation.
        std::fs::write(project.join("package-lock.json"), "{}").unwrap();
        let with = evidence(&state, &links).unwrap();
        assert_eq!(
            text(&with, "rebuild"),
            "The project has the manifest and the lockfile its package tool uses to rebuild the folder being cleaned (ecosystem: npm)."
        );
        assert_eq!(with.limitations[0], REFERENCES_INDEX_SCOPE);
        assert_eq!(with.limitations[1], NOT_COMPARED_WITH_LOCKFILE);
        assert!(!with.limitations.contains(&NAMES_ARE_CLUES.to_string()));
        assert_ne!(with.fingerprint(), without.fingerprint());

        // What is sent carries these facts and no name or path.
        let body = decision_provider_preview_in(&state, &links, None)
            .unwrap()
            .request_body;
        for fact in [
            "(ecosystem: npm)",
            "as of the last scan (project docs and workflow files only), found 1 file",
            "points outside the project",
            REFERENCES_INDEX_SCOPE,
        ] {
            assert!(body.contains(fact), "{fact} missing from {body}");
        }
        for name in [
            "linkhold",
            "node_modules",
            "left-pad",
            "kind-of",
            "package.json",
            "package-lock.json",
            "README",
            "index.js",
            "f1.js",
            "elsewhere",
        ] {
            assert!(!body.contains(name), "{name} in {body}");
        }
        assert!(!body.contains(root.to_string_lossy().as_ref()), "{body}");

        // The link outside the project pointed elsewhere outside it: the facts read the same,
        // but the findings are another list's.
        point_tool_at(&project, &root.join("other"));
        let moved = evidence(&state, &links).unwrap();
        assert_eq!(moved.facts, with.facts);
        assert_ne!(moved.fingerprint(), with.fingerprint());
        remove_linkhold(root, &project);
    }

    /// The advisory answer and local mutation approval are separate. The local approval about
    /// the live repro's list keeps its link outside the project with what it names, like a
    /// holding link. Retargeted after approval, confirm and start refuse and nothing is deleted;
    /// as it was, the delete takes the files and both links stay.
    #[cfg(windows)]
    #[test]
    fn a_local_approval_holds_only_while_the_outward_link_names_what_it_did() {
        let (state, root, project, id) = scanned_linkhold("ch-jev-outward-yes");
        std::fs::write(project.join("package-lock.json"), "{}").unwrap();
        let links = DecisionContext::ReviewDeleteLinks {
            plan_job_id: id.clone(),
            mode: "noBackup".into(),
            unlisted: PACKAGES,
        };
        let yes = || {
            let mut advice = synthetic_advice();
            advice.choice = "yes".into();
            advice
        };
        // Pointed elsewhere while the answer is on its way: ignored, and no Yes is recorded.
        let approved = decision_provider_preview_in(&state, &links, None).unwrap();
        let during = project.clone();
        let other = root.join("other");
        let error = send_with_in(&state, &links, approved, move |_, _, _, _, _| {
            point_tool_at(&during, &other);
            Ok(yes())
        })
        .unwrap_err();
        assert!(error.contains("ignored the answer"), "{error}");
        point_tool_at(&project, &root.join("elsewhere"));
        let asked = link_hold_key(&state, &id, "noBackup", PACKAGES).unwrap().1;
        assert_eq!(asked.outward.links.len(), 1);
        assert!(!state
            .link_hold_answers
            .has_pass(&asked.key, &asked.subject, None));

        // A Yes for the list as it is.
        let approved = decision_provider_preview_in(&state, &links, None).unwrap();
        send_with_in(&state, &links, approved, move |_, _, _, _, _| Ok(yes())).unwrap();
        assert!(state
            .link_hold_answers
            .has_pass(&asked.key, &asked.subject, None));
        let plan = state.plan_jobs.status(&id).unwrap().plan.unwrap();
        assert!(!state
            .link_hold_approvals
            .has_pass(&asked.key, &asked.subject, None));
        let advisory_only = crate::mutation_delete_check_including(
            &state,
            plan.clone(),
            "noBackup".into(),
            None,
            true,
            PACKAGES,
        )
        .unwrap();
        assert_eq!(advisory_only.blocker.unwrap().code, "linkHoldNoApproval");
        let passed = locally_approve_link_hold(&state, &plan, "noBackup", PACKAGES);
        assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
        assert_eq!(passed.ready.files, 5);
        let confirm = || {
            crate::delete_flow::mutation_delete_confirm_after_native_yes_for_test(
                &state,
                passed.preview_id.clone().unwrap(),
                passed.digest.clone().unwrap(),
                "noBackup".into(),
                passed.ready.files,
                true,
            )
        };
        // Pointed elsewhere after the local approval: confirm refuses.
        point_tool_at(&project, &root.join("other"));
        let refused = confirm().unwrap_err();
        assert!(refused.contains("Nothing was deleted"), "{refused}");
        point_tool_at(&project, &root.join("elsewhere"));
        let grant = confirm().unwrap().grant;
        let start = |grant: String| {
            crate::mutation_delete_start(
                &state,
                grant,
                passed.preview_id.clone().unwrap(),
                passed.digest.clone().unwrap(),
                "noBackup".into(),
            )
        };
        // Pointed elsewhere between confirm and start: start refuses before anything is spent.
        point_tool_at(&project, &root.join("other"));
        let refused = start(grant.clone()).unwrap_err();
        assert!(refused.contains("Nothing was deleted"), "{refused}");
        let pad = project.join("node_modules").join("left-pad").join("f1.js");
        assert!(pad.exists());
        point_tool_at(&project, &root.join("elsewhere"));
        let summary = start(grant).unwrap();
        assert_eq!(summary.done_files, 5, "{summary:?}");
        assert!(!pad.exists());
        for link in [
            project.join("node_modules").join("self"),
            tool_link(&project),
        ] {
            assert!(std::fs::symlink_metadata(&link).is_ok(), "{link:?} stays");
        }
        assert!(project.join("package.json").exists());
        assert!(root.join("elsewhere").exists());
        remove_linkhold(root, &project);
    }

    /// On a scanned project, the findings about node_modules, ticked, describe the list the
    /// delete check gathers, the files listed now inside it included, so they agree with each
    /// other. The scan never lists inside node_modules, so its record alone would say "It holds
    /// 0 files in 0 folders." next to "5 files …, listed
    /// now". The list is bound into the findings, down to one file's last change.
    #[cfg(windows)]
    #[test]
    fn the_findings_about_a_ticked_folder_count_the_files_listed_now() {
        let (state, root, project, id) = scanned_linkhold("ch-jev-list-counts");
        let text = |bundle: &EvidenceBundle, id: &str| {
            bundle
                .facts
                .iter()
                .find(|fact| fact.id == id)
                .map(|fact| fact.text.clone())
                .unwrap_or_else(|| panic!("no {id} fact in {bundle:?}"))
        };
        let never_zero = |bundle: &EvidenceBundle| {
            for fact in &bundle.facts {
                for zero in ["It holds 0 files", "take: 0 files", ": 0 files ("] {
                    assert!(!fact.text.contains(zero), "{zero} in {}", fact.text);
                }
            }
        };
        let links = DecisionContext::ReviewDeleteLinks {
            plan_job_id: id.clone(),
            mode: "noBackup".into(),
            unlisted: PACKAGES,
        };
        let held = evidence(&state, &links).unwrap();
        // The README's link into node_modules is the one known affected reference, as the
        // question's references fact says.
        assert_eq!(
            text(&held, "inventory"),
            "Target kind: directory. Files the delete would take: 5 files (32 bytes). Private or protected files that stay: 0. Known shared objects: 0. Known affected references: 1."
        );
        assert!(
            text(&held, "references").contains("found 1 file outside the folder being cleaned"),
            "{held:?}"
        );
        assert_eq!(text(&held, "contents"), "It holds 5 files in 2 folders.");
        assert!(
            text(&held, "last-changes").starts_with(
                "All 5 files were last changed within one hour of each other, as an install or a build writes them;"
            ),
            "{held:?}"
        );
        assert!(
            text(&held, "unlisted").contains(": 5 files (32 bytes), listed now one by one"),
            "{held:?}"
        );
        never_zero(&held);
        assert!(held.coverage_complete, "{held:?}");

        // The plain Delete question with node_modules ticked, the same list: the link keeps
        // every file there, and the findings say so in the same counts.
        let plain = DecisionContext::ReviewDelete {
            plan_job_id: id.clone(),
            mode: "noBackup".into(),
            unlisted: PACKAGES,
        };
        let kept = evidence(&state, &plain).unwrap();
        assert_eq!(
            text(&kept, "inventory"),
            "Target kind: directory. Files the delete would take: 0 files (0 bytes). Private or protected files that stay: 0. Other files that stay (shared, or kept because a link points to them): 5. Known shared objects: 0. Known affected references: 0."
        );
        assert_eq!(text(&kept, "contents"), "It holds 5 files in 2 folders.");
        assert_eq!(
            text(&kept, "source-files"),
            "Contains source-code files: yes, 5 of its 5 files (most common: .js (5))."
        );
        assert!(text(&kept, "last-changes").starts_with("All 5 files were last changed"));
        assert!(text(&kept, "unlisted").contains(": 5 files (32 bytes), listed now"));

        // Without the link back to the project, the plain Delete would take all five. (The
        // scan recorded node_modules itself: its last change is put back as it was.)
        let modules = project.join("node_modules");
        let recorded = std::fs::metadata(&modules).unwrap().modified().unwrap();
        std::fs::remove_dir(modules.join("self")).unwrap();
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            std::fs::OpenOptions::new()
                .access_mode(FILE_WRITE_ATTRIBUTES)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
                .open(&modules)
                .unwrap()
                .set_modified(recorded)
                .unwrap();
        }
        let free = evidence(&state, &plain).unwrap();
        assert!(
            text(&free, "inventory")
                .starts_with("Target kind: directory. Files the delete would take: 5 files (32 bytes). Private or protected files that stay: 0. Known shared objects"),
            "{free:?}"
        );
        assert_eq!(text(&free, "contents"), "It holds 5 files in 2 folders.");
        never_zero(&free);

        // One file changed within the same second's words: the facts read the same, but the
        // findings are another list's.
        let pad = project.join("node_modules").join("left-pad").join("f1.js");
        let modified = std::fs::metadata(&pad).unwrap().modified().unwrap();
        std::fs::write(&pad, "// PAD").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&pad)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(modified + std::time::Duration::from_secs(2)),
            )
            .unwrap();
        let changed = evidence(&state, &plain).unwrap();
        assert_eq!(changed.facts, free.facts);
        assert_ne!(changed.fingerprint(), free.fingerprint());
        remove_linkhold(root, &project);
    }

    /// A Yes from the send itself, for the link hold question at `context`.
    #[cfg(windows)]
    fn answer_yes(state: &AppState, context: &DecisionContext) {
        let approved = decision_provider_preview_in(state, context, None).unwrap();
        let mut advice = synthetic_advice();
        advice.choice = "yes".into();
        send_with_in(state, context, approved, move |_, _, _, _, _| Ok(advice)).unwrap();
    }

    #[cfg(windows)]
    fn locally_approve_link_hold(
        state: &AppState,
        plan: &hangar_core::OperationPlan,
        mode: &str,
        include: crate::UnlistedInclude,
    ) -> crate::DeleteCheck {
        let offered = crate::mutation_delete_check_including(
            state,
            plan.clone(),
            mode.to_string(),
            None,
            false,
            include,
        )
        .unwrap();
        let capability = offered
            .link_hold
            .and_then(|hold| hold.approval_capability)
            .expect("the completed held check offers one local capability");
        crate::delete_flow::mutation_delete_check_including_after_native_yes_for_test(
            state,
            plan.clone(),
            mode.to_string(),
            None,
            true,
            capability,
            include,
        )
        .unwrap()
    }

    /// Put a file back exactly as it was: its bytes and its last change.
    #[cfg(windows)]
    fn put_back(path: &std::path::Path, bytes: &str, modified: std::time::SystemTime) {
        std::fs::write(path, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
    }

    /// A local approval is bound to the files of the list it was about,
    /// not only to the target's fingerprint, the way to delete, the ticks and the links. Files
    /// added inside the ticked node_modules change none of those (the scan never lists inside
    /// it), so an approval for 5 files must not pass a list of 6. The check past the hold,
    /// confirm, start and a backup's claim read the list again and use the local approval only
    /// for exactly its files, each with its size and last change.
    #[cfg(windows)]
    #[test]
    fn a_local_approval_is_used_only_for_the_files_it_was_about() {
        let (state, root, project, id) = scanned_linkhold("ch-jev-yes-files");
        let pad = project.join("node_modules").join("left-pad");
        // A private file of the list: it stays, and it is one of the list's files.
        let private = pad.join(".env.local");
        put_back(
            &private,
            "TOKEN=1",
            std::time::SystemTime::now() - std::time::Duration::from_secs(600),
        );
        let written = std::fs::metadata(&private).unwrap().modified().unwrap();
        let links = |mode: &str| DecisionContext::ReviewDeleteLinks {
            plan_job_id: id.clone(),
            mode: mode.into(),
            unlisted: PACKAGES,
        };
        let plan = state.plan_jobs.status(&id).unwrap().plan.unwrap();
        let past = |mode: &str| {
            crate::mutation_delete_check_including(
                &state,
                plan.clone(),
                mode.into(),
                None,
                true,
                PACKAGES,
            )
            .unwrap()
        };
        let approve = |mode: &str| locally_approve_link_hold(&state, &plan, mode, PACKAGES);
        const NO_APPROVAL: &str = "no recent local approval for this exact list";

        // The model Yes is visible advice but does not pass the list.
        answer_yes(&state, &links("noBackup"));
        let advisory_only = past("noBackup");
        assert_eq!(advisory_only.blocker.unwrap().code, "linkHoldNoApproval");
        // The local gesture about these 5 files passes this list of 5 files.
        let passed = approve("noBackup");
        assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
        assert_eq!(passed.ready.files, 5);
        let confirm = || {
            crate::delete_flow::mutation_delete_confirm_after_native_yes_for_test(
                &state,
                passed.preview_id.clone().unwrap(),
                passed.digest.clone().unwrap(),
                "noBackup".into(),
                passed.ready.files,
                true,
            )
        };
        // A file of the list changed after the check: confirm reads the list again and refuses.
        std::fs::write(&private, "TOKEN=22").unwrap();
        let refused = confirm().unwrap_err();
        assert!(refused.contains(NO_APPROVAL), "{refused}");
        // As it was, the list is confirmed; changed again before the start, nothing is deleted.
        put_back(&private, "TOKEN=1", written);
        let grant = confirm().unwrap().grant;
        std::fs::write(&private, "TOKEN=22").unwrap();
        let refused = crate::mutation_delete_start(
            &state,
            grant,
            passed.preview_id.clone().unwrap(),
            passed.digest.clone().unwrap(),
            "noBackup".into(),
        )
        .unwrap_err();
        assert!(refused.contains(NO_APPROVAL), "{refused}");
        assert!(pad.join("f1.js").exists());
        put_back(&private, "TOKEN=1", written);

        // A file added inside the ticked node_modules since the local approval: another list, refused at
        // the check, and no list is held.
        let added = pad.join("f4.js");
        std::fs::write(&added, "// new").unwrap();
        let refused = past("noBackup");
        let blocker = refused.blocker.expect("refused");
        assert_eq!(blocker.code, "linkHoldNoApproval", "{}", blocker.message);
        assert!(!state.review_delete.holds_list());
        // Gone again: the same local approval, unused, still passes its own list.
        std::fs::remove_file(&added).unwrap();
        assert!(past("noBackup").blocker.is_none());

        // "Back up, then delete": a local approval for its list, then a file added: the backup
        // claims no approval and copies nothing. Optional model advice changes nothing.
        answer_yes(&state, &links("backupThenDelete"));
        assert!(approve("backupThenDelete").blocker.is_none());
        std::fs::write(pad.join("f5.js"), "// newer").unwrap();
        let destination = root.join("backup");
        std::fs::create_dir_all(&destination).unwrap();
        let token = crate::mutation_token_issue(&state, "enter_mutation_mode".into())
            .unwrap()
            .token;
        let error = crate::mutation_backup_start_including(
            &state,
            plan.clone(),
            destination.to_string_lossy().to_string(),
            "standard".into(),
            Some(true),
            false,
            token,
            Some("deletePastLinkHold".into()),
            PACKAGES,
        )
        .unwrap_err();
        assert_eq!(error, crate::link_hold::BACKUP_NO_APPROVAL);
        assert!(std::fs::read_dir(&destination).unwrap().next().is_none());
        remove_linkhold(root, &project);
    }

    /// The facts' "files the delete would take" is the
    /// delete's own list. A file with more than one name stays (its number of names read from
    /// its metadata; nothing is opened), and so does a file private by its name however it
    /// arrives (a stale record could hand one over as ordinary). Whether a file is open in
    /// another program can't be told without opening it, and the findings say so.
    #[cfg(windows)]
    #[test]
    fn the_facts_count_what_the_delete_takes_by_name_and_by_number_of_names() {
        let (state, root, _) = dependency_folder();
        let link = link_up_to_the_project(&state, &root);
        let pad = root
            .join(PROJECT_NAME)
            .join("node_modules")
            .join("left-pad");
        let second_name = root.join("notes-second-name.js");
        std::fs::hard_link(pad.join("notes.js"), &second_name).unwrap();
        let id = fresh_check(&state);
        let context = DecisionContext::ReviewDeleteLinks {
            plan_job_id: id.clone(),
            mode: "noBackup".into(),
            unlisted: Default::default(),
        };
        let bundle = evidence(&state, &context).unwrap();
        let text = |id: &str| {
            bundle
                .facts
                .iter()
                .find(|fact| fact.id == id)
                .unwrap()
                .text
                .clone()
        };
        assert_eq!(
            text("inventory"),
            "Target kind: directory. Files the delete would take: 2 files (50 bytes). Private or protected files that stay: 0. Files with more than one name (hard links) that stay: 1. Known shared objects: 0. Known affected references: 0."
        );
        assert!(
            text("contents").starts_with("It holds 3 files in 1 folder."),
            "{bundle:?}"
        );
        assert!(
            bundle.limitations.contains(&IN_USE_NOT_CHECKED.to_string()),
            "{:?}",
            bundle.limitations
        );
        assert!(bundle.coverage_complete, "{bundle:?}");
        // The delete agrees after the separate local gesture: past the hold, it
        // takes those 2 and keeps the one with two names.
        answer_yes(&state, &context);
        let plan = state.plan_jobs.status(&id).unwrap().plan.unwrap();
        let passed =
            locally_approve_link_hold(&state, &plan, "noBackup", crate::UnlistedInclude::default());
        assert!(passed.blocker.is_none(), "{:?}", passed.blocker);
        assert_eq!(passed.ready.files, 2);
        assert!(
            passed
                .kept
                .iter()
                .any(|group| group.reason == "multiName" && group.count == 1),
            "{:?}",
            passed.kept
        );

        // A file private by its name, handed over as an ordinary one: it stays.
        let env = pad.join(".env.local");
        std::fs::write(&env, "KEY=1").unwrap();
        let mut gathered = state
            .db()
            .unwrap()
            .with_recovery_writer(|conn| {
                crate::concrete_items_for_plan_with(
                    conn,
                    &plan,
                    crate::ProtectedPolicy::Keep,
                    false,
                )
                .map_err(|refusal| refusal.error)
            })
            .unwrap();
        gathered.items.push(crate::ConcreteMutationItem {
            source: env.clone(),
            relative: "node_modules/left-pad/.env.local".into(),
            expected_source_stamp: hangar_mutation::FileStamp {
                volume_id: String::new(),
                file_id: String::new(),
                bytes: 5,
                modified_unix_seconds: Some(0),
            },
            expected_source_hash: String::new(),
            has_extra_data: false,
        });
        let files = crate::link_hold::ListFiles::from_gathered(&gathered, &[], false);
        let staying = |path: &std::path::Path| {
            files
                .staying
                .iter()
                .find(|(file, _)| file.path == path)
                .map(|(_, reason)| *reason)
        };
        assert_eq!(staying(&env), Some(hangar_mutation::KeptReason::Private));
        assert_eq!(
            staying(&pad.join("notes.js")),
            Some(hangar_mutation::KeptReason::MultiName)
        );
        assert_eq!(files.taken.len(), 2, "{files:?}");
        assert!(files.taken.iter().all(|file| file.path != env));
        assert_eq!(files.unchecked, 0);
        std::fs::remove_file(&second_name).unwrap();
        std::fs::remove_dir(&link).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    /// A manifest Code Hangar couldn't check (here, a link
    /// named package.json, which it never follows) is never stated as missing.
    #[cfg(windows)]
    #[test]
    fn a_manifest_that_couldnt_be_checked_is_never_said_to_be_missing() {
        let (state, root, _) = dependency_folder();
        let link = link_up_to_the_project(&state, &root);
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let manifest = root.join(PROJECT_NAME).join("package.json");
        junction(&manifest, &elsewhere);
        let id = fresh_check(&state);
        let bundle = evidence(
            &state,
            &DecisionContext::ReviewDeleteLinks {
                plan_job_id: id,
                mode: "noBackup".into(),
                unlisted: Default::default(),
            },
        )
        .unwrap();
        let rebuild = bundle
            .facts
            .iter()
            .find(|fact| fact.id == "rebuild")
            .unwrap();
        assert_eq!(
            rebuild.text,
            "Code Hangar couldn't check whether the project has the manifest its package tool uses to rebuild the folder being cleaned, so it can't tell how it would be rebuilt (ecosystem: JavaScript packages)."
        );
        assert!(bundle.limitations.contains(&NAMES_ARE_CLUES.to_string()));
        std::fs::remove_dir(&manifest).unwrap();
        std::fs::remove_dir(&link).unwrap();
        finish_owned_test_dir(root).unwrap();
    }

    /// A list not every file of which could be checked (here,
    /// one file's last change can't be read as a date after 1970) is incomplete evidence, and
    /// says so, even when the live check of the scan's own record is complete.
    #[cfg(windows)]
    #[test]
    fn a_list_not_every_file_of_which_could_be_checked_is_incomplete_evidence() {
        let (state, root, project, id) = scanned_linkhold("ch-jev-list-incomplete");
        std::fs::write(project.join("package-lock.json"), "{}").unwrap();
        let links = DecisionContext::ReviewDeleteLinks {
            plan_job_id: id.clone(),
            mode: "noBackup".into(),
            unlisted: PACKAGES,
        };
        let plain = DecisionContext::ReviewDelete {
            plan_job_id: id,
            mode: "noBackup".into(),
            unlisted: PACKAGES,
        };
        let complete = evidence(&state, &links).unwrap();
        assert!(complete.coverage_complete, "{complete:?}");
        assert!(!complete
            .limitations
            .contains(&LIST_NOT_COMPLETE.to_string()));
        let f3 = project.join("node_modules").join("left-pad").join("f3.js");
        std::fs::File::options()
            .write(true)
            .open(&f3)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(
                std::time::UNIX_EPOCH - std::time::Duration::from_secs(10 * 365 * 24 * 60 * 60),
            ))
            .unwrap();
        for context in [&links, &plain] {
            let incomplete = evidence(&state, context).unwrap();
            assert!(!incomplete.coverage_complete, "{incomplete:?}");
            assert!(
                incomplete
                    .limitations
                    .contains(&LIST_NOT_COMPLETE.to_string()),
                "{:?}",
                incomplete.limitations
            );
            let contents = incomplete
                .facts
                .iter()
                .find(|fact| fact.id == "contents")
                .unwrap();
            assert!(contents.source.contains("some couldn't be"), "{contents:?}");
        }
        remove_linkhold(root, &project);
    }

    /// Ticked folders kept as one item reach the link-hold question as kinds, counts and sizes
    /// only: never a folder's name.
    #[test]
    fn ticked_folders_kept_as_one_item_are_described_without_names() {
        let folder = |path: &str, kind: &str, included: bool, files: u64, links: u64| {
            crate::DeleteUnlistedFolder {
                path: path.into(),
                kind: kind.into(),
                scanned_bytes: Some(4096),
                included,
                unreadable: false,
                files,
                bytes: 2048,
                links,
                eligible_files: files,
                found_bytes: 2048,
                inspected: true,
                kept_whole: None,
            }
        };
        assert!(unlisted_fact(&[]).is_none());
        let text = unlisted_fact(&[
            folder("node_modules", "rebuildable", true, 10, 1),
            folder("web\\target", "rebuildable", true, 2, 0),
            folder(".git", "git", true, 3, 0),
            folder(".ssh", "never", false, 0, 0),
        ])
        .unwrap()
        .text;
        assert_eq!(
            text,
            "The person chose to include 2 folders that the scan keeps as one item (package, build or tool folders, which tools such as npm install or cargo build usually rebuild): 12 files (about 4.0 KB), listed now one by one without following anything; 1 link inside is kept. The person chose to include 1 Git history folder (3 files, about 2.0 KB; 0 links inside kept). Deleting them loses the project's history, which no tool rebuilds. 1 folder the scan keeps as one item stays as it is: nothing in it is deleted."
        );
        for name in ["node_modules", "target", ".git", ".ssh"] {
            assert!(!text.contains(name), "{name} in {text}");
        }
    }

    /// A list without a link hold has nothing to ask about.
    #[test]
    fn a_link_hold_question_needs_a_link_hold() {
        let (state, root, _) = dependency_folder();
        with_identities(&state);
        let id = fresh_check(&state);
        let error = decision_provider_preview_in(
            &state,
            &DecisionContext::ReviewDeleteLinks {
                plan_job_id: id,
                mode: "noBackup".into(),
                unlisted: Default::default(),
            },
            None,
        )
        .unwrap_err();
        assert_eq!(error, NO_LINK_HOLD);
        finish_owned_test_dir(root).unwrap();
    }

    #[test]
    fn advice_module_has_no_dependency_on_delete_flow_or_confirm() {
        // The advice path reads; it can't reach a grant, a confirmation or an executor.
        for (name, source) in [
            ("decision_provider.rs", include_str!("decision_provider.rs")),
            ("review_evidence.rs", include_str!("review_evidence.rs")),
            (
                "hangar-ai decision.rs",
                include_str!("../../hangar-ai/src/decision.rs"),
            ),
            (
                "final_remove_facts.rs",
                include_str!("../../hangar-mutation/src/final_remove_facts.rs"),
            ),
        ] {
            let production = source.split("#[cfg(test)]\nmod tests").next().unwrap();
            for forbidden in [
                "delete_flow",
                "confirm::",
                "ConfirmAction",
                "ConfirmTokenStore",
                "mutation_tokens",
                "issue_review_delete",
                "consume_review_delete",
                "review_delete::",
                "mutation_delete_",
                "build_final_remove_preview",
                "execute_final_remove",
                "execute_review_delete",
                "execute_recycle",
                "with_writer",
            ] {
                assert!(
                    !production.contains(forbidden),
                    "{name} mentions {forbidden}"
                );
            }
        }
    }
}
