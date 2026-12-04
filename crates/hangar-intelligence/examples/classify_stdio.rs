//! Research classifier bridge; data-only requests, no filesystem commands.
#[cfg(feature = "onnx")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        io::{self, BufRead, Write},
        path::Path,
    };
    let a: Vec<_> = std::env::args().skip(1).collect();
    if a.len() != 3 {
        return Err("profile model-dir runtime-dir".into());
    }
    let manifest = hangar_intelligence::packs::catalog()
        .into_iter()
        .find(|m| m.profile == a[0])
        .ok_or("unknown profile")?;
    let mut model =
        hangar_intelligence::onnx::Gliclass::load(Path::new(&a[1]), Path::new(&a[2]), manifest)?;
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.len() > 65536 {
            return Err("request too large".into());
        }
        let req: serde_json::Value = serde_json::from_str(&line)?;
        let labels: Vec<String> = serde_json::from_value(req["labels"].clone())?;
        let text = req["text"].as_str().ok_or("text")?;
        let result = match model.classify(text, "", &labels) {
            Ok(scores) => {
                serde_json::json!({"scores": labels.into_iter().zip(scores).collect::<std::collections::BTreeMap<_,_>>()})
            }
            Err(e) => serde_json::json!({"error":e}),
        };
        println!("{}", result);
        io::stdout().flush()?;
    }
    Ok(())
}
#[cfg(not(feature = "onnx"))]
fn main() {
    eprintln!("Enable onnx");
    std::process::exit(1);
}
