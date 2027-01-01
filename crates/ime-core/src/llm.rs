use ime_protocol::CtxId;

#[derive(Debug, Clone, PartialEq)]
pub struct CompletionHint {
    pub rest: String,
    pub conf: f32,
}

/// A syllable whose keys also spell an English name, shown both ways.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub chinese: String,
    pub english: String,
}

/// Relation between the current screen and a fresh decode of the keys.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ShownCandidate {
    #[default]
    Unreviewed,
    Ranked(usize),
    Missing,
}

impl ShownCandidate {
    pub fn index(self) -> Option<usize> {
        match self {
            Self::Unreviewed => Some(0),
            Self::Ranked(i) => Some(i),
            Self::Missing => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LlmJob {
    pub ctx: CtxId,
    pub generation: u64,
    pub context: String,
    /// Editor suffix used only for comparing alternatives, never for output.
    pub right_context: String,
    /// Candidate zero is the baseline that the others have to beat.
    pub candidates: Vec<String>,
    pub shown: ShownCandidate,
    pub costs: Vec<Option<f32>>,
    /// Indices whose dictionary word boundaries differ from candidate zero.
    pub resegmented: Vec<usize>,
    /// Start of optional model-expanded paths, after the ordinary batch.
    pub guided_start: Option<std::num::NonZeroUsize>,
    pub splits: Vec<Vec<String>>,
    pub want_prediction: bool,
    pub completion: Option<CompletionHint>,
    pub reading: Option<Reading>,
}

impl LlmJob {
    pub fn priming(ctx: CtxId, generation: u64, context: String) -> Self {
        LlmJob {
            ctx,
            generation,
            context,
            right_context: String::new(),
            candidates: vec![String::new()],
            shown: Default::default(),
            costs: vec![None],
            resegmented: Vec::new(),
            guided_start: None,
            splits: Vec::new(),
            want_prediction: false,
            completion: None,
            reading: None,
        }
    }

    pub fn is_priming(&self) -> bool {
        !self.want_prediction
            && self.completion.is_none()
            && !self.candidates.is_empty()
            && self.candidates.iter().all(String::is_empty)
    }

    pub fn ordinary_len(&self) -> usize {
        let n = self.candidates.len();
        self.guided_start.map_or(n, |i| i.get().min(n))
    }

    pub fn cost(&self, i: usize) -> Option<f32> {
        self.costs.get(i).copied().flatten()
    }

    pub fn split(&self, i: usize) -> &[String] {
        self.splits.get(i).map_or(&[], Vec::as_slice)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmResult {
    pub ctx: CtxId,
    pub generation: u64,
    pub best: Option<usize>,
    pub keep: Vec<bool>,
    pub ghost: Option<String>,
    pub ghost_breaks: Vec<usize>,
    /// The model reads the job's `reading` as English.
    pub english: bool,
}

impl LlmResult {
    pub fn empty(job: &LlmJob) -> Self {
        LlmResult {
            ctx: job.ctx,
            generation: job.generation,
            best: None,
            keep: Vec::new(),
            ghost: None,
            ghost_breaks: Vec::new(),
            english: false,
        }
    }

    pub fn is_for(&self, job: &LlmJob) -> bool {
        self.ctx == job.ctx && self.generation == job.generation
    }

    pub fn best_in<'a>(&self, job: &'a LlmJob) -> Option<&'a str> {
        if !self.is_for(job) {
            return None;
        }
        job.candidates.get(self.best?).map(String::as_str)
    }

    pub fn ghost_for(&self, job: &LlmJob) -> Option<&str> {
        if !self.is_for(job) || !job.want_prediction {
            return None;
        }
        self.ghost.as_deref().filter(|g| !g.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> LlmJob {
        LlmJob {
            ctx: 7,
            generation: 3,
            context: "今天天氣".into(),
            right_context: String::new(),
            candidates: vec!["很好".into(), "很糟".into()],
            shown: Default::default(),
            costs: vec![],
            resegmented: Vec::new(),
            guided_start: None,
            splits: vec![],
            want_prediction: true,
            completion: None,
            reading: None,
        }
    }

    fn result(best: Option<usize>, ghost: Option<&str>) -> LlmResult {
        LlmResult {
            best,
            ghost: ghost.map(str::to_owned),
            ..LlmResult::empty(&job())
        }
    }

    #[test]
    fn empty_matches_job_and_changes_nothing() {
        let j = job();
        let r = LlmResult::empty(&j);
        assert!(r.is_for(&j));
        assert_eq!(r.best_in(&j), None);
        assert_eq!(r.ghost_for(&j), None);
    }

    #[test]
    fn is_for_requires_same_ctx_and_generation() {
        let j = job();
        let r = LlmResult::empty(&j);
        assert!(!r.is_for(&LlmJob { ctx: 8, ..job() }));
        assert!(!r.is_for(&LlmJob {
            generation: 4,
            ..job()
        }));
    }

    #[test]
    fn best_in_returns_selected_candidate() {
        let j = job();
        assert_eq!(result(Some(1), None).best_in(&j), Some("很糟"));
    }

    #[test]
    fn best_in_rejects_out_of_range_index() {
        assert_eq!(result(Some(2), None).best_in(&job()), None);
    }

    #[test]
    fn stale_result_is_ignored() {
        let newer = LlmJob {
            generation: 4,
            ..job()
        };
        let r = result(Some(0), Some("，適合出門"));
        assert_eq!(r.best_in(&newer), None);
        assert_eq!(r.ghost_for(&newer), None);
    }

    #[test]
    fn ghost_requires_prediction_request_and_non_empty_text() {
        let j = job();
        assert_eq!(
            result(None, Some("，適合出門")).ghost_for(&j),
            Some("，適合出門")
        );
        assert_eq!(result(None, Some("")).ghost_for(&j), None);

        let no_prediction = LlmJob {
            want_prediction: false,
            ..job()
        };
        assert_eq!(
            result(None, Some("，適合出門")).ghost_for(&no_prediction),
            None
        );
    }
}
