#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExclusionReason {
    Process,
    WindowTitle,
}

#[derive(Clone, Debug)]
pub struct ExclusionRules {
    process_patterns: Vec<String>,
    title_patterns: Vec<String>,
}

impl ExclusionRules {
    pub fn new(process_patterns: &[String], title_patterns: &[String]) -> Self {
        Self {
            process_patterns: normalize_patterns(process_patterns),
            title_patterns: normalize_patterns(title_patterns),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.process_patterns.is_empty() && self.title_patterns.is_empty()
    }

    pub fn exclusion_reason(
        &self,
        process_path: &str,
        window_title: &str,
    ) -> Option<ExclusionReason> {
        let process_path = process_path.to_lowercase();
        if self
            .process_patterns
            .iter()
            .any(|pattern| process_path.contains(pattern))
        {
            return Some(ExclusionReason::Process);
        }

        let window_title = window_title.to_lowercase();
        if self
            .title_patterns
            .iter()
            .any(|pattern| window_title.contains(pattern))
        {
            return Some(ExclusionReason::WindowTitle);
        }

        None
    }
}

fn normalize_patterns(patterns: &[String]) -> Vec<String> {
    let mut normalized_patterns = Vec::new();
    for pattern in patterns {
        let normalized = pattern.replace('"', "").trim().to_lowercase();
        if !normalized.is_empty() && !normalized_patterns.contains(&normalized) {
            normalized_patterns.push(normalized);
        }
    }
    normalized_patterns
}
