const BUILT_IN_PROCESS_PATTERNS: [&str; 3] = ["mstsc.exe", "cyberpunk2077.exe", "vncviewer.exe"];
const REMOTE_DESKTOP_TITLE_PATTERN: &str = "- chrome 遠端桌面";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExclusionReason {
    Process,
    RemoteDesktopTitle,
}

#[derive(Clone, Debug)]
pub struct ExclusionRules {
    process_patterns: Vec<String>,
}

impl ExclusionRules {
    pub fn new(user_patterns: &[String]) -> Self {
        let mut process_patterns: Vec<String> = BUILT_IN_PROCESS_PATTERNS
            .iter()
            .map(|pattern| (*pattern).to_owned())
            .collect();

        for pattern in user_patterns {
            let normalized = pattern.replace('"', "").trim().to_lowercase();
            if !normalized.is_empty() && !process_patterns.contains(&normalized) {
                process_patterns.push(normalized);
            }
        }

        Self { process_patterns }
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

        if window_title
            .to_lowercase()
            .contains(REMOTE_DESKTOP_TITLE_PATTERN)
        {
            return Some(ExclusionReason::RemoteDesktopTitle);
        }

        None
    }
}
