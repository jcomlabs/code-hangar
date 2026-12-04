//! Offline, advisory interpretation. This crate never authorizes filesystem changes.
#[cfg(feature = "onnx")]
pub mod onnx;
pub mod packs;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

pub const SCHEMA: &str = "decision_evidence/1";
pub const POLICY_VERSION: &str = "advisory/1";
pub const QUESTION_VERSION: &str = "folder-questions/1";
pub const MAX_CONTEXT_BYTES: usize = 16 * 1024;
pub const ADVISORY_NOTICE: &str = "AI suggestions can be wrong. Dependencies outside the analysed scope may be unknown. Review the evidence before continuing.";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvidenceFact {
    pub id: String,
    pub source: String,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EvidenceBundle {
    pub schema: String,
    pub project_id: i64,
    pub target_node_id: i64,
    pub target_fingerprint: String,
    pub facts: Vec<EvidenceFact>,
    pub limitations: Vec<String>,
    pub blockers: Vec<String>,
    pub coverage_complete: bool,
    /// Computed by the host's existing plan rules, never supplied by a model.
    pub plan_eligible: bool,
}

impl EvidenceBundle {
    pub fn fingerprint(&self) -> String {
        blake3::hash(&serde_json::to_vec(self).expect("plain evidence is serializable"))
            .to_hex()
            .to_string()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema != SCHEMA
            || self.project_id <= 0
            || self.target_node_id <= 0
            || self.target_fingerprint.is_empty()
            || self.facts.len() > 64
            || serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > MAX_CONTEXT_BYTES
        {
            return Err("Evidence is invalid or exceeds the bounded context.".into());
        }
        let mut ids = std::collections::HashSet::new();
        for fact in &self.facts {
            if fact.id.is_empty() || !ids.insert(&fact.id) || fact.source.is_empty() {
                return Err("Evidence provenance is missing or duplicated.".into());
            }
        }
        Ok(())
    }

    pub fn model_context(&self) -> String {
        self.facts
            .iter()
            .map(|f| format!("{}: {}", f.source, f.text))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Question {
    pub id: String,
    pub instruction: String,
    pub labels: Vec<String>,
}

pub fn questions() -> Vec<Question> {
    [
        ("folder_role", "Classify the likely purpose of this folder from the supplied evidence.",
         &["source code", "generated build output", "dependency cache", "original user data", "model asset", "mixed content", "unknown"][..]),
        ("original_work", "Does the evidence indicate original or manually modified work that should be preserved?",
         &["original work present", "no original work indicated", "unknown"][..]),
        ("regenerability", "Does the supplied evidence support the claim that the contents can be regenerated?",
         &["regeneration supported", "regeneration unsupported", "unknown"][..]),
    ].into_iter().map(|(id, instruction, labels)| Question {
        id: id.into(), instruction: instruction.into(), labels: labels.iter().map(|s| (*s).into()).collect(),
    }).collect()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestionScores {
    pub question_id: String,
    /// Relative label scores. They are not probabilities that deletion is safe.
    pub scores: Vec<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BackendResponse {
    pub evidence_fingerprint: String,
    pub model_id: String,
    pub model_revision: String,
    pub answers: Vec<QuestionScores>,
}

pub trait DecisionBackend {
    fn capabilities(&self) -> Vec<String> {
        questions().into_iter().map(|q| q.id).collect()
    }
    fn evaluate(
        &mut self,
        evidence: &EvidenceBundle,
        cancel: &AtomicBool,
    ) -> Result<BackendResponse, String>;
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Calibration {
    pub minimum_score: f32,
    pub minimum_margin: f32,
    pub qualified: bool,
    pub evaluation_id: String,
}

impl Default for Calibration {
    fn default() -> Self {
        Self {
            minimum_score: 0.8,
            minimum_margin: 0.2,
            qualified: false,
            evaluation_id: String::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum NextAction {
    Keep,
    Inspect,
    ReviewReversiblePlan,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Interpretation {
    pub question_id: String,
    pub value: String,
    pub state: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DecisionAssessment {
    pub evidence_fingerprint: String,
    pub policy_version: String,
    pub question_version: String,
    pub state: String,
    pub model_id: Option<String>,
    pub model_revision: Option<String>,
    pub facts: Vec<EvidenceFact>,
    pub interpretations: Vec<Interpretation>,
    pub limitations: Vec<String>,
    pub blockers: Vec<String>,
    pub next_action: NextAction,
    pub notice: String,
}

pub fn assess(
    evidence: &EvidenceBundle,
    response: Result<BackendResponse, String>,
    calibration: &Calibration,
    cancel: &AtomicBool,
) -> DecisionAssessment {
    let mut result = DecisionAssessment {
        evidence_fingerprint: evidence.fingerprint(),
        policy_version: POLICY_VERSION.into(),
        question_version: QUESTION_VERSION.into(),
        state: "unavailable".into(),
        model_id: None,
        model_revision: None,
        facts: evidence.facts.clone(),
        interpretations: Vec::new(),
        limitations: evidence.limitations.clone(),
        blockers: evidence.blockers.clone(),
        next_action: NextAction::Inspect,
        notice: ADVISORY_NOTICE.into(),
    };
    if !evidence.blockers.is_empty() {
        result.next_action = NextAction::Keep;
    }
    let fail = |result: &mut DecisionAssessment, message: &str| {
        result.limitations.push(message.into());
    };
    if cancel.load(Ordering::Relaxed) {
        result.state = "cancelled".into();
        return result;
    }
    if evidence.validate().is_err() {
        fail(&mut result, "The evidence could not be validated.");
        return result;
    }
    if !calibration.qualified
        || calibration.evaluation_id.is_empty()
        || !calibration.minimum_score.is_finite()
        || !(0.0..=1.0).contains(&calibration.minimum_score)
        || !calibration.minimum_margin.is_finite()
        || !(0.0..=1.0).contains(&calibration.minimum_margin)
    {
        fail(
            &mut result,
            "This model configuration has not passed the Code Hangar evaluation.",
        );
        return result;
    }
    let response = match response {
        Ok(value) => value,
        Err(_) => {
            fail(
                &mut result,
                "The analysis backend is unavailable. Local facts remain usable.",
            );
            return result;
        }
    };
    if response.evidence_fingerprint != result.evidence_fingerprint
        || response.model_id.is_empty()
        || response.model_revision.is_empty()
    {
        fail(
            &mut result,
            "The model response is stale or lacks a model identity.",
        );
        return result;
    }
    let questions = questions();
    if response.answers.len() != questions.len() {
        fail(&mut result, "The model returned an incomplete response.");
        return result;
    }
    for question in &questions {
        let answers = response
            .answers
            .iter()
            .filter(|a| a.question_id == question.id)
            .collect::<Vec<_>>();
        if answers.len() != 1 || answers[0].scores.len() != question.labels.len() {
            fail(
                &mut result,
                "The model returned an invalid question or label set.",
            );
            result.interpretations.clear();
            return result;
        }
        let scores = &answers[0].scores;
        if scores
            .iter()
            .any(|s| !s.is_finite() || !(0.0..=1.0).contains(s))
            || (scores.iter().sum::<f32>() - 1.0).abs() > 0.01
        {
            fail(&mut result, "The model returned invalid relative scores.");
            result.interpretations.clear();
            return result;
        }
        let mut ranked = scores.iter().enumerate().collect::<Vec<_>>();
        ranked.sort_by(|a, b| b.1.total_cmp(a.1));
        let accepted = *ranked[0].1 >= calibration.minimum_score
            && ranked[0].1 - ranked[1].1 >= calibration.minimum_margin;
        let value = if accepted {
            question.labels[ranked[0].0].clone()
        } else {
            "unknown".into()
        };
        result.interpretations.push(Interpretation {
            question_id: question.id.clone(),
            state: if value == "unknown" { "unknown" } else { "ok" }.into(),
            value,
        });
    }
    result.model_id = Some(response.model_id);
    result.model_revision = Some(response.model_revision);
    result.state = "completed".into();
    let values = result
        .interpretations
        .iter()
        .map(|a| a.value.as_str())
        .collect::<Vec<_>>();
    if values.contains(&"original work present")
        || matches!(
            values[0],
            "source code" | "original user data" | "model asset" | "mixed content"
        )
    {
        result.next_action = NextAction::Keep;
        if values[2] == "regeneration supported" {
            result.state = "unavailable".into();
            result.interpretations.clear();
            result.limitations.push("The model returned conflicting preservation and regeneration signals. Inspect the facts manually.".into());
        }
    } else if evidence.plan_eligible
        && evidence.coverage_complete
        && evidence.blockers.is_empty()
        && matches!(values[0], "generated build output" | "dependency cache")
        && values[1] == "no original work indicated"
        && values[2] == "regeneration supported"
    {
        result.next_action = NextAction::ReviewReversiblePlan;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn evidence() -> EvidenceBundle {
        EvidenceBundle {
            schema: SCHEMA.into(),
            project_id: 1,
            target_node_id: 2,
            target_fingerprint: "snapshot".into(),
            facts: vec![EvidenceFact {
                id: "inventory".into(),
                source: "scanner".into(),
                text: "Generated cache".into(),
            }],
            blockers: vec![],
            limitations: vec![],
            coverage_complete: true,
            plan_eligible: true,
        }
    }
    fn response(e: &EvidenceBundle) -> BackendResponse {
        BackendResponse {
            evidence_fingerprint: e.fingerprint(),
            model_id: "fixture".into(),
            model_revision: "1".into(),
            answers: questions()
                .into_iter()
                .zip([2, 1, 0])
                .map(|(q, index)| {
                    let mut scores = vec![0.0; q.labels.len()];
                    scores[index] = 1.0;
                    QuestionScores {
                        question_id: q.id,
                        scores,
                    }
                })
                .collect(),
        }
    }
    fn calibration() -> Calibration {
        Calibration {
            qualified: true,
            evaluation_id: "synthetic-test-only".into(),
            ..Calibration::default()
        }
    }
    #[test]
    fn favourable_model_never_overrides_a_blocker_or_incomplete_evidence() {
        for (eligible, complete, blocked) in [
            (false, true, false),
            (true, false, false),
            (true, true, true),
        ] {
            let mut e = evidence();
            e.plan_eligible = eligible;
            e.coverage_complete = complete;
            if blocked {
                e.blockers.push("shared object".into());
            }
            assert_ne!(
                assess(
                    &e,
                    Ok(response(&e)),
                    &calibration(),
                    &AtomicBool::new(false)
                )
                .next_action,
                NextAction::ReviewReversiblePlan
            );
        }
    }
    #[test]
    fn malformed_stale_cancelled_and_unqualified_results_are_not_advice() {
        let e = evidence();
        let mut invalid = response(&e);
        invalid.answers[0].scores[0] = f32::NAN;
        let mut stale = response(&e);
        stale.evidence_fingerprint = "old".into();
        for output in [Ok(invalid), Ok(stale), Err("backend crashed".into())] {
            let a = assess(&e, output, &calibration(), &AtomicBool::new(false));
            assert_eq!(a.state, "unavailable");
            assert_eq!(a.next_action, NextAction::Inspect);
        }
        assert_eq!(
            assess(
                &e,
                Ok(response(&e)),
                &Calibration::default(),
                &AtomicBool::new(false)
            )
            .state,
            "unavailable"
        );
        assert_eq!(
            assess(&e, Ok(response(&e)), &calibration(), &AtomicBool::new(true)).state,
            "cancelled"
        );
    }
    #[test]
    fn only_existing_eligibility_can_lead_to_a_human_review() {
        let e = evidence();
        assert_eq!(
            assess(
                &e,
                Ok(response(&e)),
                &calibration(),
                &AtomicBool::new(false)
            )
            .next_action,
            NextAction::ReviewReversiblePlan
        );
        let mut r = response(&e);
        r.answers[1].scores = vec![1.0, 0.0, 0.0];
        assert_eq!(
            assess(&e, Ok(r), &calibration(), &AtomicBool::new(false)).next_action,
            NextAction::Keep
        );
    }
}
