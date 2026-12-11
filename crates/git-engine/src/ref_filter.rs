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

/// Prefix patterns matching every tool that stores checkpoints under
/// `refs/<tool>/checkpoints/...`, plus the un-namespaced variant.
/// `*` does not cross `/`, so the trailing segment uses `**`.
pub fn default_patterns() -> Vec<String> {
    vec![
        "refs/*/checkpoints/**".to_string(),
        "refs/checkpoints/**".to_string(),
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

/// Real refs that must never be hidden, no matter what patterns the user
/// enters. Losing the current branch, its upstream or tags from the graph is
/// never what "hide tool checkpoints" means.
fn is_real_ref(name: &str) -> bool {
    name == "HEAD"
        || name.starts_with("refs/heads/")
        || name.starts_with("refs/remotes/")
        || name.starts_with("refs/tags/")
        || name == "refs/stash"
        || name.starts_with("refs/notes/")
}

#[derive(Clone, Copy)]
enum Token {
    Char(char),
    Any,       // `?` — one character, not `/`
    Star,      // `*` — zero or more characters, not `/`
    DeepStar,  // `**` — zero or more characters, including `/`
}

fn tokenize(pattern: &str) -> Vec<Token> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if i + 1 < chars.len() && chars[i + 1] == '*' => {
                tokens.push(Token::DeepStar);
                // Collapse `***` into one recursive wildcard.
                while i < chars.len() && chars[i] == '*' {
                    i += 1;
                }
            }
            '*' => {
                tokens.push(Token::Star);
                i += 1;
            }
            '?' => {
                tokens.push(Token::Any);
                i += 1;
            }
            c => {
                tokens.push(Token::Char(c));
                i += 1;
            }
        }
    }
    tokens
}

/// Glob matcher with conventional path semantics: `*` and `?` never cross
/// `/`, `**` does. Ref names are short and this runs once per ref on each
/// graph walk, so a small DP is plenty — no extra dependency needed.
fn matches_pattern(pattern: &str, name: &str) -> bool {
    let tokens = tokenize(pattern);
    let s: Vec<char> = name.chars().collect();
    let mut dp = vec![vec![false; s.len() + 1]; tokens.len() + 1];
    dp[0][0] = true;

    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Star | Token::DeepStar => {
                dp[i + 1][0] = dp[i][0];
                for j in 1..=s.len() {
                    let can_consume = matches!(token, Token::DeepStar) || s[j - 1] != '/';
                    dp[i + 1][j] = dp[i][j] || (can_consume && dp[i + 1][j - 1]);
                }
            }
            Token::Any | Token::Char(_) => {
                for j in 1..=s.len() {
                    let ok = match token {
                        Token::Any => s[j - 1] != '/',
                        Token::Char(c) => s[j - 1] == *c,
                        _ => unreachable!(),
                    };
                    if ok {
                        dp[i + 1][j] = dp[i][j - 1];
                    }
                }
            }
        }
    }
    dp[tokens.len()][s.len()]
}

/// Whether a fully-qualified ref name should be skipped by enumeration.
pub fn is_hidden_ref(name: &str) -> bool {
    if !hide_checkpoint_refs() || is_real_ref(name) {
        return false;
    }
    patterns()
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
    fn real_refs_are_never_hidden_even_by_a_broad_pattern() {
        let _guard = TEST_LOCK.lock().unwrap();
        set_hide_checkpoint_refs(true);
        // The pattern the user typed in the screenshot. `*` no longer
        // crosses `/`, and real refs are protected regardless.
        set_hidden_ref_patterns(vec!["refs/*".into(), "refs/**".into()]);

        assert!(!is_hidden_ref("HEAD"));
        assert!(!is_hidden_ref("refs/heads/main"));
        assert!(!is_hidden_ref("refs/remotes/origin/main"));
        assert!(!is_hidden_ref("refs/tags/v1.0"));
        assert!(!is_hidden_ref("refs/stash"));
        assert!(is_hidden_ref("refs/orca/checkpoints/s/turn-1"));
        set_hidden_ref_patterns(default_patterns());
    }

    #[test]
    fn star_stays_in_segment_and_deep_star_crosses() {
        let _guard = TEST_LOCK.lock().unwrap();
        set_hide_checkpoint_refs(true);
        set_hidden_ref_patterns(vec!["refs/tmp-*".into(), "refs/deep/**".into()]);

        assert!(is_hidden_ref("refs/tmp-foo"));
        assert!(!is_hidden_ref("refs/tmp-foo/bar"));
        assert!(is_hidden_ref("refs/deep/a/b/c"));
        assert!(!is_hidden_ref("refs/other/a/b/c"));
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
