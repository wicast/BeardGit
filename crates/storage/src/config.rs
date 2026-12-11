//! Application configuration persisted as a JSON file.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::StorageError;

fn default_theme() -> String {
    "beardgit-dark".to_string()
}

fn default_theme_auto() -> bool {
    true
}

fn default_auto_check_updates() -> bool {
    true
}

fn default_diff_line_wrapping() -> bool {
    true
}

fn default_diff_char_level() -> bool {
    true
}

/// Orca writes a checkpoint ref per conversation turn under
/// `refs/orca/checkpoints/`. Hidden by default — they are neither
/// branches nor tags, but they otherwise pollute the graph and commit
/// decorations.
fn default_hide_checkpoint_refs() -> bool {
    true
}

/// Default ref patterns to hide: any tool's checkpoint namespace, not
/// just Orca's. `*` matches any characters, `?` matches one.
fn default_hidden_ref_patterns() -> Vec<String> {
    vec![
        "refs/*/checkpoints/**".to_string(),
        "refs/checkpoints/**".to_string(),
    ]
}

/// Default file-log verbosity. See [`crate::logging::LOG_LEVELS`] for the
/// accepted values.
fn default_log_level() -> String {
    "info".to_string()
}

fn default_locale() -> String {
    "en-US".to_string()
}

fn default_ui_scale() -> u32 {
    100
}

fn default_ai_background_concurrency_cap() -> u32 {
    3
}

/// Default cap on in-flight HTTP requests to the OpenAI-compatible
/// endpoint. Headless actions (commit message, review, PR description)
/// are cheap to trigger from several open projects at once, so this
/// keeps a burst from turning into N parallel completions against a
/// (usually single-GPU) Ollama box or a rate-limited hosted endpoint.
/// Requests past the cap queue instead of failing.
pub fn default_ai_api_concurrency_cap() -> u32 {
    3
}

/// Default endpoint for the OpenAI-compatible provider: a local Ollama
/// server. Users point it at any chat-completions-compatible base URL.
fn default_openai_base_url() -> String {
    "http://localhost:11434/v1".to_string()
}

/// Master switch for the AI subsystem. Default `true` so existing
/// installations keep their current behaviour; users who don't use any
/// AI provider can turn every AI surface (and the startup provider
/// probes) off in Settings → AI.
fn default_ai_enabled() -> bool {
    true
}

/// Default editor-preferences value used by `serde(default = …)` so old
/// config files (written before the editor preferences existed) load
/// cleanly with the canonical defaults filled in.
pub fn default_editor_preferences() -> EditorPreferences {
    EditorPreferences::default()
}

/// Default for [`EditorPreferences::snippets`]. ON — tab-completable
/// templates are an opt-out feature; users typing `fn<Tab>` expect the
/// snippet to fire.
fn default_snippets() -> bool {
    true
}

/// Default for [`EditorPreferences::keyword_completion`]. ON — keyword
/// suggestions complement `completeAnyWord` and add the language's
/// reserved words to the popup with the right icon.
fn default_keyword_completion() -> bool {
    true
}

/// Default for [`EditorPreferences::json_lint`]. ON — `.json` files are
/// a common editing target; surfacing a parse error before save is a
/// pure win and the linter has zero cost on non-`.json` buffers.
fn default_json_lint() -> bool {
    true
}

/// Default for [`EditorPreferences::color_picker`]. ON — only renders
/// inline pickers when the cursor is on a CSS color literal so it's
/// invisible elsewhere.
fn default_color_picker() -> bool {
    true
}

/// Default for [`EditorPreferences::indent_guides`]. OFF — opinionated
/// default, the user can opt in. Some users find the vertical lines
/// noisy.
fn default_indent_guides() -> bool {
    false
}

/// User-tunable preferences for the in-app mini editor.
///
/// All extension toggles default to the values most users expect from a
/// modern code editor (most ON; rectangular-selection / crosshair OFF
/// because they're niche). `respect_gitignore_in_tree` defaults to `true`,
/// which is a tidier first listing rather than a fix for anything: the
/// tree used to walk the whole working directory under a cap, so build
/// output really did crowd it out, but it now lists one level at a time
/// and there is no budget left to crowd. The toggle is one click away in
/// Settings → Editor for the case where the file being edited is itself
/// gitignored.
///
/// The flip reaches new installs only. This field carries no
/// `#[serde(default)]`, and `AppConfig::editor_preferences` has a
/// struct-level default, so any `settings.json` that already has an
/// `editor_preferences` object keeps its stored `false`. That is
/// deliberate: a stored value is indistinguishable from a deliberate
/// choice, and this is not worth overriding one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EditorPreferences {
    // --- Toggleable CodeMirror extensions ---
    /// Show the autocomplete popup as the user types.
    pub autocomplete: bool,
    /// Auto-close brackets / quotes when typing the opening character.
    pub close_brackets: bool,
    /// Highlight the matching bracket of the bracket under the cursor.
    pub bracket_matching: bool,
    /// Highlight the line the cursor is currently on.
    pub highlight_active_line: bool,
    /// Highlight every other occurrence of the current selection.
    pub highlight_selection_matches: bool,
    /// Render a fold gutter so users can collapse code regions.
    pub fold_gutter: bool,
    /// Auto-indent on Enter / closing tag.
    pub indent_on_input: bool,
    /// Soft-wrap long lines (no horizontal scroll).
    pub line_wrapping: bool,
    /// Allow rectangular (column) selections with Alt+drag.
    pub rectangular_selection: bool,
    /// Render a crosshair cursor while Alt is held (pairs with rectangular selection).
    pub crosshair_cursor: bool,
    /// Render vertical indentation guides marking each indent depth.
    /// Default `false` — opinionated (some users find them noisy).
    #[serde(default = "default_indent_guides")]
    pub indent_guides: bool,
    // --- Smart editing (per-language helpers, no LSP) ---
    /// Tab-completable code snippets for the active language
    /// (`fn` → function skeleton, `match` → match arm scaffold, …).
    #[serde(default = "default_snippets")]
    pub snippets: bool,
    /// Suggest the active language's reserved words alongside the buffer
    /// matches contributed by `completeAnyWord`.
    #[serde(default = "default_keyword_completion")]
    pub keyword_completion: bool,
    /// Lint `.json` buffers with native `JSON.parse` plus a few schema
    /// rules for `package.json` / `tsconfig.json` / Requests env files.
    #[serde(default = "default_json_lint")]
    pub json_lint: bool,
    /// Inline color picker for `#hex` / `rgb(…)` / `hsl(…)` literals
    /// (mostly useful in CSS / SCSS).
    #[serde(default = "default_color_picker")]
    pub color_picker: bool,
    // --- Behavior ---
    /// Number of spaces (or visual width of a tab) per indentation level. Clamped 1..=8.
    pub tab_size: u8,
    /// When true, the editor inserts tab characters; otherwise spaces.
    pub indent_with_tabs: bool,
    /// When true, the file tree hides paths matched by `.gitignore`. Default `true`.
    pub respect_gitignore_in_tree: bool,
    /// When true, the file tree expands to and highlights the file in the
    /// active editor tab. Default `true`.
    #[serde(default = "default_reveal_active_file_in_tree")]
    pub reveal_active_file_in_tree: bool,
    /// File-size threshold (KB) above which the editor warns before opening. Clamped 1..=2048.
    pub large_file_warning_kb: u32,
}

/// Following the active tab in the tree is what every IDE does by default;
/// the toggle exists for users who arrange the tree by hand.
fn default_reveal_active_file_in_tree() -> bool {
    true
}

impl Default for EditorPreferences {
    fn default() -> Self {
        Self {
            autocomplete: true,
            close_brackets: true,
            bracket_matching: true,
            highlight_active_line: true,
            highlight_selection_matches: true,
            fold_gutter: true,
            indent_on_input: true,
            line_wrapping: true,
            rectangular_selection: false,
            crosshair_cursor: false,
            indent_guides: default_indent_guides(),
            snippets: default_snippets(),
            keyword_completion: default_keyword_completion(),
            json_lint: default_json_lint(),
            color_picker: default_color_picker(),
            tab_size: 2,
            indent_with_tabs: false,
            respect_gitignore_in_tree: true,
            reveal_active_file_in_tree: default_reveal_active_file_in_tree(),
            large_file_warning_kb: 256,
        }
    }
}

/// Canonical order of the Navigation sidebar items. Kept in lockstep with
/// the `DEFAULT_ORDER` constant on the frontend (`src/lib/utils/applyLayout.ts`).
/// When a new nav item ships, append its id here — existing user layouts
/// pick it up via the `applyLayout` tail-merge so nothing is silently dropped.
fn default_sidebar_nav_order() -> Vec<String> {
    vec![
        "graph",
        "changes",
        "editor",
        "branches",
        "tags",
        "stashes",
        "worktrees",
        "reflog",
        "bisect",
        "submodules",
        "ai-config",
        "ai-sessions",
        "requests",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

/// Persisted provider connection info for auto-reconnect on startup.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedProvider {
    /// Provider type: `"gitlab"` or `"github"`.
    pub kind: String,
    /// Base URL of the provider instance.
    pub instance_url: String,
}

/// Persisted graph column configuration (visibility + width).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphColumnConfig {
    /// Column identifier (e.g. "author", "date", "email", "sha").
    pub id: String,
    /// Column pixel width.
    pub width: u32,
    /// Whether the column is visible.
    pub visible: bool,
}

/// Connection settings for the OpenAI-compatible provider
/// (`AiProviderKind::OpenAi`) — any server exposing an
/// OpenAI-style `POST {base_url}/chat/completions` endpoint.
///
/// Typical setup: a local [Ollama](https://ollama.com) server with its
/// default base URL and no API key. Serves headless actions only (commit
/// message generation, code review, PR description); interactive terminals
/// and background worktree runs need a CLI agent binary and are not
/// available for this kind.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OpenAiConfig {
    /// Base URL of the chat-completions API, e.g.
    /// `http://localhost:11434/v1` (Ollama's default). The request path
    /// `/chat/completions` is appended verbatim — include the `/v1`
    /// segment when the server requires it.
    #[serde(default = "default_openai_base_url")]
    pub base_url: String,
    /// Bearer token sent as `Authorization: Bearer <api_key>`. Empty means
    /// no Authorization header at all (local servers like Ollama don't
    /// require one). Stored in plaintext like the rest of AppConfig — the
    /// same trade-off forge tokens already make.
    #[serde(default)]
    pub api_key: String,
    /// Model identifier sent in the request body (e.g. `llama3.1`,
    /// `qwen2.5-coder:32b`). Empty lets the server pick its default.
    #[serde(default)]
    pub model: String,
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            base_url: default_openai_base_url(),
            api_key: String::new(),
            model: String::new(),
        }
    }
}

/// Persistent application settings stored in `~/.config/beardgit/settings.json`.
///
/// ## Migration
///
/// Previous versions stored provider info differently:
/// - Plan 5 format: `provider_kind` + `provider_instance_url` (single provider)
/// - Pre-Plan 5: `gitlab_instance_url` (GitLab only)
///
/// [`AppConfig::load`] automatically migrates both old formats into the
/// `providers` vec on read. Legacy fields are never written back.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Active theme name (defaults to `"beardgit-dark"`).
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Whether the app should automatically switch between light/dark themes
    /// based on the OS appearance setting.
    #[serde(default = "default_theme_auto")]
    pub theme_auto: bool,
    /// BCP 47 locale tag for the UI language (e.g. `"en-US"`, `"es-ES"`).
    #[serde(default = "default_locale")]
    pub locale: String,
    /// List of recently opened repository paths.
    #[serde(default)]
    pub recent_repos: Vec<String>,
    /// Authenticated providers to auto-reconnect on startup.
    #[serde(default)]
    pub providers: Vec<SavedProvider>,
    /// Command used to open files in an external editor (e.g. `"code"` or `"nvim"`).
    #[serde(default)]
    pub external_editor: Option<String>,
    /// Persisted window width in logical pixels.
    #[serde(default)]
    pub window_width: Option<u32>,
    /// Persisted window height in logical pixels.
    #[serde(default)]
    pub window_height: Option<u32>,
    /// Persisted window X position in logical pixels.
    #[serde(default)]
    pub window_x: Option<i32>,
    /// Persisted window Y position in logical pixels.
    #[serde(default)]
    pub window_y: Option<i32>,
    /// Whether the window was maximized when last closed.
    #[serde(default)]
    pub window_maximized: bool,
    /// Number of OS windows that were open when geometry was last saved.
    /// Restore is skipped when the current window count differs — e.g. the
    /// user launched with a different multi-window layout than last time.
    #[serde(default)]
    pub window_count: Option<u32>,

    /// Paths of currently open projects (persisted across restarts).
    #[serde(default)]
    pub open_projects: Vec<String>,

    /// Index into `open_projects` for the last active tab.
    #[serde(default)]
    pub active_project_index: Option<usize>,

    /// UI scale percentage (80–150). Defaults to 100.
    #[serde(default = "default_ui_scale")]
    pub ui_scale: u32,

    /// Persisted graph column layout (visibility and widths).
    #[serde(default)]
    pub graph_columns: Vec<GraphColumnConfig>,

    /// Whether the sidebar is collapsed to icon-only mode.
    #[serde(default)]
    pub sidebar_collapsed: bool,

    /// Persisted order of the Navigation sidebar items (by id). New ids
    /// not present here are appended at the end by the frontend's
    /// `applyLayout` helper.
    #[serde(default = "default_sidebar_nav_order")]
    pub sidebar_nav_order: Vec<String>,

    /// Ids of Navigation sidebar items the user has chosen to hide.
    #[serde(default)]
    pub sidebar_nav_hidden: Vec<String>,

    /// Master switch for the whole AI subsystem (providers, sessions,
    /// headless actions, background runs). When `false` the frontend hides
    /// every AI surface and the backend short-circuits provider detection
    /// so no AI binaries are probed or spawned. Default `true`.
    #[serde(default = "default_ai_enabled")]
    pub ai_enabled: bool,

    /// Preferred AI provider kind (e.g. `"claude_code"`, `"codex"`, `"open_code"`).
    /// `None` means "use first detected".
    #[serde(default)]
    pub preferred_ai_provider: Option<String>,

    /// Connection settings for the OpenAI-compatible HTTP provider
    /// (`"open_ai"`). Defaults describe a local Ollama server.
    #[serde(default)]
    pub openai_config: OpenAiConfig,

    /// Maximum number of OpenAI-compatible HTTP requests that may be in
    /// flight at once. Every headless action routed to the `open_ai`
    /// provider (commit message / review / analysis / PR description)
    /// takes one slot and queues when the cap is reached. Minimum: 1.
    #[serde(default = "default_ai_api_concurrency_cap")]
    pub ai_api_concurrency_cap: u32,

    /// Override for where AI background worktrees get created. When `None`,
    /// defaults to `<repo>/.beardgit/ai-worktrees`. Can be absolute or
    /// repo-relative. The coordinator creates parent directories as needed.
    #[serde(default)]
    pub ai_worktree_root: Option<String>,

    /// Maximum number of concurrent AI background runs. Runs spawned past the
    /// cap are queued and dispatched when a slot frees. Minimum: 1.
    #[serde(default = "default_ai_background_concurrency_cap")]
    pub ai_background_concurrency_cap: u32,

    /// When true, pass the provider's permission-skip flag to headless AI
    /// runs (e.g. Claude Code's `--dangerously-skip-permissions`). Default
    /// `false` — users opt in explicitly because skipping permissions means
    /// the agent can edit any file under the worktree without prompting.
    #[serde(default)]
    pub ai_prompt_auto_accept: bool,

    /// When true, silently probe the updater endpoint on app startup and
    /// surface a toast if a new version is available. Default `true` so
    /// users get updates out of the box; they can disable the probe in
    /// Settings → Updates.
    #[serde(default = "default_auto_check_updates")]
    pub auto_check_updates: bool,

    /// When true, the CodeMirror diff viewer renders spaces and tabs as
    /// visible glyphs (`·` / `→`). Useful for spotting whitespace-only
    /// changes — a removed tab or trailing-space tweak otherwise looks
    /// identical to the original line. Default `false` to avoid noise on
    /// the common case of content edits.
    #[serde(default)]
    pub diff_show_whitespace: bool,

    /// When true, the Changes view (staged + unstaged lists) groups files
    /// into collapsible directories instead of a flat list. Default
    /// `false` — flat stays the long-standing default rendering.
    #[serde(default)]
    pub changes_tree_view: bool,

    /// When true, all diff views (commit, PR/MR, stash, tag, and the
    /// staging panel in Changes) soft-wrap long lines so they stay
    /// visible without horizontal scrolling. When false, diffs render
    /// with `white-space: pre` and the surrounding container exposes a
    /// horizontal scrollbar. Independent from `editor_preferences.line_wrapping`,
    /// which only controls the file editor. Default `true`.
    #[serde(default = "default_diff_line_wrapping")]
    pub diff_line_wrapping: bool,

    /// When true, diff views highlight the exact changed characters
    /// inside a changed line (not just the whole line). Applies to both
    /// the CodeMirror side-by-side view and the staging panel in Changes.
    /// Default `true` — the precise position is what most users look for
    /// in a diff; turning it off keeps the calmer whole-line rendering.
    #[serde(default = "default_diff_char_level")]
    pub diff_char_level: bool,

    /// Hide Orca's per-turn checkpoint refs (`refs/orca/checkpoints/*`)
    /// everywhere BeardGit enumerates refs — graph history, commit
    /// decorations and ref snapshots. Default `true`; turn it off to
    /// include checkpoints as ordinary refs.
    #[serde(default = "default_hide_checkpoint_refs")]
    pub hide_checkpoint_refs: bool,

    /// Glob patterns for ref names to hide while the toggle is on.
    /// `*` matches any run of characters, `?` matches one. Defaults cover
    /// every tool that stores checkpoints under `refs/<tool>/checkpoints/`.
    #[serde(default = "default_hidden_ref_patterns")]
    pub hidden_ref_patterns: Vec<String>,

    /// Persisted editor-panel preferences. New users get the
    /// `EditorPreferences::default()` set.
    #[serde(default = "default_editor_preferences")]
    pub editor_preferences: EditorPreferences,

    /// File-log verbosity: `"error"`, `"info"` (default), or `"debug"`.
    /// Applied at startup and changed live from Settings → Advanced;
    /// an unrecognized value falls back to `"info"` rather than failing
    /// to load the whole config.
    #[serde(default = "default_log_level")]
    pub log_level: String,

    // -- Legacy fields (read during migration, never written) --
    /// Legacy Plan 5 field. Migrated to `providers` vec.
    #[serde(default, skip_serializing)]
    provider_kind: Option<String>,
    /// Legacy Plan 5 field. Migrated to `providers` vec.
    #[serde(default, skip_serializing)]
    provider_instance_url: Option<String>,
    /// Legacy pre-Plan 5 field. Migrated to `providers` vec.
    #[serde(default, skip_serializing)]
    gitlab_instance_url: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: default_theme(),
            theme_auto: default_theme_auto(),
            locale: default_locale(),
            recent_repos: Vec::new(),
            providers: Vec::new(),
            external_editor: None,
            window_width: None,
            window_height: None,
            window_x: None,
            window_y: None,
            window_maximized: false,
            window_count: None,
            open_projects: Vec::new(),
            active_project_index: None,
            ui_scale: default_ui_scale(),
            graph_columns: Vec::new(),
            sidebar_collapsed: false,
            sidebar_nav_order: default_sidebar_nav_order(),
            sidebar_nav_hidden: Vec::new(),
            ai_enabled: default_ai_enabled(),
            preferred_ai_provider: None,
            openai_config: OpenAiConfig::default(),
            ai_api_concurrency_cap: default_ai_api_concurrency_cap(),
            ai_worktree_root: None,
            ai_background_concurrency_cap: default_ai_background_concurrency_cap(),
            ai_prompt_auto_accept: false,
            auto_check_updates: default_auto_check_updates(),
            diff_show_whitespace: false,
            changes_tree_view: false,
            diff_line_wrapping: default_diff_line_wrapping(),
            diff_char_level: default_diff_char_level(),
            hide_checkpoint_refs: default_hide_checkpoint_refs(),
            hidden_ref_patterns: default_hidden_ref_patterns(),
            editor_preferences: EditorPreferences::default(),
            log_level: default_log_level(),
            provider_kind: None,
            provider_instance_url: None,
            gitlab_instance_url: None,
        }
    }
}

impl AppConfig {
    /// Load config from a JSON file. Returns the default config if the file doesn't exist.
    ///
    /// Automatically migrates legacy provider fields into the `providers` vec.
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self, StorageError> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = std::fs::read_to_string(path)?;
        let mut config: Self = serde_json::from_str(&content)?;

        // `*` used to match across `/`; it now stays inside one segment.
        // Upgrade the built-in checkpoint patterns so existing installs
        // keep hiding nested refs. User-defined patterns are left alone —
        // they can choose `**` themselves.
        for pattern in &mut config.hidden_ref_patterns {
            if pattern == "refs/*/checkpoints/*" {
                *pattern = "refs/*/checkpoints/**".to_string();
            } else if pattern == "refs/checkpoints/*" {
                *pattern = "refs/checkpoints/**".to_string();
            }
        }

        // Migrate legacy formats into providers vec (only if vec is empty)
        if config.providers.is_empty() {
            // Plan 5 format: provider_kind + provider_instance_url
            if let (Some(kind), Some(url)) = (
                config.provider_kind.take(),
                config.provider_instance_url.take(),
            ) {
                config.providers.push(SavedProvider {
                    kind,
                    instance_url: url,
                });
            }
            // Pre-Plan 5 format: gitlab_instance_url
            else if let Some(url) = config.gitlab_instance_url.take() {
                config.providers.push(SavedProvider {
                    kind: "gitlab".to_string(),
                    instance_url: url,
                });
            }
        }

        Ok(config)
    }

    /// Save config to a JSON file, creating parent directories as needed.
    pub fn save<P: AsRef<Path>>(&self, path: P) -> Result<(), StorageError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = serde_json::to_string_pretty(self)?;
        // Atomic write: serialize to a sibling temp file then rename over the
        // target. `std::fs::write` truncates first, so a crash/power-loss
        // mid-write would otherwise leave settings.json empty or half-written;
        // rename on the same directory is atomic and never exposes a partial
        // file.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = AppConfig::default();
        assert_eq!(config.theme, "beardgit-dark");
        assert!(config.providers.is_empty());
        assert_eq!(config.window_count, None);
        assert!(!config.window_maximized);
        assert_eq!(config.window_x, None);
        assert!(config.diff_char_level);
        assert!(config.hide_checkpoint_refs);
        assert!(config.hidden_ref_patterns.iter().any(|p| p == "refs/*/checkpoints/**"));
    }

    #[test]
    fn test_hide_checkpoint_refs_defaults_on_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, "{ \"theme\": \"beardgit-dark\" }").unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert!(loaded.hide_checkpoint_refs);
        assert!(loaded.hidden_ref_patterns.iter().any(|p| p == "refs/*/checkpoints/**"));
    }

    #[test]
    fn test_legacy_checkpoint_patterns_are_upgraded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(
            &path,
            r#"{ "hidden_ref_patterns": ["refs/*/checkpoints/*", "refs/checkpoints/*", "refs/custom/*"] }"#,
        )
        .unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(
            loaded.hidden_ref_patterns,
            vec![
                "refs/*/checkpoints/**",
                "refs/checkpoints/**",
                "refs/custom/*",
            ]
        );
    }

    #[test]
    fn test_diff_char_level_defaults_on_when_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        // An existing install's settings file predates this field.
        std::fs::write(&path, "{ \"theme\": \"beardgit-dark\" }").unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert!(loaded.diff_char_level);
    }

    #[test]
    fn test_window_geometry_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut config = AppConfig::default();
        config.window_width = Some(1440);
        config.window_height = Some(900);
        config.window_x = Some(120);
        config.window_y = Some(80);
        config.window_maximized = true;
        config.window_count = Some(1);
        config.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(loaded.window_width, Some(1440));
        assert_eq!(loaded.window_height, Some(900));
        assert_eq!(loaded.window_x, Some(120));
        assert_eq!(loaded.window_y, Some(80));
        assert!(loaded.window_maximized);
        assert_eq!(loaded.window_count, Some(1));
    }

    #[test]
    fn test_save_and_load_with_providers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        let config = AppConfig {
            providers: vec![
                SavedProvider {
                    kind: "gitlab".to_string(),
                    instance_url: "https://gitlab.com".to_string(),
                },
                SavedProvider {
                    kind: "github".to_string(),
                    instance_url: "https://api.github.com".to_string(),
                },
            ],
            ..AppConfig::default()
        };
        config.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(loaded.providers.len(), 2);
        assert_eq!(loaded.providers[0].kind, "gitlab");
        assert_eq!(loaded.providers[1].kind, "github");
    }

    #[test]
    fn test_load_missing_file_returns_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nonexistent.json");
        let config = AppConfig::load(&path).unwrap();
        assert!(config.providers.is_empty());
    }

    #[test]
    fn test_migrate_plan5_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{
            "theme": "gitlab-dark",
            "provider_kind": "github",
            "provider_instance_url": "https://api.github.com"
        }"#;
        std::fs::write(&path, json).unwrap();

        let config = AppConfig::load(&path).unwrap();
        assert_eq!(config.providers.len(), 1);
        assert_eq!(config.providers[0].kind, "github");
        assert_eq!(config.providers[0].instance_url, "https://api.github.com");
    }

    #[test]
    fn test_migrate_pre_plan5_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{
            "theme": "gitlab-dark",
            "gitlab_instance_url": "https://gitlab.example.com"
        }"#;
        std::fs::write(&path, json).unwrap();

        let config = AppConfig::load(&path).unwrap();
        assert_eq!(config.providers.len(), 1);
        assert_eq!(config.providers[0].kind, "gitlab");
        assert_eq!(
            config.providers[0].instance_url,
            "https://gitlab.example.com"
        );
    }

    #[test]
    fn test_no_migration_when_providers_present() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{
            "theme": "gitlab-dark",
            "providers": [{"kind": "github", "instance_url": "https://api.github.com"}],
            "provider_kind": "gitlab",
            "provider_instance_url": "https://gitlab.com"
        }"#;
        std::fs::write(&path, json).unwrap();

        let config = AppConfig::load(&path).unwrap();
        assert_eq!(config.providers.len(), 1);
        assert_eq!(config.providers[0].kind, "github");
    }

    #[test]
    fn test_open_projects_persist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        let config = AppConfig {
            open_projects: vec![
                "/home/user/repo-a".to_string(),
                "/home/user/repo-b".to_string(),
            ],
            active_project_index: Some(1),
            ..AppConfig::default()
        };
        config.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(
            loaded.open_projects,
            vec!["/home/user/repo-a", "/home/user/repo-b"]
        );
        assert_eq!(loaded.active_project_index, Some(1));
    }

    #[test]
    fn test_open_projects_default_empty() {
        let config = AppConfig::default();
        assert!(config.open_projects.is_empty());
        assert_eq!(config.active_project_index, None);
    }

    #[test]
    fn test_legacy_config_without_open_projects() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{"theme": "gitlab-dark"}"#;
        std::fs::write(&path, json).unwrap();

        let config = AppConfig::load(&path).unwrap();
        assert!(config.open_projects.is_empty());
        assert_eq!(config.active_project_index, None);
    }

    #[test]
    fn test_legacy_fields_not_serialized() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        let config = AppConfig {
            providers: vec![SavedProvider {
                kind: "gitlab".to_string(),
                instance_url: "https://gitlab.com".to_string(),
            }],
            ..AppConfig::default()
        };
        config.save(&path).unwrap();

        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("provider_kind"));
        assert!(!saved.contains("provider_instance_url"));
        assert!(!saved.contains("gitlab_instance_url"));
    }

    #[test]
    fn test_theme_auto_default_true() {
        let config = AppConfig::default();
        assert!(config.theme_auto);
        assert_eq!(config.theme, "beardgit-dark");
    }

    #[test]
    fn test_ai_background_defaults() {
        let config = AppConfig::default();
        assert!(config.ai_worktree_root.is_none());
        assert_eq!(config.ai_background_concurrency_cap, 3);
        assert!(!config.ai_prompt_auto_accept);
    }

    #[test]
    fn test_legacy_config_gets_ai_background_defaults() {
        // Old configs that pre-date Phase 10 must still load, with the
        // AI background knobs falling back to defaults.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{"theme": "github-dark", "theme_auto": true}"#;
        std::fs::write(&path, json).unwrap();

        let config = AppConfig::load(&path).unwrap();
        assert_eq!(config.ai_background_concurrency_cap, 3);
        assert!(config.ai_worktree_root.is_none());
        assert!(!config.ai_prompt_auto_accept);
    }

    #[test]
    fn test_ai_background_settings_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        let config = AppConfig {
            ai_worktree_root: Some("custom/ai-worktrees".into()),
            ai_background_concurrency_cap: 5,
            ai_prompt_auto_accept: true,
            ..AppConfig::default()
        };
        config.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(
            loaded.ai_worktree_root.as_deref(),
            Some("custom/ai-worktrees")
        );
        assert_eq!(loaded.ai_background_concurrency_cap, 5);
        assert!(loaded.ai_prompt_auto_accept);
    }

    #[test]
    fn test_auto_check_updates_default_true() {
        let config = AppConfig::default();
        assert!(config.auto_check_updates);
    }

    #[test]
    fn test_auto_check_updates_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        let config = AppConfig {
            auto_check_updates: false,
            ..AppConfig::default()
        };
        config.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert!(!loaded.auto_check_updates);
    }

    #[test]
    fn test_legacy_config_defaults_auto_check_updates_true() {
        // Old configs (pre-auto-update) must load cleanly with the probe
        // enabled by default — users opt out, they don't opt in.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{"theme": "github-dark"}"#;
        std::fs::write(&path, json).unwrap();

        let config = AppConfig::load(&path).unwrap();
        assert!(config.auto_check_updates);
    }

    #[test]
    fn test_log_level_defaults_to_info_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        assert_eq!(AppConfig::default().log_level, "info");

        let config = AppConfig {
            log_level: "debug".to_string(),
            ..AppConfig::default()
        };
        config.save(&path).unwrap();
        assert_eq!(AppConfig::load(&path).unwrap().log_level, "debug");
    }

    #[test]
    fn test_legacy_config_defaults_log_level_to_info() {
        // Configs written before the field existed must load with the
        // documented default rather than an empty string, which would make
        // `normalize_level` reject it on every startup.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, r#"{"theme": "github-dark"}"#).unwrap();

        assert_eq!(AppConfig::load(&path).unwrap().log_level, "info");
    }

    #[test]
    fn test_config_with_retired_reauth_keys_still_loads() {
        // The `auto_update_reauth_notice_dismissed_*` flags were dropped
        // along with the re-auth gate. `AppConfig` has no
        // `deny_unknown_fields`, so configs written by older builds must
        // still load — this pins that so nobody adds it later.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{
            "theme": "github-dark",
            "auto_update_reauth_notice_dismissed_macos": true,
            "auto_update_reauth_notice_dismissed_windows": true
        }"#;
        std::fs::write(&path, json).unwrap();

        let config = AppConfig::load(&path).unwrap();
        assert_eq!(config.theme, "github-dark");
    }

    #[test]
    fn test_sidebar_nav_layout_defaults_and_roundtrip() {
        // Fresh defaults should match the canonical 13-item order and have
        // no hidden items.
        let cfg = AppConfig::default();
        assert_eq!(
            cfg.sidebar_nav_order,
            vec![
                "graph",
                "changes",
                "editor",
                "branches",
                "tags",
                "stashes",
                "worktrees",
                "reflog",
                "bisect",
                "submodules",
                "ai-config",
                "ai-sessions",
                "requests",
            ]
        );
        assert!(cfg.sidebar_nav_hidden.is_empty());

        // Mutate and roundtrip through save/load.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let cfg = AppConfig {
            sidebar_nav_order: vec![
                "changes".to_string(),
                "graph".to_string(),
                "branches".to_string(),
            ],
            sidebar_nav_hidden: vec!["bisect".to_string(), "reflog".to_string()],
            ..AppConfig::default()
        };
        cfg.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(
            loaded.sidebar_nav_order,
            vec!["changes", "graph", "branches"]
        );
        assert_eq!(loaded.sidebar_nav_hidden, vec!["bisect", "reflog"]);
    }

    #[test]
    fn test_legacy_config_gets_sidebar_nav_defaults() {
        // Config files written before this feature must still load, with
        // the new fields falling back to the default order and empty hidden.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{"theme": "github-dark"}"#;
        std::fs::write(&path, json).unwrap();

        let cfg = AppConfig::load(&path).unwrap();
        assert_eq!(cfg.sidebar_nav_order.len(), 13);
        assert_eq!(cfg.sidebar_nav_order.first().unwrap(), "graph");
        assert!(cfg.sidebar_nav_hidden.is_empty());
    }

    #[test]
    fn editor_preferences_default_matches_struct_default() {
        // The `default_editor_preferences` helper is what `serde(default = …)`
        // calls when the field is missing from a config file; it must agree
        // with `EditorPreferences::default()` so legacy configs and fresh
        // ones converge on the same shape.
        assert_eq!(default_editor_preferences(), EditorPreferences::default());
    }

    #[test]
    fn editor_preferences_smart_editing_defaults() {
        // The smart-editing pack ships ON by default for snippets / keyword
        // completion / JSON lint / color picker; indent guides are OFF by
        // default (opinionated). Each helper exists so legacy `settings.json`
        // files migrate cleanly via `serde(default = …)`.
        let prefs = EditorPreferences::default();
        assert!(prefs.snippets);
        assert!(prefs.keyword_completion);
        assert!(prefs.json_lint);
        assert!(prefs.color_picker);
        assert!(!prefs.indent_guides);
        assert_eq!(default_snippets(), prefs.snippets);
        assert_eq!(default_keyword_completion(), prefs.keyword_completion);
        assert_eq!(default_json_lint(), prefs.json_lint);
        assert_eq!(default_color_picker(), prefs.color_picker);
        assert_eq!(default_indent_guides(), prefs.indent_guides);
    }

    #[test]
    fn editor_preferences_smart_editing_round_trips() {
        // Flip every smart-editing field away from its default and verify
        // it persists.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let prefs = EditorPreferences {
            snippets: false,
            keyword_completion: false,
            json_lint: false,
            color_picker: false,
            indent_guides: true,
            ..EditorPreferences::default()
        };
        let cfg = AppConfig {
            editor_preferences: prefs.clone(),
            ..AppConfig::default()
        };
        cfg.save(&path).unwrap();
        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(loaded.editor_preferences, prefs);
    }

    #[test]
    fn legacy_editor_preferences_without_smart_editing_fields_fall_back_to_defaults() {
        // Configs written before the smart-editing pack lacked these fields.
        // They must still load and pick up the canonical defaults.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{
            "theme": "github-dark",
            "editor_preferences": {
                "autocomplete": true,
                "close_brackets": true,
                "bracket_matching": true,
                "highlight_active_line": true,
                "highlight_selection_matches": true,
                "fold_gutter": true,
                "indent_on_input": true,
                "line_wrapping": true,
                "rectangular_selection": false,
                "crosshair_cursor": false,
                "tab_size": 2,
                "indent_with_tabs": false,
                "respect_gitignore_in_tree": false,
                "large_file_warning_kb": 256
            }
        }"#;
        std::fs::write(&path, json).unwrap();

        let cfg = AppConfig::load(&path).unwrap();
        assert!(cfg.editor_preferences.snippets);
        assert!(cfg.editor_preferences.keyword_completion);
        assert!(cfg.editor_preferences.json_lint);
        assert!(cfg.editor_preferences.color_picker);
        assert!(!cfg.editor_preferences.indent_guides);
        assert!(cfg.editor_preferences.reveal_active_file_in_tree);
    }

    #[test]
    fn editor_preferences_round_trip_through_appconfig_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        let prefs = EditorPreferences {
            autocomplete: false,
            close_brackets: false,
            bracket_matching: true,
            highlight_active_line: false,
            highlight_selection_matches: false,
            fold_gutter: false,
            indent_on_input: false,
            line_wrapping: false,
            rectangular_selection: true,
            crosshair_cursor: true,
            indent_guides: true,
            snippets: false,
            keyword_completion: false,
            json_lint: false,
            color_picker: false,
            tab_size: 4,
            indent_with_tabs: true,
            respect_gitignore_in_tree: true,
            reveal_active_file_in_tree: false,
            large_file_warning_kb: 1024,
        };
        let cfg = AppConfig {
            editor_preferences: prefs.clone(),
            ..AppConfig::default()
        };
        cfg.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(loaded.editor_preferences, prefs);
    }

    #[test]
    fn appconfig_with_missing_editor_preferences_falls_back_to_default() {
        // An old config file that pre-dates the editor preferences must still
        // load — `serde(default = …)` should fill the field with the helper's
        // value, matching `EditorPreferences::default()`.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let json = r#"{"theme": "github-dark"}"#;
        std::fs::write(&path, json).unwrap();

        let cfg = AppConfig::load(&path).unwrap();
        assert_eq!(cfg.editor_preferences, EditorPreferences::default());
    }

    #[test]
    fn test_theme_auto_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");

        let config = AppConfig {
            theme_auto: false,
            theme: "gitlab-light".to_string(),
            ..AppConfig::default()
        };
        config.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert!(!loaded.theme_auto);
        assert_eq!(loaded.theme, "gitlab-light");
    }
}
