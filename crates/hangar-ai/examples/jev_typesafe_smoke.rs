//! Live smoke of Jev at TypeSafe (the direct provider) with Code Hangar's exact Second opinion
//! request. Explicit, synthetic-only; never run by the test suite. This uses the production
//! credential slot (the Jev key) and production transport through `decision::send`: the example
//! never reads, prints or copies the owner's key itself.
//! Usage: jev_typesafe_smoke

use hangar_ai::decision::{self, AskedEntry, DecisionQuestion};
use hangar_intelligence::{EvidenceBundle, EvidenceFact};
use serde::Serialize;

const OUTPUT_SCHEMA: &str = "codehangar/jev-live-smoke/2";
const PROVIDER: &str = "typesafe";
const REQUESTED_MODEL: &str = "jev-latest";
const EXPECTED_ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LiveSmokeOutput<'a> {
    schema: &'static str,
    provider: &'static str,
    endpoint: &'a str,
    requested_model: &'a str,
    resolved_model: &'a str,
    choice: &'a str,
    confidence: f64,
    elapsed_ms: u128,
    synthetic: bool,
    explicit_send: bool,
    mutation_capability: bool,
    mutation_attempted: bool,
    evidence_fingerprint: &'a str,
}

fn main() -> Result<(), String> {
    // The person's explicit permission for this one run: scripts/run-jev-live-smoke.ps1
    // starts it only with -AcknowledgeSyntheticLiveCall, and it sends one fixed synthetic
    // request. The app's own gate (asked in its window) isn't installed in an example.
    hangar_ai::set_internet_gate(Box::new(|| Ok(())));
    let evidence = EvidenceBundle {
        schema: hangar_intelligence::SCHEMA.into(),
        project_id: 1,
        target_node_id: 1,
        target_fingerprint: "synthetic-typesafe-smoke".into(),
        facts: vec![
            EvidenceFact {
                id: "f0".into(),
                source: "scan".into(),
                text: "Folder target inside a Rust project with Cargo.toml and Cargo.lock; 3,100 files, 2.1 GB; contents are compiler output.".into(),
            },
            EvidenceFact {
                id: "f1".into(),
                source: "scan".into(),
                text: "The folder is listed in the project's .gitignore; cargo build recreates it. No source files are inside it.".into(),
            },
        ],
        limitations: vec![],
        blockers: vec![],
        coverage_complete: true,
        plan_eligible: true,
    };
    let entry = AskedEntry::JevTypeSafe;
    let preview = decision::preview_for(&entry, None, &evidence, DecisionQuestion::CleanupCheck)?;
    if preview.url != EXPECTED_ENDPOINT || preview.destination != PROVIDER {
        return Err(
            "The generated Jev request did not use the reviewed production endpoint.".into(),
        );
    }
    let request: serde_json::Value = serde_json::from_slice(preview.request_body.as_bytes())
        .map_err(|_| "The generated Jev request could not be checked.".to_string())?;
    let requested_model = request
        .get("model")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The generated Jev request did not name a model.".to_string())?;
    if requested_model != REQUESTED_MODEL {
        return Err("The generated Jev request did not use the production alias.".into());
    }

    let started = std::time::Instant::now();
    let advice = decision::send(&entry, None, &evidence, &preview)?;
    let elapsed_ms = started.elapsed().as_millis().max(1);
    if advice.evidence_fingerprint != preview.evidence_fingerprint {
        return Err("The Jev answer was not bound to the approved synthetic evidence.".into());
    }
    if advice.model == requested_model {
        return Err("Jev did not identify the resolved model revision.".into());
    }
    let confidence = advice
        .confidence
        .ok_or_else(|| "Jev did not return a confidence value.".to_string())?;
    let output = LiveSmokeOutput {
        schema: OUTPUT_SCHEMA,
        provider: PROVIDER,
        endpoint: &preview.url,
        requested_model,
        resolved_model: &advice.model,
        choice: &advice.choice,
        confidence,
        elapsed_ms,
        synthetic: true,
        explicit_send: true,
        mutation_capability: false,
        mutation_attempted: false,
        evidence_fingerprint: &advice.evidence_fingerprint,
    };
    let json = serde_json::to_string(&output)
        .map_err(|_| "The validated Jev result could not be serialized.".to_string())?;
    println!("{json}");
    Ok(())
}
