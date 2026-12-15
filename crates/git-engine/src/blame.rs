//! Blame and file history operations.
//!
//! Extends [`Repository`] with methods to retrieve per-line blame information
//! and commit history for individual files. Both operations shell out to the
//! system `git` binary (blame uses `--line-porcelain`, history uses `--follow`
//! for rename tracking).

use std::collections::HashMap;

use serde::Serialize;

use crate::error::GitError;
use crate::repository::Repository;

/// A single line of blame output, associating a source line with the commit
/// that last modified it.
#[derive(Debug, Clone, Serialize)]
pub struct BlameLine {
    /// 1-based line number in the final file.
    pub line_num: u32,
    /// The text content of this line.
    pub content: String,
    /// Full commit OID (40 hex chars) that last changed this line.
    pub oid: String,
    /// Author name of the commit.
    pub author: String,
    /// Author email (without angle brackets).
    pub email: String,
    /// Author timestamp as Unix epoch seconds.
    pub timestamp: i64,
    /// First line of the commit message.
    pub summary: String,
}

/// An entry in a file's commit history, including diff stats and rename info.
#[derive(Debug, Clone, Serialize)]
pub struct FileHistoryEntry {
    /// Full commit OID.
    pub oid: String,
    /// First line of the commit message.
    pub message: String,
    /// Author name.
    pub author: String,
    /// ISO-8601 date string (e.g. `2025-04-01 12:00:00 +0000`).
    pub date: String,
    /// Number of lines added in this commit for the file.
    pub additions: usize,
    /// Number of lines removed in this commit for the file.
    pub deletions: usize,
    /// Previous path if the file was renamed in this commit.
    pub old_path: Option<String>,
    /// Path of the file at this commit. Differs from the current path for
    /// entries older than a rename.
    pub path: String,
}

impl Repository {
    /// Get per-line blame information for a file, optionally at a specific commit.
    ///
    /// Shells out to `git blame --line-porcelain` and parses the output into
    /// structured [`BlameLine`] entries. When `oid` is `Some`, blame is computed
    /// at that revision; otherwise HEAD is used.
    pub fn blame_file(&self, path: &str, oid: Option<&str>) -> Result<Vec<BlameLine>, GitError> {
        let mut args = vec!["blame", "--line-porcelain"];
        if let Some(rev) = oid {
            args.push(rev);
        }
        args.push("--");
        args.push(path);

        let result = self.git_cmd(&args)?;
        if !result.success {
            return Err(GitError::RepoNotFound(result.stderr));
        }

        Ok(parse_blame_porcelain(&result.stdout))
    }

    /// Get the commit history for a specific file with rename tracking.
    ///
    /// Uses `git log --follow` to follow file renames. Returns up to `limit`
    /// entries (default 100), each with diff stats (additions/deletions) and
    /// optional rename information.
    ///
    /// `--follow` also follows *copies* when the new file is similar to an
    /// existing one, which is common for Unity scene/prefab YAML. Those entries
    /// belong to a different file, so each rename is verified (the old path must
    /// be gone in that commit) and history is truncated at the first copy.
    pub fn file_history(
        &self,
        path: &str,
        limit: Option<u32>,
    ) -> Result<Vec<FileHistoryEntry>, GitError> {
        let limit_str = limit.unwrap_or(100).to_string();
        let max_count_arg = format!("--max-count={limit_str}");
        // `%aI` (strict ISO 8601), not `%ai`: WebKit's `new Date()` rejects
        // the `%ai` form ("2025-04-01 12:00:00 +0000"), which crashes the
        // history panel's relative-time formatting on macOS.
        let result = self.git_cmd(&[
            "-c",
            "core.quotePath=false",
            "log",
            "--follow",
            &max_count_arg,
            "--format=%H|%s|%an|%aI",
            "--numstat",
            "--",
            path,
        ])?;

        if !result.success {
            return Err(GitError::RepoNotFound(result.stderr));
        }

        let mut entries = parse_file_history(&result.stdout, path);

        // Entries are newest-first: the first rename whose old path still
        // exists at that commit is a copy, not a rename. Keep the copy commit
        // (it added this file) but drop the older, unrelated history.
        let mut keep = entries.len();
        for (i, entry) in entries.iter_mut().enumerate() {
            let Some(old_path) = entry.old_path.clone() else {
                continue;
            };
            if self.path_exists_at(&entry.oid, &old_path) {
                entry.old_path = None;
                keep = i + 1;
                break;
            }
        }
        entries.truncate(keep);

        Ok(entries)
    }

    /// Whether `path` exists in the tree of commit `oid`.
    fn path_exists_at(&self, oid: &str, path: &str) -> bool {
        let spec = format!("{oid}:{path}");
        self.git_cmd(&["cat-file", "-e", &spec])
            .map(|r| r.success)
            .unwrap_or(false)
    }
}

/// Parse `git blame --line-porcelain` output into structured blame lines.
///
/// The porcelain format outputs a header block per line, where each block starts
/// with `<sha> <orig-line> <final-line> [<num-lines>]` followed by key-value
/// header lines, and ends with `\t<content>`. For repeated commits only the SHA
/// line and content line appear (no full header), so we cache commit metadata.
fn parse_blame_porcelain(output: &str) -> Vec<BlameLine> {
    let mut lines = Vec::new();
    let mut current_oid = String::new();
    let mut current_author = String::new();
    let mut current_email = String::new();
    let mut current_timestamp: i64 = 0;
    let mut current_summary = String::new();
    let mut line_num: u32 = 0;

    // Cache: oid -> (author, email, timestamp, summary) for repeated commits.
    let mut commit_cache: HashMap<String, (String, String, i64, String)> = HashMap::new();

    let mut in_header = false;

    for raw_line in output.lines() {
        if let Some(content) = raw_line.strip_prefix('\t') {
            // Content line — end of this block.
            // strip leading tab

            // Look up from cache if we didn't see a full header for this block.
            if current_author.is_empty()
                && let Some(cached) = commit_cache.get(&current_oid)
            {
                current_author.clone_from(&cached.0);
                current_email.clone_from(&cached.1);
                current_timestamp = cached.2;
                current_summary.clone_from(&cached.3);
            }

            lines.push(BlameLine {
                line_num,
                content: content.to_string(),
                oid: current_oid.clone(),
                author: current_author.clone(),
                email: current_email.clone(),
                timestamp: current_timestamp,
                summary: current_summary.clone(),
            });

            // Cache this commit's info on first full appearance.
            commit_cache.entry(current_oid.clone()).or_insert_with(|| {
                (
                    current_author.clone(),
                    current_email.clone(),
                    current_timestamp,
                    current_summary.clone(),
                )
            });

            // Reset for next block.
            in_header = false;
            current_author.clear();
            current_email.clear();
            current_timestamp = 0;
            current_summary.clear();
        } else if !in_header
            && raw_line.len() >= 40
            && raw_line
                .as_bytes()
                .iter()
                .take(40)
                .all(|b| b.is_ascii_hexdigit())
        {
            // SHA line — start of new block.
            // Format: <sha> <orig-line> <final-line> [<num-lines>]
            let parts: Vec<&str> = raw_line.split_whitespace().collect();
            current_oid = parts[0].to_string();
            line_num = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            in_header = true;
        } else if in_header {
            // Header key-value lines.
            if let Some(val) = raw_line.strip_prefix("author ") {
                current_author = val.to_string();
            } else if let Some(val) = raw_line.strip_prefix("author-mail ") {
                current_email = val.trim_matches(|c| c == '<' || c == '>').to_string();
            } else if let Some(val) = raw_line.strip_prefix("author-time ") {
                current_timestamp = val.parse().unwrap_or(0);
            } else if let Some(val) = raw_line.strip_prefix("summary ") {
                current_summary = val.to_string();
            }
            // Ignore other header lines (committer-*, boundary, previous, filename).
        }
    }

    lines
}

/// Parse `git log --follow --format=%H|%s|%an|%aI --numstat` output into
/// structured file history entries.
///
/// Each commit appears as a `%H|%s|%an|%aI` line followed by a blank line and
/// a numstat line (`additions\tdeletions\tpath`). Renames appear as
/// `old => new` in the path column.
///
/// `path` is the file's current path; walking the newest-first output backwards
/// through renames gives each entry the path the file had at that commit.
fn parse_file_history(output: &str, path: &str) -> Vec<FileHistoryEntry> {
    let mut entries = Vec::new();
    let mut current: Option<FileHistoryEntry> = None;
    let mut path_at_commit = path.to_string();

    for line in output.lines() {
        if line.is_empty() {
            continue;
        }

        // Try to parse as a commit line (has | separators and starts with hex).
        let parts: Vec<&str> = line.splitn(4, '|').collect();
        if parts.len() == 4
            && parts[0].len() >= 7
            && parts[0].chars().all(|c| c.is_ascii_hexdigit())
        {
            // Save previous entry.
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            current = Some(FileHistoryEntry {
                oid: parts[0].to_string(),
                message: parts[1].to_string(),
                author: parts[2].to_string(),
                date: parts[3].to_string(),
                additions: 0,
                deletions: 0,
                old_path: None,
                path: path_at_commit.clone(),
            });
        } else if let Some(ref mut entry) = current {
            // Try to parse as numstat line: "5\t3\tpath" or "5\t3\told => new".
            let stat_parts: Vec<&str> = line.split('\t').collect();
            if stat_parts.len() >= 3 {
                entry.additions = stat_parts[0].parse().unwrap_or(0);
                entry.deletions = stat_parts[1].parse().unwrap_or(0);
                if let Some((new_path, old_path)) = split_rename_path(stat_parts[2]) {
                    entry.path = new_path;
                    entry.old_path = Some(old_path.clone());
                    path_at_commit = old_path;
                }
            }
        }
    }

    // Don't forget the last entry.
    if let Some(entry) = current {
        entries.push(entry);
    }

    entries
}

/// Split a `--numstat` path column into `(new_path, old_path)`.
///
/// Renames are rendered either as `old => new` or, when the paths share a
/// prefix/suffix, as `prefix/{old => new}/suffix`. Returns `None` when the
/// path was not renamed.
fn split_rename_path(raw: &str) -> Option<(String, String)> {
    let arrow = raw.find(" => ")?;

    if let (Some(open), Some(close)) = (raw.find('{'), raw.rfind('}'))
        && open < arrow
        && arrow < close
    {
        let prefix = &raw[..open];
        let inner = &raw[open + 1..close];
        let suffix = &raw[close + 1..];
        let rel = inner.find(" => ")?;
        let old = format!("{prefix}{}{suffix}", &inner[..rel]);
        let new = format!("{prefix}{}{suffix}", &inner[rel + 4..]);
        return Some((new, old));
    }

    Some((raw[arrow + 4..].to_string(), raw[..arrow].to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_blame_porcelain() {
        let output = "\
abc1234567890123456789012345678901234567 1 1 2
author Alice
author-mail <alice@example.com>
author-time 1700000000
author-tz +0000
committer Alice
committer-mail <alice@example.com>
committer-time 1700000000
committer-tz +0000
summary feat: initial commit
filename src/main.rs
\tfn main() {
abc1234567890123456789012345678901234567 2 2
\t    println!(\"hello\");
def1234567890123456789012345678901234567 3 3 1
author Bob
author-mail <bob@example.com>
author-time 1700100000
author-tz +0000
committer Bob
committer-mail <bob@example.com>
committer-time 1700100000
committer-tz +0000
summary fix: add closing brace
filename src/main.rs
\t}";

        let lines = parse_blame_porcelain(output);
        assert_eq!(lines.len(), 3);

        // First line — full header from commit abc...
        assert_eq!(lines[0].line_num, 1);
        assert_eq!(lines[0].content, "fn main() {");
        assert_eq!(lines[0].oid, "abc1234567890123456789012345678901234567");
        assert_eq!(lines[0].author, "Alice");
        assert_eq!(lines[0].email, "alice@example.com");
        assert_eq!(lines[0].timestamp, 1_700_000_000);
        assert_eq!(lines[0].summary, "feat: initial commit");

        // Second line — same commit, cached (short header).
        assert_eq!(lines[1].line_num, 2);
        assert_eq!(lines[1].content, "    println!(\"hello\");");
        assert_eq!(lines[1].oid, lines[0].oid);
        assert_eq!(lines[1].author, "Alice");
        assert_eq!(lines[1].timestamp, 1_700_000_000);

        // Third line — different commit.
        assert_eq!(lines[2].line_num, 3);
        assert_eq!(lines[2].content, "}");
        assert_eq!(lines[2].oid, "def1234567890123456789012345678901234567");
        assert_eq!(lines[2].author, "Bob");
        assert_eq!(lines[2].timestamp, 1_700_100_000);
        assert_eq!(lines[2].summary, "fix: add closing brace");
    }

    #[test]
    fn test_parse_blame_single_commit() {
        let output = "\
aaa1234567890123456789012345678901234567 1 1 3
author Carol
author-mail <carol@example.com>
author-time 1700200000
author-tz +0000
committer Carol
committer-mail <carol@example.com>
committer-time 1700200000
committer-tz +0000
summary chore: single commit file
filename file.txt
\tline one
aaa1234567890123456789012345678901234567 2 2
\tline two
aaa1234567890123456789012345678901234567 3 3
\tline three";

        let lines = parse_blame_porcelain(output);
        assert_eq!(lines.len(), 3);

        for (i, line) in lines.iter().enumerate() {
            assert_eq!(line.oid, "aaa1234567890123456789012345678901234567");
            assert_eq!(line.author, "Carol");
            assert_eq!(line.timestamp, 1_700_200_000);
            assert_eq!(line.line_num, (i + 1) as u32);
        }

        assert_eq!(lines[0].content, "line one");
        assert_eq!(lines[1].content, "line two");
        assert_eq!(lines[2].content, "line three");
    }

    #[test]
    fn test_parse_blame_empty() {
        let lines = parse_blame_porcelain("");
        assert!(lines.is_empty());
    }

    #[test]
    fn test_parse_file_history() {
        let output = "\
abc1234567890123456789012345678901234567|feat: add feature|John|2025-04-01T12:00:00+00:00

5\t3\tsrc/file.rs

def1234567890123456789012345678901234567|fix: bug fix|Jane|2025-04-02T10:00:00+00:00

2\t1\tsrc/file.rs
";

        let entries = parse_file_history(output, "src/file.rs");
        assert_eq!(entries.len(), 2);

        assert_eq!(entries[0].oid, "abc1234567890123456789012345678901234567");
        assert_eq!(entries[0].message, "feat: add feature");
        assert_eq!(entries[0].author, "John");
        assert_eq!(entries[0].date, "2025-04-01T12:00:00+00:00");
        assert_eq!(entries[0].additions, 5);
        assert_eq!(entries[0].deletions, 3);
        assert!(entries[0].old_path.is_none());
        assert_eq!(entries[0].path, "src/file.rs");

        assert_eq!(entries[1].oid, "def1234567890123456789012345678901234567");
        assert_eq!(entries[1].message, "fix: bug fix");
        assert_eq!(entries[1].author, "Jane");
        assert_eq!(entries[1].additions, 2);
        assert_eq!(entries[1].deletions, 1);
        assert_eq!(entries[1].path, "src/file.rs");
    }

    #[test]
    fn test_parse_file_history_with_rename() {
        let output = "\
abc1234567890123456789012345678901234567|refactor: rename module|Alice|2025-04-03T08:00:00+00:00

10\t5\tsrc/old_file.rs => src/new_file.rs

def1234567890123456789012345678901234567|feat: older work|Bob|2025-04-01T08:00:00+00:00

3\t1\tsrc/old_file.rs
";

        let entries = parse_file_history(output, "src/new_file.rs");
        assert_eq!(entries.len(), 2);

        assert_eq!(entries[0].additions, 10);
        assert_eq!(entries[0].deletions, 5);
        assert_eq!(entries[0].old_path.as_deref(), Some("src/old_file.rs"));
        assert_eq!(entries[0].path, "src/new_file.rs");

        // Older entries are attributed to the pre-rename path.
        assert_eq!(entries[1].path, "src/old_file.rs");
        assert!(entries[1].old_path.is_none());
    }

    #[test]
    fn test_parse_file_history_with_braced_rename() {
        let output = "\
abc1234567890123456789012345678901234567|refactor: move scene|Alice|2025-04-03T08:00:00+00:00

10\t5\tAssets/{Scenes/SampleScene.unity => Test/Scenes/TestCodex.unity}
";

        let entries = parse_file_history(output, "Assets/Test/Scenes/TestCodex.unity");
        assert_eq!(entries.len(), 1);

        assert_eq!(
            entries[0].old_path.as_deref(),
            Some("Assets/Scenes/SampleScene.unity")
        );
        assert_eq!(entries[0].path, "Assets/Test/Scenes/TestCodex.unity");
    }

    #[test]
    fn test_parse_file_history_empty() {
        let entries = parse_file_history("", "src/file.rs");
        assert!(entries.is_empty());
    }
}
