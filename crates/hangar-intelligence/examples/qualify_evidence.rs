//! Research-only real-evidence regression using the shipped GLiClass adapter.
#[cfg(feature = "onnx")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use hangar_intelligence::{onnx::Gliclass, packs};
    use std::{fs, io::Write, path::Path, time::Instant};
    let a: Vec<_> = std::env::args().skip(1).collect();
    if a.len() != 5 {
        return Err("usage: profile model-dir runtime-dir tasks.json output.jsonl".into());
    }
    let manifest = packs::catalog()
        .into_iter()
        .find(|m| m.profile == a[0])
        .ok_or("profile")?;
    let mut model = Gliclass::load(Path::new(&a[1]), Path::new(&a[2]), manifest)?;
    let tasks: Vec<serde_json::Value> = serde_json::from_slice(&fs::read(&a[3])?)?;
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&a[4])?;
    for task in tasks
        .into_iter()
        .filter(|t| t["suite"] == "real" && t["question"] != "deletion_review")
    {
        let labels: Vec<String> = serde_json::from_value(task["labels"].clone())?;
        let start = Instant::now();
        let result = model.classify(task["text"].as_str().ok_or("text")?, "", &labels);
        let row = match result {
            Ok(values) => {
                serde_json::json!({"task":task,"scores":labels.into_iter().zip(values).collect::<std::collections::BTreeMap<_,_>>(),"ms":start.elapsed().as_secs_f64()*1000.0,"mapping":"native GLiClass classification; instruction unused as in production"})
            }
            Err(error) => serde_json::json!({"task":task,"error":error}),
        };
        writeln!(out, "{}", serde_json::to_string(&row)?)?;
    }
    Ok(())
}
#[cfg(not(feature = "onnx"))]
fn main() {
    eprintln!("Enable onnx for this research helper.");
    std::process::exit(1);
}
