//! Read-only research export through the production scanner and plan builder.
//! Uses a disposable catalog; never opens the user's application catalog.
#[cfg(feature = "local_intelligence")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use hangar_api::AppState;
    use serde_json::{json, Value};
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        return Err("usage: evaluation_evidence manifest.json output.json".into());
    }
    let manifest: Vec<Value> = serde_json::from_slice(&fs::read(&args[0])?)?;
    let output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[1])?;
    let mut rows = Vec::new();
    for case in manifest {
        let temp = tempfile::tempdir()?;
        let state = AppState::open(temp.path().join("research.sqlite3"))?;
        let start = Instant::now();
        while hangar_api::startup_status(&state).state != "ready" {
            if start.elapsed() > Duration::from_secs(30) {
                return Err("startup timeout".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
        let path = case["path"].as_str().ok_or("missing path")?;
        let root = hangar_api::roots_add(&state, path.into())?;
        let job = hangar_api::scan_start(&state, Some(vec![root.id]), Some("background".into()))?;
        let start = Instant::now();
        let scan = loop {
            let scan = hangar_api::scan_status(&state, job.clone())?;
            if matches!(scan.state.as_str(), "completed" | "failed" | "cancelled") {
                break scan;
            }
            if start.elapsed() > Duration::from_secs(180) {
                hangar_api::scan_cancel(&state, job.clone())?;
                return Err("scan timeout".into());
            }
            thread::sleep(Duration::from_millis(100));
        };
        let projects = hangar_api::projects_list(&state)?;
        for project in projects {
            // The initial disposable catalog may contain demonstration projects.
            // Only the explicitly requested root belongs in this real-data corpus.
            let normalize = |p: &str| {
                p.replace('/', "\\")
                    .trim_start_matches("\\\\?\\")
                    .trim_end_matches('\\')
                    .to_lowercase()
            };
            if normalize(&project.path) != normalize(path) {
                continue;
            }
            let node = project.id;
            let tree = hangar_api::project_nav_tree(&state, project.id)?;
            let mut sample_nodes = Vec::new();
            fn collect(items: &[hangar_core::NavItem], nodes: &mut Vec<i64>) {
                for item in items {
                    if nodes.len() >= 3 {
                        return;
                    }
                    if !item.is_sensitive && item.protected_level.is_none() && !item.cloud_only {
                        if let Some(id) = item.node_id {
                            nodes.push(id);
                        }
                    }
                    collect(&item.children, nodes);
                }
            }
            collect(&tree, &mut sample_nodes);
            let samples: Vec<_> = sample_nodes.into_iter().map(|id| {
                match hangar_api::operation_plan_build(&state, id, "research-preview".into(), Some("background".into())) {
                    Ok(plan) => { let evidence=hangar_api::evidence_from_plan(&plan);
                        json!({"plan": plan, "evidence": evidence, "modelContext": evidence.model_context()}) },
                    Err(error) => json!({"nodeId":id,"error":error}),
                }
            }).collect();
            match hangar_api::operation_plan_build(
                &state,
                node,
                "research-preview".into(),
                Some("background".into()),
            ) {
                Ok(plan) => {
                    let evidence = hangar_api::evidence_from_plan(&plan);
                    evidence.validate()?;
                    rows.push(json!({"case": case, "scan": scan, "plan": plan, "inventoryTree": tree, "sampleReviews": samples,
                        "evidence": evidence, "modelContext": evidence.model_context(),
                        "evidenceFingerprint": evidence.fingerprint()}));
                }
                Err(error) => rows.push(json!({"case": case, "scan": scan, "error": error})),
            }
        }
        eprintln!("Exported {}", case["id"]);
    }
    serde_json::to_writer_pretty(
        output,
        &json!({"schema": "research-real-evidence/1",
        "readOnlySources": true, "disposableCatalog": true,
        "questions": hangar_intelligence::questions(), "results": rows}),
    )?;
    Ok(())
}

#[cfg(not(feature = "local_intelligence"))]
fn main() {
    eprintln!("Enable local_intelligence for this research helper.");
    std::process::exit(1);
}
