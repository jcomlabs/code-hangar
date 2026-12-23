//! Development-only, read-only evaluation harness. Never shipped as an app command.
use hangar_intelligence::{onnx::Gliclass, packs, questions};
use std::path::Path;
fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 4 {
        return Err("Usage: qualify <profile> <model-directory> <runtime-directory>".into());
    }
    let manifest = packs::catalog()
        .into_iter()
        .find(|m| m.profile == args[1])
        .ok_or("Unknown profile")?;
    let started = std::time::Instant::now();
    let mut model = Gliclass::load(Path::new(&args[2]), Path::new(&args[3]), manifest)?;
    eprintln!("Loaded in {} ms", started.elapsed().as_millis());
    let corpus: Vec<serde_json::Value> = serde_json::from_str(include_str!(
        "../../../fixtures/intelligence/corpus-v1.json"
    ))
    .map_err(|e| e.to_string())?;
    let mut results = Vec::new();
    for case in corpus {
        let started = std::time::Instant::now();
        let mut answers = Vec::new();
        for question in questions() {
            let scores = model.classify(case["text"].as_str().unwrap(), "", &question.labels)?;
            let mut order: Vec<usize> = (0..scores.len()).collect();
            order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
            let accepted = scores[order[0]] >= 0.8 && scores[order[0]] - scores[order[1]] >= 0.2;
            answers.push(serde_json::json!({"question":question.id,"value":if accepted { &question.labels[order[0]] } else {"unknown"},"scores":scores}));
        }
        results.push(serde_json::json!({"case":case,"answers":answers,"latencyMs":started.elapsed().as_millis()}));
    }
    println!("{}", serde_json::to_string_pretty(&results).unwrap());
    Ok(())
}
