//! Staging area (index) inspection and manipulation.
//!
//! Extends [`Repository`] with methods to query the working-directory status
//! and to move files between the working directory and the index. The
//! mutating half (stage / discard) routes through the system `git` CLI
//! rather than libgit2 index APIs: libgit2 does not load the repo's
//! configured `filter.<name>.clean/smudge` filters, so its index writes
//! would bypass git-lfs (staging smudged bytes instead of the pointer) and
//! its worktree restores would overwrite smudged files with pointer text.

use serde::Serialize;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;

use crate::error::GitError;
use crate::repository::Repository;

/// Rename pair lookup, keyed from either side of the pair.
type RenameCounterpartMaps = (HashMap<String, String>, HashMap<String, String>);

/// Status options that pair delete+add into a single rename on both sides of
/// the index, matching `git status`.
///
/// Without these the Changes view listed one D and one A for every
/// git-considered rename, and `renames_from_rewrites` is what catches a
/// renamed file whose content also changed (e.g. a renamed Unity scene whose
/// serialized YAML differs, similarity < 100%).
///
/// Shared by [`Repository::file_statuses`] and
/// [`Repository::stage_rename_counterparts`] — the two must agree on what
/// counts as a rename, so a rename the list shows as one row is also staged
/// as one.
fn rename_pairing_options() -> git2::StatusOptions {
    let mut options = git2::StatusOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .include_ignored(false)
        .renames_head_to_index(true)
        .renames_index_to_workdir(true)
        .renames_from_rewrites(true);
    options
}

/// Status of a single file in the working directory or index.
#[derive(Debug, Clone, Serialize)]
pub struct FileStatus {
    /// Repo-relative path of the file.
    pub path: String,
    /// Human-readable status: `"new"`, `"modified"`, `"deleted"`, or `"renamed"`.
    pub status: String,
    /// `true` if the change is in the index (staged); `false` if it is only in the working directory.
    pub is_staged: bool,
}

impl Repository {
    /// Get the status of all files in the working directory.
    pub fn file_statuses(&self) -> Result<Vec<FileStatus>, GitError> {
        let repo = self.inner();
        let mut options = rename_pairing_options();
        let statuses = repo.statuses(Some(&mut options))?;

        let mut result = Vec::new();
        for entry in statuses.iter() {
            let s = entry.status();

            // A single entry can carry changes on *both* sides of the index:
            // a file that was staged and then edited again reports
            // `INDEX_MODIFIED | WT_MODIFIED` ("MM" in `git status --short`).
            // Emit one row per side so the path shows up in both the Staged
            // and Unstaged lists. An if/else-if chain here would keep only
            // the index side and silently hide the further workdir edit.
            for (is_staged, candidates) in [
                (
                    true,
                    [
                        (git2::Status::INDEX_NEW, "new"),
                        (git2::Status::INDEX_MODIFIED, "modified"),
                        (git2::Status::INDEX_DELETED, "deleted"),
                        (git2::Status::INDEX_RENAMED, "renamed"),
                    ],
                ),
                (
                    false,
                    [
                        (git2::Status::WT_NEW, "new"),
                        (git2::Status::WT_MODIFIED, "modified"),
                        (git2::Status::WT_DELETED, "deleted"),
                        (git2::Status::WT_RENAMED, "renamed"),
                    ],
                ),
            ] {
                // A rewrite-style rename (content similarity < 100%, e.g. a
                // renamed Unity scene whose serialized contents changed) makes
                // libgit2 set BOTH `*_RENAMED` and `*_MODIFIED` on the entry —
                // unlike an exact-content rename, which sets only `*_RENAMED`.
                // Checking the candidates in array order would hit `modified`
                // first and surface the OLD path with an `M` marker, hiding the
                // rename entirely. Rename is the more specific verdict, so let
                // it win whenever its flag is present.
                let rename_flag = if is_staged {
                    git2::Status::INDEX_RENAMED
                } else {
                    git2::Status::WT_RENAMED
                };
                let status = if s.contains(rename_flag) {
                    Some("renamed")
                } else {
                    candidates
                        .iter()
                        .find(|(flag, _)| s.contains(*flag))
                        .map(|(_, name)| *name)
                };
                let Some(status) = status else {
                    continue;
                };

                // For renames libgit2's `entry.path()` is the *old* path; the
                // destination lives on the rename delta. Surface the new path
                // whenever this entry carried a rename flag — including a
                // staged rename the user then edited again, where the workdir
                // side reports `modified` but still refers to the old path via
                // `entry.path()`. That yields a single `R` row under the new
                // name instead of a stale `M` row under the old one.
                let is_rename = s.contains(git2::Status::INDEX_RENAMED)
                    || s.contains(git2::Status::WT_RENAMED);
                let path = if is_rename {
                    let delta = if is_staged {
                        entry.head_to_index()
                    } else {
                        entry.index_to_workdir()
                    };
                    delta
                        .as_ref()
                        .and_then(|d| {
                            d.new_file()
                                .path()
                                .map(|p| p.to_string_lossy().to_string())
                        })
                        .filter(|p| !p.is_empty())
                        .or_else(|| entry.path().map(|s| s.to_string()))
                        .unwrap_or_default()
                } else {
                    entry.path().unwrap_or("").to_string()
                };

                result.push(FileStatus {
                    path,
                    status: status.to_string(),
                    is_staged,
                });
            }
        }
        Ok(result)
    }

    /// Stage specific files (add to index).
    ///
    /// Routes through the system `git` CLI rather than libgit2's
    /// `index.add_path` because libgit2 never runs the repo's configured
    /// clean filters — its filter registry only knows the built-in
    /// CRLF/IDENT filters, so `filter.lfs.clean` (written by
    /// `git lfs install`) is invisible to it. Staging a git-lfs-tracked
    /// file through libgit2 hashes the *smudged* working-tree bytes into
    /// the index, so the commit stores the raw asset instead of the
    /// pointer and `git push` uploads it as a normal git object. The CLI
    /// runs the clean filter, matching `git add <path>` semantics.
    ///
    /// Deleted paths are staged with `git rm --cached --ignore-unmatch`
    /// (index-only, no worktree effect), mirroring the old
    /// `index.remove_path` no-op for paths that were never tracked.
    ///
    /// A file the working directory reports as renamed is expanded to both
    /// paths, so the rename is staged in one call — see
    /// [`Self::rename_counterpart_paths`].
    pub fn stage_files(&self, paths: &[String]) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }

        let paths = self.rename_counterpart_paths(paths);
        let mut existing: Vec<&str> = Vec::new();
        let mut missing: Vec<&str> = Vec::new();
        for path in &paths {
            if self.path().join(path).exists() {
                existing.push(path);
            } else {
                missing.push(path);
            }
        }

        if !existing.is_empty() {
            let mut args: Vec<&str> = vec!["add", "--"];
            args.extend(existing.iter().copied());
            let result = self.git_cmd(&args)?;
            if !result.success {
                return Err(GitError::CliError(result.stderr));
            }
        }

        if !missing.is_empty() {
            let mut args: Vec<&str> = vec!["rm", "--cached", "--ignore-unmatch", "--"];
            args.extend(missing.iter().copied());
            let result = self.git_cmd(&args)?;
            if !result.success {
                return Err(GitError::CliError(result.stderr));
            }
        }

        Ok(())
    }

    /// Expand a path set to cover both sides of any rename it participates in,
    /// returning a de-duplicated, sorted path list.
    ///
    /// Moving only one side of a rename moves half of it, in both directions:
    /// `git add new.txt` records the addition while the deletion of `old.txt`
    /// stays unstaged, and removing only `new.txt` from the index leaves the
    /// deletion of `old.txt` *staged* — git pairs the two sides into a rename
    /// only when they move together, so either gesture needed a second click.
    /// The list shows a rename as a single row under the new path, so callers
    /// only ever send that one path.
    ///
    /// Pairs are collected from both sides of the index: an unstaged rename is
    /// reported by the index→workdir delta, a staged one by HEAD→index.
    fn rename_counterpart_paths(&self, paths: &[String]) -> Vec<String> {
        let Ok((new_to_old, old_to_new)) = self.rename_counterpart_maps() else {
            return paths.to_vec();
        };

        let mut expanded: HashSet<String> = HashSet::new();
        for path in paths {
            expanded.insert(path.clone());
            if let Some(counterpart) = new_to_old.get(path).or_else(|| old_to_new.get(path)) {
                expanded.insert(counterpart.clone());
            }
        }

        let mut out: Vec<String> = expanded.into_iter().collect();
        out.sort();
        out
    }

    /// Paths git currently considers a rename pair, keyed both ways so either
    /// side of the pair expands into both:
    /// `(new_path -> old_path, old_path -> new_path)`.
    fn rename_counterpart_maps(&self) -> Result<RenameCounterpartMaps, GitError> {
        let mut options = rename_pairing_options();
        let statuses = self.inner().statuses(Some(&mut options))?;

        let (mut new_to_old, mut old_to_new) = (HashMap::new(), HashMap::new());
        for entry in statuses.iter() {
            for delta in [entry.index_to_workdir(), entry.head_to_index()] {
                let Some(delta) = delta else {
                    continue;
                };
                let Some(old) = delta
                    .old_file()
                    .path()
                    .map(|p| p.to_string_lossy().to_string())
                else {
                    continue;
                };
                let Some(new) = delta
                    .new_file()
                    .path()
                    .map(|p| p.to_string_lossy().to_string())
                else {
                    continue;
                };
                new_to_old.insert(new.clone(), old.clone());
                old_to_new.insert(old, new);
            }
        }

        Ok((new_to_old, old_to_new))
    }

    /// For a rename the Changes view shows as one row under the new path,
    /// return the path the file had before the rename on the requested side
    /// of the index (HEAD→index when `staged`, index→workdir otherwise).
    ///
    /// Used by [`crate::diff`]'s single-file diff so the diff pane compares
    /// the old path's content against the new path's content and shows only
    /// the lines that actually changed, instead of treating the new path as
    /// a brand-new file.
    pub(crate) fn rename_old_path(
        &self,
        path: &str,
        staged: bool,
    ) -> Result<Option<String>, GitError> {
        let mut options = rename_pairing_options();
        let statuses = self.inner().statuses(Some(&mut options))?;

        for entry in statuses.iter() {
            let delta = if staged {
                entry.head_to_index()
            } else {
                entry.index_to_workdir()
            };
            let Some(delta) = delta else {
                continue;
            };
            let Some(new) = delta.new_file().path().and_then(|p| p.to_str()) else {
                continue;
            };
            if new != path {
                continue;
            }
            let Some(old) = delta.old_file().path().and_then(|p| p.to_str()) else {
                continue;
            };
            if old != new {
                return Ok(Some(old.to_string()));
            }
        }
        Ok(None)
    }

    /// Unstage specific files (reset from index to HEAD).
    ///
    /// The index is force-re-read before it is rewritten: staging writes it
    /// through the git CLI, and libgit2 caches the index on the Repository
    /// handle, so a handle that touched the index earlier in its life would
    /// otherwise persist a stale copy.
    ///
    /// A staged rename is expanded to both paths first: undoing only the new
    /// side would drop it from the index while leaving the deletion of the old
    /// side *staged*, so the reverse of staging would need a second click.
    /// See [`Self::rename_counterpart_paths`].
    pub fn unstage_files(&self, paths: &[String]) -> Result<(), GitError> {
        let repo = self.inner();
        let head = repo.head()?.peel_to_commit()?;
        let head_tree = head.tree()?;

        let mut index = repo.index()?;
        index.read(true)?;
        let paths = self.rename_counterpart_paths(paths);
        for path in &paths {
            if let Ok(entry) = head_tree.get_path(Path::new(path)) {
                // Reset to HEAD version
                index.add(&git2::IndexEntry {
                    ctime: git2::IndexTime::new(0, 0),
                    mtime: git2::IndexTime::new(0, 0),
                    dev: 0,
                    ino: 0,
                    mode: entry.filemode() as u32,
                    uid: 0,
                    gid: 0,
                    file_size: 0,
                    id: entry.id(),
                    flags: 0,
                    flags_extended: 0,
                    path: path.as_bytes().to_vec(),
                })?;
            } else {
                // File didn't exist in HEAD, remove from index
                index.remove_path(Path::new(path))?;
            }
        }
        index.write()?;
        Ok(())
    }

    /// Stage all changes.
    ///
    /// Uses the git CLI (`git add -A`) for the same clean-filter reason as
    /// [`Self::stage_files`]: a libgit2 `add_all` would hash smudged
    /// git-lfs content into the index instead of the pointer.
    pub fn stage_all(&self) -> Result<(), GitError> {
        let result = self.git_cmd(&["add", "-A"])?;
        if result.success {
            Ok(())
        } else {
            Err(GitError::CliError(result.stderr))
        }
    }

    /// Unstage all changes.
    pub fn unstage_all(&self) -> Result<(), GitError> {
        let repo = self.inner();
        let head = repo.head()?.peel_to_commit()?;
        repo.reset(head.as_object(), git2::ResetType::Mixed, None)?;
        Ok(())
    }

    /// Discard unstaged changes for the given files.
    ///
    /// For tracked files (modified, deleted, or renamed in the working tree)
    /// the working-tree copy is reset to match the index — i.e. `git checkout -- <path>`
    /// semantics. Staged content is preserved.
    ///
    /// For untracked files (status `"new"` and not staged) the entry is deleted
    /// from disk. The path's *parent* is canonicalized and verified to be inside
    /// the repo root before deletion, to guard against path traversal without
    /// resolving a trailing symlink — an untracked symlink is removed as a link,
    /// never followed to its target.
    ///
    /// Paths that match neither category (e.g. unknown / already clean) are
    /// silently ignored, as is a path whose entry is already gone. A delete that
    /// is *attempted and fails* is not: the surviving paths come back as
    /// [`GitError::DiscardFailed`].
    ///
    /// Note that a directory is never one of these paths in practice —
    /// `status_file` rejects one as an ambiguous path, and `file_statuses`
    /// recurses untracked directories, so callers only ever see files. The
    /// recursive branch stays for a real directory that reaches here anyway.
    ///
    /// # Safety
    /// This permanently destroys uncommitted work. Callers must confirm with
    /// the user before invoking.
    pub fn discard_files(&self, paths: &[String]) -> Result<(), GitError> {
        if paths.is_empty() {
            return Ok(());
        }

        // Discarding a workdir rename by its new path alone would delete the
        // new file while the old path stays deleted, so nothing is left in the
        // working tree and the user loses the rename's content. Expanding to
        // both paths restores the old side from the index instead.
        let paths = self.rename_counterpart_paths(paths);
        let repo = self.inner();
        let mut tracked: Vec<&String> = Vec::new();
        let mut untracked: Vec<&String> = Vec::new();

        let dirty_wt = git2::Status::WT_MODIFIED
            | git2::Status::WT_DELETED
            | git2::Status::WT_RENAMED
            | git2::Status::WT_TYPECHANGE;

        for p in &paths {
            // status_file inspects a single path against the working tree and
            // index. Files that are both staged and re-modified will report
            // both INDEX_* and WT_* bits — we route on the WT_* bits because
            // the operation only affects the working tree.
            let Ok(s) = repo.status_file(Path::new(p)) else {
                continue;
            };
            if s.contains(git2::Status::WT_NEW) {
                untracked.push(p);
            } else if s.intersects(dirty_wt) {
                tracked.push(p);
            }
        }

        if !tracked.is_empty() {
            // `git checkout -- <paths>` restores the working tree from the
            // index — the same semantics as the libgit2 `checkout_index`
            // this replaces, but through the CLI so the repo's smudge
            // filters run: a libgit2 restore would overwrite a smudged
            // git-lfs file with its pointer text (and `git status` would
            // then report the file as clean, because the pointer text
            // hashes to the pointer OID the index already holds).
            let mut args: Vec<&str> = vec!["checkout", "--"];
            args.extend(tracked.iter().map(|s| s.as_str()));
            let result = self.git_cmd(&args)?;
            if !result.success {
                return Err(GitError::CliError(result.stderr));
            }
        }

        if !untracked.is_empty() {
            let repo_root = self.path().canonicalize().map_err(GitError::Io)?;
            let mut failed: Vec<String> = Vec::new();

            for p in untracked {
                let full = repo_root.join(p);

                // Canonicalize the PARENT, never the path itself. Resolving the
                // full path follows a trailing symlink, and the delete then
                // lands on whatever the link points at — which is how
                // discarding an untracked link to a tracked directory used to
                // erase committed content. The parent still has to resolve for
                // the containment check below to mean anything.
                let (Some(parent), Some(name)) = (full.parent(), full.file_name()) else {
                    failed.push(p.clone());
                    continue;
                };
                let Ok(parent) = parent.canonicalize() else {
                    // Parent is gone, so there is nothing left at this path.
                    continue;
                };
                if !parent.starts_with(&repo_root) {
                    failed.push(p.clone());
                    continue;
                }
                let target = parent.join(name);

                // `symlink_metadata` does not follow the link, so a symlink is
                // classified as a symlink regardless of its target. Only a real
                // directory takes the recursive delete.
                let Ok(meta) = std::fs::symlink_metadata(&target) else {
                    continue; // already gone
                };
                let removed = if meta.file_type().is_dir() {
                    std::fs::remove_dir_all(&target)
                } else {
                    std::fs::remove_file(&target)
                };
                if removed.is_err() {
                    failed.push(p.clone());
                }
            }

            if !failed.is_empty() {
                return Err(GitError::DiscardFailed { paths: failed });
            }
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn create_repo_with_committed_file() -> (tempfile::TempDir, Repository) {
        let dir = tempfile::tempdir().unwrap();
        let git_repo = git2::Repository::init(dir.path()).unwrap();
        // Windows CI sets core.autocrlf=true globally; checkout-backed
        // operations would rewrite \n to \r\n and break content asserts.
        git_repo
            .config()
            .unwrap()
            .set_str("core.autocrlf", "false")
            .unwrap();
        let sig = git2::Signature::now("Test", "test@test.com").unwrap();

        let file_path = dir.path().join("existing.txt");
        fs::write(&file_path, "original content\n").unwrap();
        let mut index = git_repo.index().unwrap();
        index.add_path(Path::new("existing.txt")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = git_repo.find_tree(tree_id).unwrap();
        git_repo
            .commit(Some("HEAD"), &sig, &sig, "Initial commit", &tree, &[])
            .unwrap();

        let repo = Repository::open(dir.path()).unwrap();
        (dir, repo)
    }

    #[test]
    fn test_file_statuses_clean() {
        let (_dir, repo) = create_repo_with_committed_file();
        let statuses = repo.file_statuses().unwrap();
        assert!(statuses.is_empty());
    }

    #[test]
    fn test_file_statuses_modified() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::write(dir.path().join("existing.txt"), "modified\n").unwrap();
        let statuses = repo.file_statuses().unwrap();
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].status, "modified");
        assert!(!statuses[0].is_staged);
    }

    #[test]
    fn test_file_statuses_new_file() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::write(dir.path().join("new.txt"), "new file\n").unwrap();
        let statuses = repo.file_statuses().unwrap();
        let new = statuses.iter().find(|s| s.path == "new.txt").unwrap();
        assert_eq!(new.status, "new");
        assert!(!new.is_staged);
    }

    #[test]
    fn test_file_statuses_staged_file_modified_again_lists_both_sides() {
        // `git status --short` shows "MM existing.txt": one index-side change
        // and a further workdir-side change on the same path. Both must be
        // visible, otherwise the Unstaged list hides the second edit.
        let (dir, repo) = create_repo_with_committed_file();
        fs::write(dir.path().join("existing.txt"), "staged\n").unwrap();
        repo.stage_files(&["existing.txt".to_string()]).unwrap();
        fs::write(dir.path().join("existing.txt"), "staged + more\n").unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert!(
            statuses
                .iter()
                .any(|s| s.path == "existing.txt" && s.status == "modified" && s.is_staged),
            "staged change missing, got {statuses:?}"
        );
        assert!(
            statuses
                .iter()
                .any(|s| s.path == "existing.txt" && s.status == "modified" && !s.is_staged),
            "further unstaged edit missing, got {statuses:?}"
        );
        assert_eq!(
            statuses.len(),
            2,
            "expected exactly one row per side, got {statuses:?}"
        );
    }

    #[test]
    fn test_file_statuses_staged_new_file_modified_again_lists_both_sides() {
        // "AM" — a staged addition that was edited before committing.
        let (dir, repo) = create_repo_with_committed_file();
        fs::write(dir.path().join("new.txt"), "first\n").unwrap();
        repo.stage_files(&["new.txt".to_string()]).unwrap();
        fs::write(dir.path().join("new.txt"), "first + more\n").unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert!(
            statuses
                .iter()
                .any(|s| s.path == "new.txt" && s.status == "new" && s.is_staged),
            "staged addition missing, got {statuses:?}"
        );
        assert!(
            statuses
                .iter()
                .any(|s| s.path == "new.txt" && s.status == "modified" && !s.is_staged),
            "further unstaged edit missing, got {statuses:?}"
        );
        assert_eq!(
            statuses.len(),
            2,
            "expected exactly one row per side, got {statuses:?}"
        );
    }

    #[test]
    fn test_file_statuses_staged_rename_is_renamed_not_delete_add() {
        let (dir, repo) = create_repo_with_committed_file();
        // Same content under a new path — git treats this as a rename once
        // staged (OID match + rename detection).
        fs::rename(
            dir.path().join("existing.txt"),
            dir.path().join("renamed.txt"),
        )
        .unwrap();
        repo.stage_all().unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert!(
            statuses
                .iter()
                .any(|s| s.path == "renamed.txt" && s.status == "renamed" && s.is_staged),
            "expected staged rename at renamed.txt, got {statuses:?}"
        );
        assert!(
            !statuses
                .iter()
                .any(|s| s.path == "existing.txt" && s.status == "deleted"),
            "old path must not appear as a separate deleted entry, got {statuses:?}"
        );
    }

    /// A rename whose content was also edited (similarity < 100%) is the case
    /// libgit2 flags as BOTH `INDEX_RENAMED` and `INDEX_MODIFIED`. It must be
    /// reported as a single `renamed` row at the NEW path — not a `modified`
    /// row at the old path. This mirrors a renamed Unity scene whose
    /// serialized YAML changed along with the filename.
    #[test]
    fn test_file_statuses_rewrite_rename_is_renamed_at_new_path() {
        let dir = tempfile::tempdir().unwrap();
        let git_repo = git2::Repository::init(dir.path()).unwrap();
        git_repo
            .config()
            .unwrap()
            .set_str("core.autocrlf", "false")
            .unwrap();
        let sig = git2::Signature::now("Test", "test@test.com").unwrap();

        // Many identical lines so a couple of edits keep similarity > 50%
        // (detected as rename) but < 100% (also flagged modified).
        let original: String = (0..40)
            .map(|i| format!("line {i}: some stable serialized content\n"))
            .collect();
        fs::write(dir.path().join("old.txt"), &original).unwrap();
        let mut index = git_repo.index().unwrap();
        index.add_path(Path::new("old.txt")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = git_repo.find_tree(tree_id).unwrap();
        git_repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();
        drop(tree);

        // Rename + a small edit to the content.
        let mut edited = original.clone();
        edited.push_str("an extra trailing line\n");
        fs::remove_file(dir.path().join("old.txt")).unwrap();
        fs::write(dir.path().join("new.txt"), &edited).unwrap();
        drop(git_repo);

        let repo = Repository::open(dir.path()).unwrap();
        repo.stage_all().unwrap();
        let statuses = repo.file_statuses().unwrap();

        assert!(
            statuses.iter().any(|s| s.path == "new.txt"
                && s.status == "renamed"
                && s.is_staged),
            "rewrite rename must be a single renamed row at new path, got {statuses:?}"
        );
        assert!(
            !statuses.iter().any(|s| s.path == "old.txt"),
            "old path must not appear, got {statuses:?}"
        );
    }

    #[test]
    fn test_file_statuses_workdir_rename_is_renamed_not_delete_add() {
        let (dir, repo) = create_repo_with_committed_file();
        // Unstaged rename on disk (delete + create same content), not git mv.
        fs::rename(
            dir.path().join("existing.txt"),
            dir.path().join("renamed.txt"),
        )
        .unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert!(
            statuses
                .iter()
                .any(|s| s.path == "renamed.txt" && s.status == "renamed" && !s.is_staged),
            "expected workdir rename at renamed.txt, got {statuses:?}"
        );
        assert!(
            !statuses
                .iter()
                .any(|s| s.path == "existing.txt" && s.status == "deleted"),
            "old path must not appear as a separate deleted entry, got {statuses:?}"
        );
    }

    /// One click on a workdir rename row must stage the whole rename. Sending
    /// only the new path (what the list shows) would stage half of it: git
    /// records the addition while the deletion of the old path stays unstaged,
    /// and git pairs them into a rename only once both sides are staged — two
    /// clicks for one rename.
    #[test]
    fn test_stage_new_path_of_workdir_rename_stages_the_deletion_too() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::rename(
            dir.path().join("existing.txt"),
            dir.path().join("renamed.txt"),
        )
        .unwrap();

        repo.stage_files(&["renamed.txt".to_string()]).unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert_eq!(
            statuses.len(),
            1,
            "staging the new path must stage both sides, got {statuses:?}"
        );
        assert_eq!(statuses[0].path, "renamed.txt");
        assert_eq!(statuses[0].status, "renamed");
        assert!(statuses[0].is_staged);

        // The Staged list is what the user actually sees: one R row, not a
        // stray A plus a D still sitting in Unstaged.
        let staged = repo.diff_stats_index().unwrap();
        assert_eq!(staged.len(), 1, "staged stats: {staged:?}");
        assert_eq!(staged[0].path, "renamed.txt");
        assert_eq!(staged[0].status, "renamed");
        assert_eq!(staged[0].old_path.as_deref(), Some("existing.txt"));
        assert!(repo.diff_stats_workdir().unwrap().is_empty());
    }

    /// The inverse direction must work as well, for callers that hold the old
    /// path (a row opened from the index side, or a multi-select that includes
    /// the deletion).
    #[test]
    fn test_stage_old_path_of_workdir_rename_stages_the_new_path_too() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::rename(
            dir.path().join("existing.txt"),
            dir.path().join("renamed.txt"),
        )
        .unwrap();

        repo.stage_files(&["existing.txt".to_string()]).unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert_eq!(statuses.len(), 1, "got {statuses:?}");
        assert_eq!(statuses[0].path, "renamed.txt");
        assert_eq!(statuses[0].status, "renamed");
        assert!(statuses[0].is_staged);
    }

    /// A rename whose content was also edited (similarity < 100%) is the
    /// `renames_from_rewrites` case: it must still stage as one row in one
    /// click, mirroring a renamed Unity scene whose serialized YAML changed.
    #[test]
    fn test_stage_rewrite_rename_in_one_call() {
        let dir = tempfile::tempdir().unwrap();
        let git_repo = git2::Repository::init(dir.path()).unwrap();
        git_repo
            .config()
            .unwrap()
            .set_str("core.autocrlf", "false")
            .unwrap();
        let sig = git2::Signature::now("Test", "test@test.com").unwrap();

        let original: String = (0..40)
            .map(|i| format!("line {i}: some stable serialized content\n"))
            .collect();
        fs::write(dir.path().join("old.txt"), &original).unwrap();
        let mut index = git_repo.index().unwrap();
        index.add_path(Path::new("old.txt")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = git_repo.find_tree(tree_id).unwrap();
        git_repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();
        drop(tree);

        let mut edited = original.clone();
        edited.push_str("an extra trailing line\n");
        fs::remove_file(dir.path().join("old.txt")).unwrap();
        fs::write(dir.path().join("new.txt"), &edited).unwrap();
        drop(git_repo);

        let repo = Repository::open(dir.path()).unwrap();
        repo.stage_files(&["new.txt".to_string()]).unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert_eq!(statuses.len(), 1, "got {statuses:?}");
        assert_eq!(statuses[0].path, "new.txt");
        assert_eq!(statuses[0].status, "renamed");
        assert!(statuses[0].is_staged);
    }

    /// The reverse of the above: unstaging a staged rename must undo both
    /// sides in one call. Dropping only the new path from the index leaves the
    /// deletion of the old path *staged*, so the pair still reads as a staged
    /// rename — the same two-click problem as staging, mirrored.
    #[test]
    fn test_unstage_staged_rename_restores_both_sides() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::rename(
            dir.path().join("existing.txt"),
            dir.path().join("renamed.txt"),
        )
        .unwrap();
        repo.stage_files(&["renamed.txt".to_string()]).unwrap();
        assert_eq!(repo.file_statuses().unwrap().len(), 1);

        repo.unstage_files(&["renamed.txt".to_string()]).unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert_eq!(
            statuses.len(),
            1,
            "unstaging the new path must undo both sides, got {statuses:?}"
        );
        assert_eq!(statuses[0].path, "renamed.txt");
        assert_eq!(statuses[0].status, "renamed");
        assert!(!statuses[0].is_staged);

        // Nothing may remain staged — the old path has to be back in the index.
        assert!(repo.diff_stats_index().unwrap().is_empty());
    }

    #[test]
    fn test_unstage_old_path_of_staged_rename_restores_the_pair() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::rename(
            dir.path().join("existing.txt"),
            dir.path().join("renamed.txt"),
        )
        .unwrap();
        repo.stage_files(&["renamed.txt".to_string()]).unwrap();

        repo.unstage_files(&["existing.txt".to_string()]).unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert_eq!(statuses.len(), 1, "got {statuses:?}");
        assert_eq!(statuses[0].path, "renamed.txt");
        assert_eq!(statuses[0].status, "renamed");
        assert!(!statuses[0].is_staged);
        assert!(repo.diff_stats_index().unwrap().is_empty());
    }

    /// Stage then unstage a rewrite rename (the renamed-Unity-scene case) and
    /// end exactly where it started: one unstaged rename row, index clean.
    #[test]
    fn test_stage_then_unstage_rewrite_rename_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let git_repo = git2::Repository::init(dir.path()).unwrap();
        git_repo
            .config()
            .unwrap()
            .set_str("core.autocrlf", "false")
            .unwrap();
        let sig = git2::Signature::now("Test", "test@test.com").unwrap();

        let original: String = (0..40)
            .map(|i| format!("line {i}: some stable serialized content\n"))
            .collect();
        fs::write(dir.path().join("old.txt"), &original).unwrap();
        let mut index = git_repo.index().unwrap();
        index.add_path(Path::new("old.txt")).unwrap();
        index.write().unwrap();
        let tree_id = index.write_tree().unwrap();
        let tree = git_repo.find_tree(tree_id).unwrap();
        git_repo
            .commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();
        drop(tree);

        let mut edited = original.clone();
        edited.push_str("an extra trailing line\n");
        fs::remove_file(dir.path().join("old.txt")).unwrap();
        fs::write(dir.path().join("new.txt"), &edited).unwrap();
        drop(git_repo);

        let repo = Repository::open(dir.path()).unwrap();

        repo.stage_files(&["new.txt".to_string()]).unwrap();
        assert_eq!(repo.file_statuses().unwrap().len(), 1);
        assert!(!repo.diff_stats_index().unwrap().is_empty());

        repo.unstage_files(&["new.txt".to_string()]).unwrap();

        let statuses = repo.file_statuses().unwrap();
        assert_eq!(statuses.len(), 1, "got {statuses:?}");
        assert_eq!(statuses[0].path, "new.txt");
        assert_eq!(statuses[0].status, "renamed");
        assert!(!statuses[0].is_staged);
        assert!(repo.diff_stats_index().unwrap().is_empty());
    }

    /// Discarding a workdir rename by its new path must not leave the working
    /// tree with neither file: the new side is untracked (so it is deleted) and
    /// the old side is a deletion that only gets restored if it is asked for.
    #[test]
    fn test_discard_workdir_rename_restores_the_old_path() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::rename(
            dir.path().join("existing.txt"),
            dir.path().join("renamed.txt"),
        )
        .unwrap();

        repo.discard_files(&["renamed.txt".to_string()]).unwrap();

        assert!(
            !dir.path().join("renamed.txt").exists(),
            "the renamed file should be gone"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("existing.txt")).unwrap(),
            "original content\n",
            "the old path must be restored from the index"
        );
        assert!(
            repo.file_statuses().unwrap().is_empty(),
            "discard should clean up"
        );
    }

    #[test]
    fn test_stage_and_unstage_files() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::write(dir.path().join("existing.txt"), "modified\n").unwrap();

        repo.stage_files(&["existing.txt".to_string()]).unwrap();
        let statuses = repo.file_statuses().unwrap();
        let staged = statuses.iter().find(|s| s.path == "existing.txt").unwrap();
        assert!(staged.is_staged);

        repo.unstage_files(&["existing.txt".to_string()]).unwrap();
        let statuses = repo.file_statuses().unwrap();
        let unstaged = statuses.iter().find(|s| s.path == "existing.txt").unwrap();
        assert!(!unstaged.is_staged);
    }

    #[test]
    fn test_stage_all() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::write(dir.path().join("existing.txt"), "modified\n").unwrap();
        fs::write(dir.path().join("new.txt"), "new file\n").unwrap();

        repo.stage_all().unwrap();
        let statuses = repo.file_statuses().unwrap();
        assert!(statuses.iter().all(|s| s.is_staged));
    }

    #[test]
    fn test_discard_files_restores_modified_to_index() {
        let (dir, repo) = create_repo_with_committed_file();
        // Working-tree change with nothing staged → discard reverts it.
        fs::write(dir.path().join("existing.txt"), "modified\n").unwrap();

        repo.discard_files(&["existing.txt".to_string()]).unwrap();

        let content = fs::read_to_string(dir.path().join("existing.txt")).unwrap();
        assert_eq!(
            content, "original content\n",
            "discard should restore from index"
        );
        let statuses = repo.file_statuses().unwrap();
        assert!(statuses.is_empty(), "no pending changes after discard");
    }

    #[test]
    fn test_discard_files_deletes_untracked() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::write(dir.path().join("junk.txt"), "garbage\n").unwrap();

        repo.discard_files(&["junk.txt".to_string()]).unwrap();

        assert!(
            !dir.path().join("junk.txt").exists(),
            "untracked file should be deleted"
        );
    }

    #[test]
    fn test_discard_files_preserves_staged_content() {
        // Stage a change, then make a further unstaged change. Discard must
        // only reset the working tree to the staged version, not to HEAD.
        let (dir, repo) = create_repo_with_committed_file();
        fs::write(dir.path().join("existing.txt"), "staged\n").unwrap();
        repo.stage_files(&["existing.txt".to_string()]).unwrap();
        fs::write(dir.path().join("existing.txt"), "staged + more\n").unwrap();

        repo.discard_files(&["existing.txt".to_string()]).unwrap();

        let content = fs::read_to_string(dir.path().join("existing.txt")).unwrap();
        assert_eq!(content, "staged\n", "discard should keep staged content");
    }

    #[test]
    fn test_discard_files_ignores_clean_paths() {
        // Path with no pending change is a no-op; must not error.
        let (_dir, repo) = create_repo_with_committed_file();
        repo.discard_files(&["existing.txt".to_string()]).unwrap();
    }

    #[test]
    fn test_unstage_all() {
        let (dir, repo) = create_repo_with_committed_file();

        // Modify existing file and create a new file
        fs::write(dir.path().join("existing.txt"), "modified\n").unwrap();
        fs::write(dir.path().join("new.txt"), "new file\n").unwrap();

        // Stage both files
        repo.stage_files(&["existing.txt".to_string(), "new.txt".to_string()])
            .unwrap();
        let statuses = repo.file_statuses().unwrap();
        assert!(
            statuses.iter().all(|s| s.is_staged),
            "all files should be staged before unstage_all"
        );

        // Unstage all
        repo.unstage_all().unwrap();
        let statuses = repo.file_statuses().unwrap();
        assert!(
            statuses.iter().all(|s| !s.is_staged),
            "all files should be unstaged after unstage_all"
        );
        assert_eq!(statuses.len(), 2, "should still have 2 changed files");
    }

    // ── LFS filter round-trip ───────────────────────────────────────────
    //
    // libgit2 never runs the repo's configured clean/smudge filters, so
    // index writes through it would stage smudged bytes instead of the
    // pointer, and worktree restores would overwrite smudged files with
    // pointer text. These pin the CLI routing; they skip when git-lfs is
    // not installed.

    #[test]
    fn stage_commit_and_discard_lfs_file_round_trip_through_filters() {
        let Some((_tmp, work)) = crate::test_support::create_lfs_repo_with_fetched_branch() else {
            return;
        };
        // Onto the freshly fetched branch via the CLI (checkout has its own
        // LFS tests in operations.rs).
        crate::test_support::run_git(&work, &["checkout", "-q", "feature"]);
        let repo = Repository::open(&work).unwrap();
        assert_eq!(
            fs::read_to_string(work.join("asset.bin")).unwrap(),
            crate::test_support::LFS_FEATURE_CONTENT,
            "precondition: feature's LFS file is smudged"
        );

        // Stage + commit an edit: the committed blob must be the pointer,
        // not the raw edited bytes.
        fs::write(work.join("asset.bin"), "EDITED-ASSET").unwrap();
        repo.stage_files(&["asset.bin".to_string()]).unwrap();
        repo.create_commit("edit asset").unwrap();
        let blob =
            crate::test_support::run_git_capture(&work, &["cat-file", "-p", "HEAD:asset.bin"]);
        assert!(
            blob.starts_with("version https://git-lfs.github.com/spec/v1"),
            "staged+committed blob must be an LFS pointer, got: {blob:?}"
        );

        // Discard a further edit: the working tree must come back as the
        // smudged (real) content, not the pointer text.
        fs::write(work.join("asset.bin"), "DIRTY").unwrap();
        repo.discard_files(&["asset.bin".to_string()]).unwrap();
        let content = fs::read_to_string(work.join("asset.bin")).unwrap();
        assert_eq!(
            content, "EDITED-ASSET",
            "discard must restore the smudged content, not the pointer"
        );
    }

    // ── Discarding untracked symlinks ─────────────────────────────────────
    //
    // `git status` reports an untracked symlink as `WT_NEW`, so discarding
    // one lands in the delete branch. The link is what the user asked to
    // remove; whatever it points at is not part of the request. These tests
    // exist because resolving the link before deciding what to delete once
    // destroyed committed content — see `discard_files`.
    //
    // Unix-gated: creating a symlink on Windows needs elevation, so these
    // would fail for an unrelated reason on the CI matrix's third leg.

    #[cfg(unix)]
    #[test]
    fn test_discard_untracked_symlink_keeps_target_dir() {
        let (dir, repo) = create_repo_with_committed_file();
        fs::create_dir(dir.path().join("tracked_dir")).unwrap();
        fs::write(dir.path().join("tracked_dir/important.txt"), "keep me\n").unwrap();
        repo.stage_files(&["tracked_dir/important.txt".to_string()])
            .unwrap();

        std::os::unix::fs::symlink("tracked_dir", dir.path().join("link")).unwrap();
        repo.discard_files(&["link".to_string()]).unwrap();

        assert!(
            dir.path().join("tracked_dir/important.txt").exists(),
            "discarding the link must not delete the directory it points at"
        );
        assert!(
            fs::symlink_metadata(dir.path().join("link")).is_err(),
            "the link itself should be gone"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_discard_untracked_symlink_keeps_target_file() {
        let (dir, repo) = create_repo_with_committed_file();
        std::os::unix::fs::symlink("existing.txt", dir.path().join("link.txt")).unwrap();

        repo.discard_files(&["link.txt".to_string()]).unwrap();

        assert_eq!(
            fs::read_to_string(dir.path().join("existing.txt")).unwrap(),
            "original content\n",
            "discarding the link must leave the file it points at untouched"
        );
        assert!(fs::symlink_metadata(dir.path().join("link.txt")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn test_discard_untracked_symlink_pointing_outside_repo() {
        let (dir, repo) = create_repo_with_committed_file();
        let outside = tempfile::tempdir().unwrap();
        let outside_file = outside.path().join("untouchable.txt");
        fs::write(&outside_file, "not ours\n").unwrap();

        std::os::unix::fs::symlink(&outside_file, dir.path().join("escape")).unwrap();
        repo.discard_files(&["escape".to_string()]).unwrap();

        assert!(
            outside_file.exists(),
            "a link out of the repo must not delete anything outside it"
        );
        assert!(
            fs::symlink_metadata(dir.path().join("escape")).is_err(),
            "the link is inside the repo, so removing it is exactly what was asked"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_discard_untracked_broken_symlink() {
        let (dir, repo) = create_repo_with_committed_file();
        std::os::unix::fs::symlink("nowhere.txt", dir.path().join("dangling")).unwrap();

        repo.discard_files(&["dangling".to_string()]).unwrap();

        assert!(
            fs::symlink_metadata(dir.path().join("dangling")).is_err(),
            "a dangling link has no target to canonicalize, and still has to go"
        );
    }

    #[test]
    fn test_discard_untracked_directory_path_is_a_no_op() {
        // Pins the reason the recursive-delete branch is unreachable for real
        // directories: `status_file` refuses a directory ("ambiguous path"), so
        // the path is skipped before any delete. `file_statuses` recurses
        // untracked directories, so the UI only ever sends the files inside.
        // Worth a test because the alternative reading — "directories are
        // deleted recursively" — is what made the symlink bug above dangerous.
        let (dir, repo) = create_repo_with_committed_file();
        fs::create_dir_all(dir.path().join("scratch/nested")).unwrap();
        fs::write(dir.path().join("scratch/nested/a.txt"), "temp\n").unwrap();

        repo.discard_files(&["scratch".to_string()]).unwrap();
        assert!(dir.path().join("scratch/nested/a.txt").exists());

        // The file path, which is what the UI actually reports, does delete.
        repo.discard_files(&["scratch/nested/a.txt".to_string()])
            .unwrap();
        assert!(!dir.path().join("scratch/nested/a.txt").exists());
    }

    /// A discard that cannot delete has to say so — reporting success tells the
    /// user their working tree is clean while the file is still on disk.
    ///
    /// Unix-gated: the unwritable-directory trick is a POSIX mode bit, and on
    /// Windows the delete would simply succeed.
    #[cfg(unix)]
    #[test]
    fn test_discard_reports_paths_it_could_not_delete() {
        use std::os::unix::fs::PermissionsExt;

        let (dir, repo) = create_repo_with_committed_file();
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("stuck.txt"), "can't touch this\n").unwrap();

        // Read + execute only: the entry is visible but cannot be unlinked.
        fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();

        // Mode bits don't apply to root, which would make the delete succeed
        // and this assertion a false red. Probe before asserting.
        let unwritable = fs::write(locked.join("probe.txt"), "x").is_err();

        let result = repo.discard_files(&["locked/stuck.txt".to_string()]);

        // Restore write permission so the TempDir can clean itself up.
        fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();

        if !unwritable {
            return; // running as root — nothing to assert
        }
        match result.unwrap_err() {
            GitError::DiscardFailed { paths } => {
                assert_eq!(paths, vec!["locked/stuck.txt".to_string()]);
            }
            other => panic!("expected DiscardFailed, got {other:?}"),
        }
    }
}
