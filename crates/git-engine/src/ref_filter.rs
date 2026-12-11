//! Visibility filter for tool-generated refs that look like ordinary refs
//! but aren't branches or tags.
//!
//! AI agents and other tooling write per-turn checkpoint refs (Orca uses
//! `refs/orca/checkpoints/<session>/turn-<id>`). Left unfiltered they show
//! up as extra tips in the graph walk and as decorations on commit rows,
//! even though the user never created a ref. The app-wide setting is
//! mirrored into an atomic (on/off) plus a list of glob patterns here, so
//! every ref-enumeration path can apply the same decision without threading
//! a flag through dozens of call sites.

use std::sync::OnceLock;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

static HIDE_REF_PATTERNS: AtomicBool = AtomicBool::new(true);
static PATTERNS: OnceLock<RwLock<Vec<String>>> = OnceLock::new();

/// Prefix pattern matching every tool that stores checkpoints under
/// `refs/<tool>/checkpoints/...`, plus the un-namespaced variant.
pub fn default_patterns() -> Vec<String> {
    vec![
        "refs/*/checkpoints/*".to_string(),
        "refs/checkpoints/*".to_string(),
    ]
}

fn patterns() -> &'static RwLock<Vec<String>> {
    PATTERNS.get_or_init(|| RwLock::new(default_patterns()))
}

/// Mirror the persisted on/off setting into the engine. Called at startup
/// and whenever the user toggles it.
pub fn set_hide_checkpoint_refs(hide: bool) {
    HIDE_REF_PATTERNS.store(hide, Ordering::Relaxed);
}

/// Current value of the on/off setting.
pub fn hide_checkpoint_refs() -> bool {
    HIDE_REF_PATTERNS.load(Ordering::Relaxed)
}

/// Mirror the persisted pattern list into the engine. Blank entries are
/// dropped; whitespace around patterns is trimmed.
pub fn set_hidden_ref_patterns(next: Vec<String>) {
    let cleaned: Vec<String> = next
        .into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    *patterns().write().unwrap_or_else(|e| e.into_inner()) = cleaned;
}

/// Snapshot of the active patterns (for the settings UI).
pub fn hidden_ref_patterns() -> Vec<String> {
    patterns()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

/// Glob matcher: `*` matches any run of characters (including `/`), `?`
/// matches one character, everything else is literal. Deliberately small —
/// ref names are short and this runs per ref on every graph walk.
fn matches_pattern(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = name.chars().collect();
    let mut dp = vec![false; s.len() + 1];
    dp[0] = true;
    for &c in &p {
        let mut next = vec![false; s.len() + 1];
        if c == '*' {
            next[0] = dp[0];
            for j in 1..=s.len() {
                next[j] = dp[j] || next[j - 1];
            }
        } else {
            for j in 1..=s.len() {
                if c == '?' || c == s[j - 1] {
                    next[j] = dp[j - 1];
                }
            }
        }
        dp = next;
    }
    dp[s.len()]
}

/// Whether a fully-qualified ref name should be skipped by enumeration.
pub fn is_hidden_ref(name: &str) -> bool {
    hide_checkpoint_refs()
        && patterns()
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|p| matches_pattern(p, name))
}

/// Serialises tests that flip the process-wide state.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_patterns_hide_orca_and_other_tool_checkpoints() {
        let _guard = TEST_LOCK.lock().unwrap();
        set_hide_checkpoint_refs(true);
        set_hidden_ref_patterns(default_patterns());

        assert!(is_hidden_ref(
            "refs/orca/checkpoints/session/turn-deadbeef"
        ));
        assert!(is_hidden_ref("refs/agent/checkpoints/123"));
        assert!(is_hidden_ref("refs/checkpoints/123"));
        assert!(!is_hidden_ref("refs/heads/main"));
        assert!(!is_hidden_ref("refs/tags/v1.0"));
        set_hidden_ref_patterns(default_patterns());
    }

    #[test]
    fn custom_star_and_question_patterns() {
        let _guard = TEST_LOCK.lock().unwrap();
        set_hide_checkpoint_refs(true);
        set_hidden_ref_patterns(vec!["refs/heads/tmp-*".into(), "refs/??/x".into()]);

        assert!(is_hidden_ref("refs/heads/tmp-experiment"));
        assert!(is_hidden_ref("refs/ab/x"));
        assert!(!is_hidden_ref("refs/heads/main"));
        assert!(!is_hidden_ref("refs/abc/x"));
        set_hidden_ref_patterns(default_patterns());
    }

    #[test]
    fn disabling_setting_keeps_all_refs_visible() {
        let _guard = TEST_LOCK.lock().unwrap();
        set_hide_checkpoint_refs(false);
        assert!(!is_hidden_ref(
            "refs/orca/checkpoints/session/turn-deadbeef"
        ));
        set_hide_checkpoint_refs(true);
    }
}
