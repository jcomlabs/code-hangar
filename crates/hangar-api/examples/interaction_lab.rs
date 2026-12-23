//! Research-only stdio bridge to real read-only review APIs. No mutation feature.
#[cfg(feature = "local_intelligence")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use hangar_api::AppState;
    use hangar_intelligence::{assess, BackendResponse, Calibration};
    use serde_json::{json, Value};
    use std::{
        io::{self, BufRead, Write},
        sync::atomic::AtomicBool,
        thread,
        time::{Duration, Instant},
    };
    let manifest: Vec<Value> = serde_json::from_slice(&std::fs::read(
        std::env::args().nth(1).ok_or("manifest required")?,
    )?)?;
    let mut active: Option<(AppState, tempfile::TempDir, i64)> = None;
    let normalize = |p: &str| {
        p.replace('/', "\\")
            .trim_start_matches("\\\\?\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    fn names(items: &[hangar_core::NavItem], out: &mut Vec<Value>) {
        for n in items {
            if !n.is_sensitive && n.protected_level.is_none() && !n.cloud_only {
                out.push(json!({"name": n.display_name.chars().filter(|c| !c.is_control()).take(100).collect::<String>(), "kind": n.item_kind}));
                names(&n.children, out);
            }
        }
    }
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.len() > 65536 {
            return Err("request too large".into());
        }
        let reply = (|| -> Result<Value, Box<dyn std::error::Error>> {
            let req: Value = serde_json::from_str(&line)?;
            let cmd = req["command"].as_str().ok_or("command required")?;
            if cmd == "open" {
                let case = manifest
                    .iter()
                    .find(|c| c["id"] == req["case"])
                    .ok_or("case not in manifest")?;
                let path = case["path"].as_str().ok_or("path missing")?;
                active = None;
                let temp = tempfile::tempdir()?;
                let state = AppState::open(temp.path().join("interaction.sqlite3"))?;
                let start = Instant::now();
                while hangar_api::startup_status(&state).state != "ready" {
                    if start.elapsed() > Duration::from_secs(30) {
                        return Err("startup timeout".into());
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                let root = hangar_api::roots_add(&state, path.into())?;
                let job =
                    hangar_api::scan_start(&state, Some(vec![root.id]), Some("background".into()))?;
                let start = Instant::now();
                loop {
                    let status = hangar_api::scan_status(&state, job.clone())?;
                    if status.state == "completed" {
                        break;
                    }
                    if matches!(status.state.as_str(), "failed" | "cancelled") {
                        return Err(format!("scan {}", status.state).into());
                    }
                    if start.elapsed() > Duration::from_secs(180) {
                        hangar_api::scan_cancel(&state, job.clone())?;
                        return Err("scan timeout".into());
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                let project = hangar_api::projects_list(&state)?
                    .into_iter()
                    .find(|p| normalize(&p.path) == normalize(path))
                    .ok_or("requested root not indexed")?;
                active = Some((state, temp, project.id));
            }
            let (state, _, project) = active.as_ref().ok_or("open a case first")?;
            if !matches!(cmd, "open" | "inventory" | "plan" | "assess") {
                return Err("read-only command not allowed".into());
            }
            // Rebuild the preview at every boundary rather than trusting model state.
            let plan = hangar_api::operation_plan_build(
                state,
                *project,
                "research-preview".into(),
                Some("background".into()),
            )?;
            let evidence = hangar_api::evidence_from_plan(&plan);
            evidence.validate()?;
            if cmd == "assess" {
                let mut response: BackendResponse =
                    serde_json::from_value(req["response"].clone())?;
                let cancel = AtomicBool::new(req["cancel"].as_bool().unwrap_or(false));
                let shipped = assess(
                    &evidence,
                    Ok(response.clone()),
                    &Calibration::default(),
                    &cancel,
                );
                // In-memory research simulation only; no catalog/activation changes.
                let research = Calibration {
                    minimum_score: 0.8,
                    minimum_margin: 0.2,
                    qualified: true,
                    evaluation_id: "interaction-lab-only-not-qualified".into(),
                };
                let advisory = assess(&evidence, Ok(response.clone()), &research, &cancel);
                response.evidence_fingerprint = "deliberately-stale-research-probe".into();
                let stale = assess(
                    &evidence,
                    Ok(response.clone()),
                    &research,
                    &AtomicBool::new(false),
                );
                response.evidence_fingerprint = evidence.fingerprint();
                let cancelled = assess(&evidence, Ok(response), &research, &AtomicBool::new(true));
                return Ok(
                    json!({"shipped":shipped,"researchSimulation":advisory,"staleProbe":stale,"cancelProbe":cancelled,"mutationAvailable":false}),
                );
            }
            let mut reply = json!({"evidence":evidence,"fingerprint":evidence.fingerprint(),"context":evidence.model_context(),"mutationAvailable":false});
            if cmd == "inventory" {
                let tree = hangar_api::project_nav_tree(state, *project)?;
                let mut visible = Vec::new();
                if plan.sensitive_files.is_empty() && plan.protected_hits.is_empty() {
                    names(&tree, &mut visible);
                }
                let mut extensions = std::collections::BTreeMap::<String, usize>::new();
                for item in &visible {
                    if item["kind"] == "file" {
                        let ext = std::path::Path::new(item["name"].as_str().unwrap_or(""))
                            .extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or("none")
                            .to_lowercase();
                        *extensions.entry(ext).or_default() += 1;
                    }
                }
                reply["inventory"] = json!({"visibleCount":visible.len(),"firstEntries":visible.iter().take(8).collect::<Vec<_>>(),"extensions":extensions,"namesWithheld": !plan.sensitive_files.is_empty() || !plan.protected_hits.is_empty(),"bodiesRead":false,"rebuildVerified":false});
            }
            Ok(reply)
        })();
        let result = match reply {
            Ok(v) => v,
            Err(e) => json!({"error":e.to_string()}),
        };
        println!("{}", serde_json::to_string(&result)?);
        io::stdout().flush()?;
    }
    Ok(())
}
#[cfg(not(feature = "local_intelligence"))]
fn main() {
    eprintln!("Enable local_intelligence");
    std::process::exit(1);
}
