# Gate 3 — Mutation hardening checklist

> **Historical evidence notice (2026-08):** this file records the v0.1.1 Gate-3 implementation,
> including its former persistent final-removal toggle. The current contract supersedes that
> product decision: local project/batch final removal is always discoverable and is authorized by
> an immutable preview plus a short-lived, single-use, object/topology-bound confirmation. See
> `docs/PERMANENT_REMOVAL.md`. The old setting may remain only as connected-app request-visibility
> compatibility; the one-entry command itself is fail-closed and neither can gate the local batch path.

The mutation executor (backup → quarantine/move → restore → permanent delete, plus the
Review & clean delete modes of invariant 8) lives in
`crates/hangar-mutation`, behind the `mutation` feature, and is absent from the strict
`core` lane. The Local and AI Connector editions can include mutation for user-approved
local management. The paragraphs below describe the historical v0.1.1 release gate; the current
final-removal behavior is defined by `docs/PERMANENT_REMOVAL.md`.

### Empty-the-folder-completely (opt-in)

Removing a folder **always empties it 100%** — there is no partial mode. `include_protected`
is the standard behaviour (the UI passes it for every backup + move; there is no opt-out
checkbox): sensitive/protected files are backed up first and then moved like any other file
(so the backup-before-delete invariant still holds — the move-time content-binding check
refuses any sensitive file not covered by the verified backup), and junction/symlink **links**
are removed without ever being followed (the target is never touched; `remove_reparse_link`
refuses anything that is not currently a reparse point). The complete verified backup is what
makes this reversible: if removal breaks something the user restores from it. A strong
confirmation (`mutation_preview_protected`) still lists exactly which sensitive files and links
are included, and discloses that secrets are copied into the backup, before anything runs.
Two adversarial re-audits confirmed this path does not reopen any irreversible-loss or
backup-bypass path. Hard per-item issues (locked / identity-changed / missing) are reported
as failures; already completed entries remain recoverable, and the overall operation never
claims complete success when any file or disclosed link stayed behind.

## Non-negotiable invariants (enforced in the backend, not the UI)

1. **No permanent delete without a verified backup, except the owner-chosen Review & clean
   delete modes (`SECURITY_INVARIANTS.md`, Gate 3).**
   `permanent_delete_entry` (`purge.rs`) refuses (`BackupRequired`/`BackupUnusable`) unless
   the entry links a `backup` row with `verified = 1` whose manifest (re-read from disk,
   `verified: true`) contains the file's source path. `mutation_move_start` refuses to move
   anything into the holding area unless a verified backup covers **every** concrete plan
   file. The state machine has no `Confirmed → Executing` edge — execute only follows
   `BackupVerified`, and that single `BackupVerified → Executing` edge stays. The Review &
   clean delete kinds (`delete_after_backup`, `delete_no_backup`, `recycle`) have their own
   executor (`review_delete.rs`, `recycle.rs`) and never pass through that state machine; they
   are bounded by invariant 8 below. *Tests that stay pinned:*
   `permanent_delete_refused_without_a_verified_backup`,
   `execute_requires_a_verified_backup_first`. *Tests for the delete modes:* grants
   (`delete_grants_are_scoped_only`, `grant_for_one_mode_cannot_authorize_another`,
   `permanent_delete_grant_cannot_authorize_review_delete_and_back`,
   `mutation_token_issue_refuses_delete_actions`), backup coverage
   (`confirm_after_backup_requires_covering_verified_backup`, `mode1_not_covered_kept`), the
   no-backup acknowledgement (`confirm_no_backup_requires_acknowledgement_and_exact_count`),
   journal before delete (`journal_rows_exist_before_first_delete`) and no connected-app route
   (`agent_request_resolve_cannot_reach_delete_modes`,
   `no_tool_or_request_maps_to_review_delete`).

2. **Plan freshness.** `concrete_items_for_plan` rebuilds the Operation Plan and aborts if
   `target_fingerprint` changed since the preview was built — so neither backup nor move
   acts on a stale plan. (`hangar-api/src/lib.rs`.)

3. **Protected entries require ownership proof, disclosure and complete backup; reparse
   targets are never followed.** Protected/sensitive files stay outside recoverable-space
   estimates. The complete-folder path may include only entries that accounting proves are
   locally mutation-owned; `mutation_preview_protected` discloses them, and the move refuses
   unless the verified backup content-covers every file. Shared/external protected entries
   remain ineligible. Reparse points are not backed up or followed: only the disclosed link
   itself may be removed after execution-time identity revalidation, and its target is never
   touched.

4. **Crash recovery.** Every destructive action is journaled before it runs. The permanent
   delete flips the entry to `deleting` **before** the unlink; `recover_interrupted`
   reconciles it by the on-disk truth of the held copy (back to `quarantined` if present,
   `permanently_deleted` if gone). Interrupted quarantines roll back (files returned). If
   both original and held copies exist, neither is discarded and the held copy is exposed
   in Recover; if neither side of a restore is visible, the operation stays `verifying` and
   blocks every new mutation. Terminal `failed` is reserved for reconciled outcomes.
   *Tests:* `rolls_back_an_interrupted_quarantine`,
   `exposes_a_cross_volume_copy_left_beside_the_original`,
   `keeps_a_restore_blocking_when_both_copies_are_missing`,
   `recovery_guard_blocks_only_unreconciled_operation_states`,
   `reconciles_an_interrupted_permanent_delete`.

5. **Backup engine safety.** Verify-after-write (blake3) before a backup is marked usable;
   engine-level path safety (only plain components, no `..`/absolute/drive escape); no
   overwrite of an existing file or manifest; destination refused if protected/sensitive or
   inside the source tree; large same-volume and insufficient-space refused.

6. **Recursive folder deletion is bounded.** After a project/folder move or a Review & clean
   delete, only the now-empty source directories within `cleanup_root` are removed
   (deepest-first, never through a link); a directory still holding skipped or kept content
   survives, and nothing above the root is touched.

7. **Historical v0.1.1 final removal was gated off by default.** Hard unlink, no Recycle Bin
   (Recovery's final removal); since 2026-09-24 Review & clean also offers an owner-chosen
   Recycle Bin mode with refusal preflight and a hard-link safety net (invariant 8).
   During that Gate-3 wave the one-entry command required an explicit Recover opt-in (or the
   supervised-QA environment override). The v0.1.3 project/batch path deliberately supersedes
   that product gate: it is always discoverable and authorizes only the exact immutable preview
   through a fresh single-use confirmation. The legacy setting remains solely for connected-agent
   request visibility; the retired one-entry command remains fail-closed and neither is consulted
   by the primary local workflow. Verified
   object-complete archive, protected-zone refusal and exact-handle/journal boundaries remain
   mandatory. Hiding the button is not a safety boundary.

8. **Delete from Review & clean .** Three modes delete the
   objects of one reviewed cleanup check without going through the recovery folder:
   *Back up, then delete* (a verified `backup_manifest/1` backup made for that check must
   content-cover each file, same source stamp and BLAKE3, and the backup copy stays bound by
   handle while the file is deleted; files carrying a named stream other than
   `Zone.Identifier` stay, because the backup can't copy it); *Send to the Recycle Bin*
   (non-elevated, one shell call per item, only on a fixed local NTFS drive whose Recycle Bin
   is on and whose limit fits the item and the batch without Windows emptying older items,
   with a journaled hard-link safety net that puts the files back and stops if Windows deletes
   instead; switched on by `RECYCLE_MODE_READY` after its native checks); and
   *Delete permanently, no backup* (no copy of any kind; the backend requires the explicit
   acknowledgement and a shown count equal to the reviewed count). Every mode:
   - rebuilds the plan and refuses on any change of `target_fingerprint`, mutation scope,
     link-check completeness or scan completeness;
   - re-verifies each file's volume, FileId, size, mtime and BLAKE3 under an exclusive
     no-follow handle immediately before acting, and keeps a changed, in-use or multi-name
     file in place with its reason;
   - never includes protected, sensitive, shared, external-hardlink, link or cloud-synced
     entries (links and cloud-synced entries refuse the whole list, as a move does);
   - consumes a single-use, OS-random grant bound to the reviewed digest, the mode and the
     exact count;
   - journals the operation and every item before the first side effect, and each delete
     intent before its disposition;
   - never uses the elevated helper and never creates a recovery-folder entry;
   - lets Stop act between items and reports freed space per drive from completed removals
     only;
   - is reconciled after a crash by its own reconciler, which never resumes, never rolls back
     and never reports the action as undone.

   Contract: `SECURITY_INVARIANTS.md` (Gate 3, *Delete from Review & clean*) and
   `docs/PERMANENT_REMOVAL.md` (*Delete from Review & clean*).

## Release gate (local, not GitHub Actions)

`scripts/local-ci.ps1` is the **mandatory written gate** for any mutation change. It must be
green before merging or building a mutation-enabled artifact. It runs both feature sets:

- `cargo test/clippy --no-default-features --features core` (`-D warnings`)
- `cargo test/clippy --no-default-features --features mutation` (`-D warnings`)
- `npm run check` (tsc + vitest), `tauri:build` (core) and `tauri:build:mutation`
- the safety guardrails: `check-no-forbidden-code.mjs`, `check-no-outbound-deps.mjs`, and
  `cargo tree --features core` must contain neither `hangar-mutation` nor `hangar-agent`.

GitHub Actions stays manual-trigger / core-only by choice; the local gate is the source of
truth for the mutation feature.

## Adversarial audit of the delete path (done — converged)

A dedicated multi-agent adversarial audit was run against the executor (four attack
dimensions, each finding refuted by independent skeptics), then further targeted
re-verification rounds. The initial rounds found and **closed** five real defects before
any flip-on:

1. **Backup matched by path, not content** (HIGH): `covers()` was a path-key check, so a
   stale/unrelated same-path backup could authorize deleting different live content. Now
   content-bound at both ends — the move requires each current source to hash-equal the
   backup's recorded blake3, and the purge requires the held copy to hash-equal it.
2. **Backup payload never proven restorable** (HIGH): the gate trusted the manifest hash
   but never confirmed the payload file still existed/matched; restore reads the held copy,
   so a missing/truncated payload made purge irreversible. `verify_payload` now re-checks
   the payload exists and re-hashes to its recorded value before the unlink.
3. **Interrupted restore mis-recovered** (HIGH): a completed-but-uncommitted restore was
   reverse-moved back into quarantine and left stuck. Restore is now excluded from the
   generic rollback and reconciled by on-disk truth, keyed by the entry id in `plan_json`
   (not the non-unique holding path).
4. **Recovery was advisory** (MED): the forward mutation entry points now refuse while any
   prior operation is left interrupted.
5. **Holding-area collision** (HIGH): the quarantine mover was the only mover without an
   occupied-destination guard, so two projects sharing a relative path moved into one
   holding folder could overwrite the first held copy. Holding paths are now namespaced per
   operation and the mover refuses to overwrite.

The v0.1.1 RC H5 recovery-state audit then found and closed four additional MEDIUM defects:

6. **Post-move restore warning left a phantom held entry**: the file was already at its
   destination, but a validation error marked the item failed while the entry still claimed
   `quarantined`. The executor now enters `verifying` after the move and records physical
   completion before returning the warning.
7. **Interrupted cross-volume duplicate could be invisible**: a stop after copy verification
   but before entry insertion left both copies while recovery retired the operation. Recovery
   now preserves both and synthesizes a recoverable held entry.
8. **Reparse removal failure reported success**: a raced link-to-directory replacement was
   safely refused but did not increment the failed count. It now makes the operation fail.
9. **Cross-volume recovered bytes were optimistic**: a failed source unlink still counted the
   copied bytes as freed. The unlink now controls both success and recovered-space accounting;
   failure retains the held entry and reports zero bytes.

Every current finding has focused regression or direct harness coverage. The canonical
acceptance report records the mandatory full-gate evidence and the completed release-GUI
journey.

## Live GUI QA findings (real machine) — fixed

Driving the actual `mutation` `.exe` with computer-use (physical clicks + a literal forced
process kill) surfaced four real defects that the whole automated suite and the adversarial
code rounds missed, because they bypass the Tauri ACL and use synthetic in-memory fixtures:

1. **In-app confirmations were ACL-blocked.** `window.confirm` is routed by the webview to
   `plugin:dialog|confirm` and refused by the capability ACL ("not allowed by ACL") even with
   `dialog:allow-confirm` granted, silently breaking every destructive confirmation (move /
   restore / final-remove / empty / discard / reveal). Replaced all `window.confirm` with a
   promise-based **in-app confirm modal** (`requestConfirm`) — no ACL dependency, identical in
   the core and mutation builds.
2. **Investigating a folder reported "0 files / 0 B" and an empty preview**, blocking the
   destructive ritual. Root cause: `scan_inventory_stream` canonicalizes the walk root, so on
   Windows the indexed file nodes carry an extended-length `\\?\C:\…` path that does not share
   `scan_root.path`'s textual prefix — and `investigation_report` counted files with a
   `path LIKE 'C:\…\%'` match, which silently returned zero. Now counts via the
   `nav_item.project_id` join (the canonicalization-robust relationship the accounting already
   uses). *Test:* `investigation_report_counts_files_under_an_adhoc_root`.
3. **The investigated folder was not wired as the plan target**, so the review's manual
   "Calculate preview" and the backup/move actions could not resolve a target (an ad-hoc
   folder is deliberately kept out of the projects list). `runInvestigate` now sets the ad-hoc
   node as `planTargetNode`/`selectedProjectId`.
> Historical v0.1.1 evidence: the opt-in described below applies only to the
> legacy one-entry command. It is superseded for the v0.1.3 primary
> project/batch workflow by [`../PERMANENT_REMOVAL.md`](../PERMANENT_REMOVAL.md),
> which is always discoverable and uses a fresh preview-bound confirmation
> instead of a persistent global enable switch.

4. **Historical v0.1.1 final-remove block.** `runMutationFinalRemove` previously short-circuited
   on `import.meta.env.PROD`; that was first repaired with the migration-era
   `finalRemoveEnabled` opt-in. In v0.1.3 this one-entry surface is retired fail-closed. The
   shipped local path is now the always-discoverable Recovery batch flow: immutable preview,
   exact topology-group selection, fresh scoped confirmation, verified backup/object archive,
   and supervised execution. `mutation_final_remove_enabled` remains only as a default-off
   compatibility/connected-app request-visibility setting and cannot authorize deletion.

## Historical v0.1.1 RC adversarial QA

The canonical status and machine-local evidence remain in the private v0.1.1
acceptance ledger, which is retained in the engineering source and excluded from
public publication candidates. A supervised GUI run used only throwaway data and
exercised pre-backup refusal, verified backup, holding, forced process termination
and journal reconstruction, restore, and final removal while preserving the
backup and external link target. No user project was a mutation target. Exact
paths, timestamps, operation identifiers, filenames, byte counts and evidence
pointers remain private.

The GUI executable must be built with `npm.cmd --workspace apps/desktop run
tauri:build:mutation`; a bare `cargo build` omits Tauri's release custom protocol and opens
the development URL instead of the embedded frontend.

Two boundaries remain primarily automated because a GUI run cannot reliably create or hit
them: refusal without a covering backup (`permanent_delete_refused_without_a_verified_backup`)
and the precise mid-operation interruption windows
(`rolls_back_an_interrupted_quarantine`, `reconciles_an_interrupted_permanent_delete`).
