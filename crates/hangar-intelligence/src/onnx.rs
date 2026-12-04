//! CPU-only GLiClass inference. No fetch features, Python, HTTP or model tools.
use crate::{
    packs::{self, ModelPackManifest},
    questions, BackendResponse, DecisionBackend, EvidenceBundle, QuestionScores,
};
use ort::{session::Session, value::Tensor};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use tokenizers::Tokenizer;

pub struct Gliclass {
    session: Session,
    tokenizer: Tokenizer,
    manifest: ModelPackManifest,
}
fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}

impl Gliclass {
    pub fn load(
        directory: &Path,
        runtime: &Path,
        manifest: ModelPackManifest,
    ) -> Result<Self, String> {
        packs::verify_directory(directory, &manifest)?;
        for (name, expected) in [
            (
                "onnxruntime.dll",
                "7e39e2bdbba836d98071ef28620735ba36a47c554cf794585269aecc50fab0da",
            ),
            (
                "onnxruntime_providers_shared.dll",
                "b9b7ab9e2a8b08ee7ae4a7ac1c8bfd44a741f17ad8d0f764953140a57de0b796",
            ),
        ] {
            let path = runtime.join(name);
            packs::plain_path(&path)?;
            if packs::digest_file(&path)? != expected {
                return Err("Installed ONNX runtime failed verification.".into());
            }
        }
        let runtime = runtime.canonicalize().map_err(message)?;
        ort::init_from(runtime.join("onnxruntime.dll"))
            .map_err(message)?
            .with_telemetry(false)
            .commit();
        let session = Session::builder()
            .map_err(message)?
            .with_intra_threads(2)
            .map_err(message)?
            .with_inter_threads(1)
            .map_err(message)?
            .commit_from_file(directory.join("model.onnx"))
            .map_err(message)?;
        if session
            .inputs()
            .iter()
            .any(|i| !["input_ids", "attention_mask", "token_type_ids"].contains(&i.name()))
        {
            return Err(format!("Unsupported ONNX inputs: {:?}", session.inputs()));
        }
        let mut tokenizer =
            Tokenizer::from_file(directory.join("tokenizer.json")).map_err(message)?;
        tokenizer.with_truncation(None).map_err(message)?;
        tokenizer.with_padding(None);
        Ok(Self {
            session,
            tokenizer,
            manifest,
        })
    }

    pub fn classify(
        &mut self,
        text: &str,
        instruction: &str,
        labels: &[String],
    ) -> Result<Vec<f32>, String> {
        // Reference uni-encoder, prompt_first=false: text + labels + SEP + prompt.
        // Reject oversized input rather than silently truncating trailing label tokens.
        let text: String = text
            .chars()
            .map(|c| {
                if ['<', '>', '[', ']'].contains(&c) {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let input = format!(
            "{}{}<<SEP>>{}",
            text,
            labels
                .iter()
                .map(|l| format!("<<LABEL>>{l}"))
                .collect::<String>(),
            instruction
        );
        let encoding = self.tokenizer.encode(input, true).map_err(message)?;
        let count = encoding.len();
        if count > self.manifest.max_tokens {
            return Err("Evidence exceeds this model's token budget.".into());
        }
        let mut inputs = Vec::new();
        for outlet in self.session.inputs() {
            let data: Vec<i64> = match outlet.name() {
                "input_ids" => encoding.get_ids(),
                "attention_mask" => encoding.get_attention_mask(),
                "token_type_ids" => encoding.get_type_ids(),
                _ => return Err("Unsupported ONNX input.".into()),
            }
            .iter()
            .map(|v| i64::from(*v))
            .collect();
            inputs.push((
                outlet.name().to_string(),
                Tensor::from_array(([1, count], data)).map_err(message)?,
            ));
        }
        let output = self.session.run(inputs).map_err(message)?;
        if output.len() == 0 {
            return Err("Model produced no output.".to_string());
        }
        let (_, logits) = output[0].try_extract_tensor::<f32>().map_err(message)?;
        if logits.len() != labels.len() || logits.iter().any(|v| !v.is_finite()) {
            return Err("Invalid model output shape or values.".into());
        }
        let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let mut scores: Vec<f32> = logits.iter().map(|v| (v - max).exp()).collect();
        let sum: f32 = scores.iter().sum();
        for score in &mut scores {
            *score /= sum;
        }
        Ok(scores)
    }
}
impl DecisionBackend for Gliclass {
    fn evaluate(
        &mut self,
        evidence: &EvidenceBundle,
        cancel: &AtomicBool,
    ) -> Result<BackendResponse, String> {
        evidence.validate()?;
        let mut answers = Vec::new();
        for question in questions() {
            if cancel.load(Ordering::Relaxed) {
                return Err("Analysis cancelled.".into());
            }
            answers.push(QuestionScores {
                question_id: question.id,
                scores: self.classify(&evidence.model_context(), "", &question.labels)?,
            });
        }
        Ok(BackendResponse {
            evidence_fingerprint: evidence.fingerprint(),
            model_id: self.manifest.model_id.clone(),
            model_revision: self.manifest.revision.clone(),
            answers,
        })
    }
}
