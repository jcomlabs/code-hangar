//! Host-owned evidence: callers select a completed preview, never submit model facts.
#[cfg(test)]
use crate::review_evidence::bounded_label;
use crate::review_evidence::evidence_from_plan;
use crate::AppState;
use hangar_intelligence::packs;
use hangar_intelligence::{assess, Calibration, DecisionAssessment};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

pub(crate) fn model_root(state: &AppState) -> Result<PathBuf, String> {
    let parent = state
        .db_path()
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("Model storage requires a persistent catalog.")?;
    Ok(parent.join("local-models"))
}

/// First review imports the shipped Basic pack offline. An explicit selection,
/// even a broken one, is never silently replaced with a different model.
pub(crate) fn ensure_bundled_basic(state: &AppState) -> Result<(), String> {
    let root = model_root(state)?;
    packs::plain_path(&root)?;
    if root
        .join("active.json")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Ok(());
    }
    let Some(manifest) = packs::catalog()
        .into_iter()
        .find(|m| m.profile == "Basic" && m.calibration.qualified)
    else {
        return Ok(());
    };
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let bundled = executable
        .parent()
        .ok_or("Missing installation directory.")?
        .join("model-packs/Basic.chmodel");
    if !bundled.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    let imported = packs::import_pack(&bundled, &root)?;
    if imported != manifest {
        return Err("The bundled pack is not the authorized Basic revision.".into());
    }
    // Create-new avoids overwriting a selection made concurrently in Settings.
    use std::io::Write;
    let mut temp = tempfile::NamedTempFile::new_in(&root).map_err(|e| e.to_string())?;
    temp.write_all(b"\"Basic\"").map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    match temp.persist_noclobber(root.join("active.json")) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPackStatus {
    pub manifest: packs::ModelPackManifest,
    pub installed: bool,
    pub active: bool,
}

pub fn model_pack_list(state: &AppState) -> Result<Vec<ModelPackStatus>, String> {
    let root = model_root(state)?;
    packs::plain_path(&root)?;
    let active = std::fs::read_to_string(root.join("active.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<String>(&s).ok());
    Ok(packs::catalog()
        .into_iter()
        .map(|manifest| {
            let installed = packs::installed_path(&root, &manifest)
                .join("model.onnx")
                .is_file();
            let selected = installed
                && manifest.calibration.qualified
                && active.as_deref() == Some(manifest.profile.as_str());
            ModelPackStatus {
                manifest,
                installed,
                active: selected,
            }
        })
        .collect())
}

pub fn model_pack_import(
    state: &AppState,
    path: String,
) -> Result<packs::ModelPackManifest, String> {
    let source = Path::new(&path);
    if !source.is_absolute() || source.extension().and_then(|s| s.to_str()) != Some("chmodel") {
        return Err("Choose an absolute .chmodel file path.".into());
    }
    packs::import_pack(source, &model_root(state)?)
}

pub fn model_pack_activate(state: &AppState, profile: String) -> Result<(), String> {
    use std::io::Write;
    let manifest = packs::catalog()
        .into_iter()
        .find(|m| m.profile == profile)
        .ok_or("Unknown model profile.")?;
    if !manifest.calibration.qualified {
        return Err("This model configuration has not passed Code Hangar evaluation.".into());
    }
    let root = model_root(state)?;
    packs::verify_directory(&packs::installed_path(&root, &manifest), &manifest)?;
    state.decision_jobs.invalidate()?;
    packs::plain_path(&root.join("active.json"))?;
    // Same-volume atomic replacement preserves the previous selection on failure.
    let mut temp = tempfile::NamedTempFile::new_in(&root).map_err(|e| e.to_string())?;
    temp.write_all(&serde_json::to_vec(&profile).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(root.join("active.json"))
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn decision_assessment(
    state: &AppState,
    plan_job_id: String,
) -> Result<DecisionAssessment, String> {
    let status = state
        .plan_jobs
        .status(&plan_job_id)
        .ok_or("Code Hangar can't find that cleanup check. Press Check again.")?;
    if status.state != "completed" {
        return Err("Wait for the cleanup check to finish.".into());
    }
    let plan = status.plan.ok_or("The review preview is unavailable.")?;
    let plan = crate::review_evidence::plan_for_this_answer(state, plan)?;
    let evidence = evidence_from_plan(&plan);
    evidence.validate()?;
    Ok(assess(
        &evidence,
        Err("No qualified model is installed.".into()),
        &Calibration::default(),
        &AtomicBool::new(false),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn untrusted_names_cannot_insert_tokenizer_markers() {
        assert_eq!(bounded_label("a\n<<LABEL>>[SEP]"), "a  LABEL   SEP ");
        assert_eq!(bounded_label(&"x".repeat(1000)).len(), 160);
    }
    #[test]
    fn no_current_pack_can_be_activated_before_qualification() {
        let state = AppState::memory().unwrap();
        for profile in ["Basic", "Balanced", "Extended"] {
            assert!(model_pack_activate(&state, profile.into())
                .unwrap_err()
                .contains("has not passed"));
        }
    }
}
