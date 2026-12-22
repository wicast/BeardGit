//! Commit walking and history retrieval.
//!
//! Extends [`Repository`] with methods to walk the full commit graph or to
//! retrieve individual commits by OID. Filtering by branch, author, message,
//! or SHA prefix is provided via [`Repository::walk_commits_filtered`].

use std::collections::HashMap;

use serde::Serialize;

use crate::{error::GitError, ref_filter::is_hidden_ref, repository::Repository};

/// Serialisable snapshot of a single git commit.
#[derive(Debug, Clone, Serialize)]
pub struct CommitInfo {
    /// Full SHA-1 OID as a hex string.
    pub oid: String,
    /// First line of the commit message.
    pub summary: String,
    /// Remainder of the commit message after the summary line.
    pub body: String,
    /// Author display name.
    pub author: String,
    /// Author e-mail address.
    pub email: String,
    /// Unix timestamp (seconds since epoch) of the author date.
    pub timestamp: i64,
    /// Unix timestamp (seconds since epoch) of the committer date. Differs
    /// from `timestamp` for rebased / cherry-picked / amended commits.
    pub commit_timestamp: i64,
    /// OIDs of parent commits (empty for root commits, two entries for merges).
    pub parents: Vec<String>,
    /// Fully-qualified ref names (`refs/heads/main`, `refs/tags/v1.0`, …)
    /// that point directly at this commit.
    pub refs: Vec<String>,
}

/// Extract a [`CommitInfo`] from a libgit2 commit and its OID.
fn commit_to_info(
    commit: &git2::Commit,
    oid: git2::Oid,
    ref_map: &std::collections::HashMap<String, Vec<String>>,
) -> CommitInfo {
    let summary = commit.summary().unwrap_or("").to_owned();
    let body = commit.body().unwrap_or("").to_owned();
    let author = commit.author().name().unwrap_or("").to_owned();
    let email = commit.author().email().unwrap_or("").to_owned();
    // `commit.time()` is the *committer* time in libgit2, not the author
    // time. Read each signature explicitly so the two dates stay distinct.
    let timestamp = commit.author().when().seconds();
    let commit_timestamp = commit.committer().when().seconds();
    let parents: Vec<String> = commit.parent_ids().map(|id| id.to_string()).collect();
    let refs = ref_map.get(&oid.to_string()).cloned().unwrap_or_default();
    CommitInfo {
        oid: oid.to_string(),
        summary,
        body,
        author,
        email,
        timestamp,
        commit_timestamp,
        parents,
        refs,
    }
}

/// Build a map from OID (as string) → list of fully-qualified ref names
/// pointing to it (`refs/heads/main`, `refs/remotes/origin/main`,
/// `refs/tags/v1.0`, …), with a literal `HEAD` prepended to the checked-out
/// commit's list. libgit2's reference iterator only yields enumerated refs —
/// the HEAD pseudo-ref is not one of them — so it is resolved separately.
///
/// `Reference::name`, not `shorthand`: the stripped form (`main`, `origin/main`,
/// `v1.0`) is ambiguous — a tag and a same-named branch collapse to one string,
/// so the graph renderer classified tags as branches and coloured them with the
/// branch badge. Qualification is what every downstream consumer keys on
/// (`GraphLayout::tag_sync_states`, `graph_cache::ref_snapshot`, and the
/// frontend `refKind`/`refLabel` pair).
fn build_ref_map(repo: &git2::Repository) -> HashMap<String, Vec<String>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();

    if let Ok(references) = repo.references() {
        for reference in references.flatten() {
            if is_hidden_ref(reference.name().unwrap_or("")) {
                continue;
            }
            // Resolve symbolic refs to their target
            let target_oid = if let Some(oid) = reference.target() {
                oid
            } else if let Ok(resolved) = reference.resolve() {
                if let Some(oid) = resolved.target() {
                    oid
                } else {
                    continue;
                }
            } else {
                continue;
            };

            let name = reference
                .name()
                .unwrap_or_else(|| reference.shorthand().unwrap_or("unknown"))
                .to_owned();

            map.entry(target_oid.to_string()).or_default().push(name);
        }
    }

    // libgit2's reference iterator yields only the refs it can enumerate from
    // the ref store — the HEAD pseudo-ref at the repository root is not one of
    // them. Resolve it explicitly and tag the checked-out commit: the graph
    // renderer keys its current-commit marker on a literal "HEAD" entry, and
    // `GraphLayout::compute` keys the HEAD lane tint on the same string.
    if let Ok(head) = repo.head()
        && let Some(oid) = head.target()
    {
        map.entry(oid.to_string())
            .or_default()
            .insert(0, "HEAD".to_string());
    }

    map
}

/// Return the fully-qualified refs that point at `target` without
/// materialising the full repository-wide ref map. O(refs) but with a single
/// pass and no map allocation per OID — used by [`Repository::get_commit`]
/// which only needs the refs of a single commit. See [`build_ref_map`] for
/// why the qualified name (not `shorthand`) is the contract here.
fn refs_for_oid(repo: &git2::Repository, target: git2::Oid) -> Vec<String> {
    let mut hits = Vec::new();
    if let Ok(references) = repo.references() {
        for reference in references.flatten() {
            let name = reference
                .name()
                .unwrap_or_else(|| reference.shorthand().unwrap_or("unknown"));
            if is_hidden_ref(name) {
                continue;
            }
            let oid = match reference.target() {
                Some(oid) => oid,
                None => match reference.resolve().ok().and_then(|r| r.target()) {
                    Some(oid) => oid,
                    None => continue,
                },
            };
            if oid != target {
                continue;
            }
            hits.push(name.to_owned());
        }
    }

    // Mirror `build_ref_map`: the HEAD pseudo-ref is not yielded by the
    // reference iterator, so tag the checked-out commit explicitly. The
    // walk path and this single-commit path must agree on the ref list.
    if let Ok(head) = repo.head()
        && head.target() == Some(target)
    {
        hits.insert(0, "HEAD".to_string());
    }

    hits
}

/// Result of [`Repository::simple_advance_commits`]: `Some((new_commits,
/// old_tip_refs))` when the range is a clean linear advance (new commits
/// newest-first, plus the refs now on the old tip), or `None` when it isn't and
/// the caller should fall back to a full rebuild.
pub type SimpleAdvance = Option<(Vec<CommitInfo>, Vec<String>)>;

/// Options controlling how [`Repository::walk_commits_with_options`] traverses
/// history.
///
/// `Default` reproduces the behaviour of [`Repository::walk_commits`]: all
/// refs are pushed as starting points and every parent edge is followed.
///
/// `Copy` still holds: the branch list is behind a shared slice reference.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommitWalkOptions<'a> {
    /// Follow only the first parent of each commit (like
    /// `git log --first-parent`). Commits reachable solely through second
    /// parents of merges are excluded from the walk. Note that the returned
    /// [`CommitInfo::parents`] still lists *all* parents of a merge — edge
    /// simplification for graph rendering happens in `graph-builder`.
    pub first_parent: bool,
    /// Walk only the history reachable from these branch tips instead of from
    /// every ref. Accepts local (`main`) and remote (`origin/main`) branch
    /// names, resolved like [`Repository::branch_commits`]. An empty slice
    /// means "all refs" (the default full-graph view); one entry reproduces
    /// the single-branch mainline view; several entries push one tip per
    /// branch so the walk covers the union of their reachable sets — the
    /// basis of the graph view's multi-branch filter.
    ///
    /// A local entry additionally walks from its upstream tracking tip, so a
    /// branch that is behind its remote still shows the commits a fetch
    /// brought down — see [`Repository::scope_tips`].
    ///
    /// Errors if *any* named branch does not exist, so a stale selection
    /// surfaces instead of silently rendering a partial graph.
    pub branches: &'a [String],
}

/// Push `oid` into a scope's tip set unless an equal tip is already there.
///
/// Deduplicating is not a micro-optimisation: a branch in sync with its
/// upstream resolves to the same commit twice, and
/// [`Repository::supports_anchored_pagination`] reads that *count* — without
/// the dedupe every tracked branch would look like a two-branch selection and
/// lose the O(limit) deep-scroll path.
fn push_tip(tips: &mut Vec<git2::Oid>, oid: git2::Oid) {
    if !tips.contains(&oid) {
        tips.push(oid);
    }
}

/// The tip of `branch`'s configured upstream, when it has one and it resolves.
///
/// `None` covers every way this can be a non-question: no
/// `branch.<name>.remote`/`merge` configured, the remote-tracking ref deleted
/// (`upstream_gone`), or a symbolic upstream with no target.
fn upstream_tip(repo: &git2::Repository, branch: &str) -> Option<git2::Oid> {
    let local = repo.find_branch(branch, git2::BranchType::Local).ok()?;
    local.upstream().ok()?.get().target()
}

impl Repository {
    /// Walk all commits reachable from any ref, skipping `offset` and returning at most `max_count`.
    ///
    /// Commits are returned in topological + time order (newest first). The first
    /// `offset` commits encountered during the walk are discarded before
    /// collecting up to `max_count` results, enabling pagination/windowing over
    /// the commit graph.
    pub fn walk_commits(
        &self,
        offset: usize,
        max_count: usize,
    ) -> Result<Vec<CommitInfo>, GitError> {
        self.walk_commits_with_options(offset, max_count, CommitWalkOptions::default())
    }

    /// Like [`Repository::walk_commits`] but parameterised by
    /// [`CommitWalkOptions`] (first-parent simplification, branch scoping).
    pub fn walk_commits_with_options(
        &self,
        offset: usize,
        max_count: usize,
        options: CommitWalkOptions<'_>,
    ) -> Result<Vec<CommitInfo>, GitError> {
        let repo = self.inner();
        let ref_map = build_ref_map(repo);

        let mut revwalk = repo.revwalk()?;
        revwalk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;
        if options.first_parent {
            revwalk.simplify_first_parent()?;
        }

        if options.branches.is_empty() {
            // Push all heads, remotes, and tags as starting points.
            if let Ok(refs) = repo.references() {
                for reference in refs.flatten() {
                    if is_hidden_ref(reference.name().unwrap_or("")) {
                        continue;
                    }
                    if let Some(oid) = reference.target() {
                        // Only push commit-ish objects; ignore failures silently.
                        let _ = revwalk.push(oid);
                    }
                }
            }
        } else {
            // Branch-scoped: walk only from the tips the selection resolves
            // to — one per selected branch, plus the upstream of each local
            // one. Several tips make libgit2's revwalk yield the union of
            // their reachable sets in one topological+time stream, which is
            // exactly the multi-branch graph view.
            for oid in self.scope_tips(options.branches)? {
                revwalk.push(oid)?;
            }
        }

        let mut commits = Vec::new();

        for (i, oid_result) in revwalk.enumerate() {
            if i < offset {
                continue;
            }
            if commits.len() >= max_count {
                break;
            }

            let oid = oid_result?;
            let commit = repo.find_commit(oid)?;
            commits.push(commit_to_info(&commit, oid, &ref_map));
        }

        Ok(commits)
    }

    /// Resolve a branch-scoped selection into the tips a walk starts from.
    ///
    /// Each entry is tried as a local branch, then as a remote-tracking one —
    /// the same order as [`Repository::branch_commits`], and what lets the
    /// scope list mix `main` with `origin/main`. A *listed* entry that
    /// resolves to neither is an error: the selection came from the UI, and a
    /// stale one should surface rather than silently render half a graph.
    ///
    /// A local entry additionally contributes its upstream tracking tip.
    /// Scoping to `feat/x` is a statement about that line of work, not about
    /// which end of it the local copy has caught up with, so commits a fetch
    /// landed in `origin/feat/x` — and nothing pulled — still belong in the
    /// picture. Two properties the callers depend on:
    ///
    ///   * Tips are deduplicated by OID, so a branch in sync with its remote
    ///     (the ordinary case) still yields exactly one tip — which is what
    ///     keeps the anchored pagination fast path available to it. The
    ///     persistent layout cache is untouched either way: it decides
    ///     cacheability from the *selection*, which stays one entry per branch
    ///     the user picked.
    ///   * An upstream that does not resolve is skipped, not raised.
    ///     `upstream_gone` is a normal repo state, and failing the whole walk
    ///     over a bonus tip would blank the canvas.
    fn scope_tips(&self, branches: &[String]) -> Result<Vec<git2::Oid>, GitError> {
        let repo = self.inner();
        let mut tips: Vec<git2::Oid> = Vec::with_capacity(branches.len());
        for branch in branches {
            let reference = repo
                .find_reference(&format!("refs/heads/{branch}"))
                .or_else(|_| repo.find_reference(&format!("refs/remotes/{branch}")))?;
            let oid = reference
                .target()
                .or_else(|| reference.resolve().ok().and_then(|r| r.target()))
                .ok_or_else(|| {
                    GitError::Git(git2::Error::from_str("Symbolic ref without target"))
                })?;
            push_tip(&mut tips, oid);

            if reference
                .name()
                .is_some_and(|name| name.starts_with("refs/heads/"))
                && let Some(upstream) = upstream_tip(repo, branch)
            {
                push_tip(&mut tips, upstream);
            }
        }
        Ok(tips)
    }

    /// Walk commits that follow `anchor` in the full history walk, without
    /// re-enumerating the commits before it — the basis for O(limit) deep-scroll
    /// pagination.
    ///
    /// `options.branches` is ignored (the anchor defines the tip); only
    /// `options.first_parent` selects the strategy:
    ///
    /// - **first-parent (the anchored fast path's only eligible mode):** a
    ///   first-parent walk is a linear chain, so this simply follows `parent(0)`
    ///   from the anchor for `max_count` commits. That is **O(max_count)** at any
    ///   depth — it never materialises the anchor's ancestry.
    /// - **non-first-parent:** falls back to a `TOPOLOGICAL | TIME` revwalk that
    ///   pushes only the anchor. Correct results, but a `TOPOLOGICAL` revwalk
    ///   buffers the anchor's whole reachable set before yielding, so it costs
    ///   O(commits below the anchor), not O(max_count). This branch exists only
    ///   to keep the method well-defined for every option shape; production never
    ///   reaches it (see `supports_anchored_pagination`, which requires
    ///   first-parent).
    ///
    /// # Correctness
    /// The result equals `walk_commits_with_options(pos_of(anchor) + 1,
    /// max_count, options)` **only when every commit the full walk emits after
    /// `anchor` is reachable from `anchor`** — guaranteed for a first-parent
    /// single-tip walk (a linear chain), and *not* in general (a multi-head or
    /// merge walk can interleave commits unreachable from the anchor into the
    /// tail). Callers must gate on [`Repository::supports_anchored_pagination`];
    /// the `anchored_*` tests below pin down both the equal and the divergent
    /// shapes.
    pub fn walk_commits_after_with_options(
        &self,
        anchor: &str,
        max_count: usize,
        options: CommitWalkOptions<'_>,
    ) -> Result<Vec<CommitInfo>, GitError> {
        let repo = self.inner();
        let ref_map = build_ref_map(repo);
        let anchor_oid = git2::Oid::from_str(anchor)?;

        if options.first_parent {
            // Linear chain: follow first parents from the anchor. O(max_count).
            let mut commits = Vec::with_capacity(max_count);
            let mut current = repo.find_commit(anchor_oid)?;
            while commits.len() < max_count {
                let Ok(parent) = current.parent(0) else {
                    break; // reached a root
                };
                let parent_oid = parent.id();
                commits.push(commit_to_info(&parent, parent_oid, &ref_map));
                current = parent;
            }
            return Ok(commits);
        }

        // Non-first-parent fallback: reproduce the sorted walk from the anchor.
        let mut revwalk = repo.revwalk()?;
        revwalk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;
        revwalk.push(anchor_oid)?;

        let mut commits = Vec::with_capacity(max_count);
        for oid_result in revwalk {
            if commits.len() >= max_count {
                break;
            }
            let oid = oid_result?;
            // The anchor is always the first commit the walk yields; drop it so
            // enumeration begins with the commit that follows it.
            if oid == anchor_oid {
                continue;
            }
            let commit = repo.find_commit(oid)?;
            commits.push(commit_to_info(&commit, oid, &ref_map));
        }

        Ok(commits)
    }

    /// Whether the anchored walk ([`Repository::walk_commits_after_with_options`])
    /// is provably equal to the offset walk for these `options` on this repo.
    ///
    /// Equality holds only when the full walk is a **strictly linear chain**, so
    /// that every commit after any anchor is reachable from it. Two independent
    /// facts force that:
    /// - **`first_parent` must be set.** Under `TOPOLOGICAL | TIME`, libgit2
    ///   *intermixes* the two sides of a merge (e.g. a merge of branches A and B
    ///   emits `[m, b2, a2, b1, a1, base]`). An anchor that lands on the A side
    ///   leaves B's commits pending in the tail — and they are not reachable from
    ///   the anchor, so a non-first-parent walk diverges even on a single-head
    ///   repo. First-parent simplification collapses the graph to one line, where
    ///   the tail is always the anchor's ancestry.
    /// - **The walk must push a single tip.** A branch-scoped walk pushes the
    ///   tip of each selected branch plus the upstream of each local one (see
    ///   [`Repository::scope_tips`]), so one selected branch is single-tip
    ///   only while it is in sync with its remote; a branch behind its remote
    ///   walks two tips. An all-refs walk is single-tip only when every ref
    ///   resolves to the same commit. With several tips, each contributes
    ///   its own first-parent chain and sibling tips interleave into the tail.
    ///
    /// Returns `Ok(false)` (→ use the offset walk) for every other shape. This is
    /// conservative: some non-linear histories happen to match, but only the
    /// linear case is *guaranteed*, and correctness must never depend on the fast
    /// path succeeding.
    pub fn supports_anchored_pagination(
        &self,
        options: CommitWalkOptions<'_>,
    ) -> Result<bool, GitError> {
        if !options.first_parent {
            return Ok(false);
        }
        // Branch-scoped: the resolved tip set decides, not the selection
        // length — one local branch drags its upstream tip along unless the
        // two already agree. Two tips mean two first-parent chains
        // interleaving into the tail, so the anchored walk would diverge from
        // the offset walk and the fast path must be declined.
        if !options.branches.is_empty() {
            return Ok(self.scope_tips(options.branches)?.len() == 1);
        }
        // All-refs walk: single-tip only when every pushed ref target is the
        // same commit. Mirrors the push set of `walk_commits_with_options`
        // (every `reference.target()` that is `Some`; symbolic refs are skipped).
        let repo = self.inner();
        let mut tip: Option<git2::Oid> = None;
        for reference in repo.references()? {
            let reference = reference?;
            if is_hidden_ref(reference.name().unwrap_or("")) {
                continue;
            }
            if let Some(oid) = reference.target() {
                match tip {
                    None => tip = Some(oid),
                    Some(t) if t == oid => {}
                    Some(_) => return Ok(false),
                }
            }
        }
        Ok(tip.is_some())
    }

    /// Walk commits filtered by criteria, skipping `offset` raw revwalk entries.
    ///
    /// Returns commits matching ALL filters in topological + time order
    /// (newest first). The first `offset` commits produced by the revwalk are
    /// discarded before filtering; up to `max_count` matching commits are
    /// returned afterwards. This enables windowed/paginated scans over filtered
    /// history.
    pub fn walk_commits_filtered(
        &self,
        offset: usize,
        max_count: usize,
        branch_filter: Option<&str>,
        author_filter: Option<&str>,
        message_filter: Option<&str>,
        sha_filter: Option<&str>,
    ) -> Result<Vec<CommitInfo>, GitError> {
        let repo = self.inner();
        let ref_map = build_ref_map(repo);
        let mut revwalk = repo.revwalk()?;
        revwalk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;

        if let Some(branch) = branch_filter {
            // Push only refs matching the branch filter
            let mut found = false;
            for reference in repo.references()? {
                let reference = reference?;
                if let Some(name) = reference.shorthand()
                    && name.to_lowercase().contains(&branch.to_lowercase())
                    && let Some(target) = reference.target()
                {
                    revwalk.push(target)?;
                    found = true;
                }
            }
            if !found {
                return Ok(vec![]); // No matching branches
            }
        } else {
            // Push all refs
            revwalk.push_glob("refs/heads/*")?;
            revwalk.push_glob("refs/remotes/*")?;
            revwalk.push_glob("refs/tags/*")?;
        }

        let mut commits = Vec::with_capacity(max_count);
        for (i, oid_result) in revwalk.enumerate() {
            if i < offset {
                continue;
            }
            if commits.len() >= max_count {
                break;
            }
            let oid = oid_result?;
            let commit = repo.find_commit(oid)?;

            // Apply author filter
            if let Some(author) = author_filter {
                let sig = commit.author();
                let name = sig.name().unwrap_or("");
                if !name.to_lowercase().contains(&author.to_lowercase()) {
                    continue;
                }
            }

            // Apply message filter
            if let Some(msg) = message_filter {
                let summary = commit.summary().unwrap_or("");
                if !summary.to_lowercase().contains(&msg.to_lowercase()) {
                    continue;
                }
            }

            // Apply SHA filter
            if let Some(sha) = sha_filter
                && !oid.to_string().starts_with(&sha.to_lowercase())
            {
                continue;
            }

            commits.push(commit_to_info(&commit, oid, &ref_map));
        }

        Ok(commits)
    }

    /// Walk commits reachable from a specific branch, up to `limit`.
    ///
    /// Resolves the branch name to a ref and walks from its tip.
    /// Works for both local (`main`) and remote (`origin/main`) branches.
    pub fn branch_commits(
        &self,
        branch_name: &str,
        limit: usize,
    ) -> Result<Vec<CommitInfo>, GitError> {
        let repo = self.inner();
        let ref_map = build_ref_map(repo);

        // Try local, then remote ref
        let reference = repo
            .find_reference(&format!("refs/heads/{branch_name}"))
            .or_else(|_| repo.find_reference(&format!("refs/remotes/{branch_name}")))?;

        let oid = reference
            .target()
            .ok_or_else(|| GitError::Git(git2::Error::from_str("Symbolic ref without target")))?;

        let mut revwalk = repo.revwalk()?;
        revwalk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;
        revwalk.push(oid)?;

        let mut commits = Vec::new();
        for oid_result in revwalk {
            if commits.len() >= limit {
                break;
            }
            let oid = oid_result?;
            let commit = repo.find_commit(oid)?;
            commits.push(commit_to_info(&commit, oid, &ref_map));
        }
        Ok(commits)
    }

    /// Collect the commits a "simple advance" added to a branch: everything on
    /// the first-parent chain from `new_tip` down to (but excluding) `old_tip`,
    /// plus the refs that now point at `old_tip`.
    ///
    /// This powers the incremental graph-refresh fast path
    /// ([`graph_builder::GraphLayout::try_prepend_simple_advance`]). It returns
    /// `Ok(None)` — meaning "not a simple advance; fall back to a full rebuild"
    /// — when:
    /// - `new_tip == old_tip` (nothing advanced),
    /// - the chain from `new_tip` to `old_tip` contains any commit without
    ///   exactly one parent (a merge or a root), or
    /// - `old_tip` isn't reached within `cap` commits (a deep jump, a rebase,
    ///   or a force-push — none representable as a linear prepend).
    ///
    /// New commits come back newest-first (`[0]` is `new_tip`) with their refs
    /// resolved by the same shared ref map the full graph walk uses, so a
    /// layout built incrementally from them matches a full rebuild's node refs.
    pub fn simple_advance_commits(
        &self,
        old_tip: &str,
        new_tip: &str,
        cap: usize,
    ) -> Result<SimpleAdvance, GitError> {
        if old_tip == new_tip {
            return Ok(None);
        }
        let repo = self.inner();
        let old_oid = git2::Oid::from_str(old_tip)?;
        let mut cur = git2::Oid::from_str(new_tip)?;
        let ref_map = build_ref_map(repo);

        let mut commits = Vec::new();
        while cur != old_oid {
            if commits.len() >= cap {
                return Ok(None); // too far away — not a linear advance
            }
            let commit = repo.find_commit(cur)?;
            if commit.parent_count() != 1 {
                return Ok(None); // merge or root in the range → not simple
            }
            commits.push(commit_to_info(&commit, cur, &ref_map));
            cur = commit.parent_id(0)?;
        }
        if commits.is_empty() {
            return Ok(None);
        }
        let old_tip_refs = ref_map.get(old_tip).cloned().unwrap_or_default();
        Ok(Some((commits, old_tip_refs)))
    }

    /// Return the merge base (best common ancestor) of two revisions, or
    /// `None` when they share no common history (unrelated roots).
    ///
    /// Both inputs are resolved with `revparse_single`, so branch names,
    /// tags, `HEAD`, and abbreviated/full SHAs all work. Read-only.
    pub fn merge_base(&self, a: &str, b: &str) -> Result<Option<String>, GitError> {
        let repo = self.inner();
        let a_oid = repo.revparse_single(a)?.peel_to_commit()?.id();
        let b_oid = repo.revparse_single(b)?.peel_to_commit()?.id();
        match repo.merge_base(a_oid, b_oid) {
            Ok(oid) => Ok(Some(oid.to_string())),
            // libgit2 returns an error when the two commits are on unrelated
            // histories; surface that as "no merge base" rather than an error.
            Err(_) => Ok(None),
        }
    }

    /// Walk the commits in `from..to` — reachable from `to` but not from
    /// `from` — newest-first, returning at most `limit`.
    ///
    /// Mirrors `git log from..to` / `git rev-list from..to`: the revwalk
    /// pushes `to` and hides `from`. Both endpoints are resolved with
    /// `revparse_single`, so branch names, tags, `HEAD`, and SHAs are
    /// accepted. When `anchor` is `Some` (the OID of the last commit already
    /// shown), the walk resumes *after* it — cheap "load more" pagination
    /// over a bounded divergence without re-sending earlier pages.
    pub fn commits_between(
        &self,
        from: &str,
        to: &str,
        limit: usize,
        anchor: Option<&str>,
    ) -> Result<Vec<CommitInfo>, GitError> {
        let repo = self.inner();
        let ref_map = build_ref_map(repo);

        let from_oid = repo.revparse_single(from)?.peel_to_commit()?.id();
        let to_oid = repo.revparse_single(to)?.peel_to_commit()?.id();

        let mut revwalk = repo.revwalk()?;
        revwalk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME)?;
        revwalk.push(to_oid)?;
        revwalk.hide(from_oid)?;

        // When no anchor is given we start collecting immediately; otherwise
        // we skip until we've passed the anchor commit.
        let mut seen_anchor = anchor.is_none();
        let mut commits = Vec::with_capacity(limit.min(1024));
        for oid_result in revwalk {
            let oid = oid_result?;
            if !seen_anchor {
                if anchor == Some(oid.to_string().as_str()) {
                    seen_anchor = true;
                }
                continue;
            }
            if commits.len() >= limit {
                break;
            }
            let commit = repo.find_commit(oid)?;
            commits.push(commit_to_info(&commit, oid, &ref_map));
        }
        Ok(commits)
    }

    /// Retrieve a single commit by its OID string.
    pub fn get_commit(&self, oid_str: &str) -> Result<CommitInfo, GitError> {
        let repo = self.inner();
        let oid = git2::Oid::from_str(oid_str)?;
        let commit = repo.find_commit(oid)?;
        // Avoid `build_ref_map` here — it walks every reference in the repo
        // even though we only need the refs touching this single OID. On
        // repos with many tags, click-to-load-commit was O(refs).
        let mut ref_map: HashMap<String, Vec<String>> = HashMap::new();
        let refs = refs_for_oid(repo, oid);
        if !refs.is_empty() {
            ref_map.insert(oid.to_string(), refs);
        }
        Ok(commit_to_info(&commit, oid, &ref_map))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ref_filter::set_hide_checkpoint_refs;
    use crate::test_support::create_repo_with_n_commits;

    /// A rebased/cherry-picked commit keeps the original author date but
    /// gets a new committer date. `CommitInfo` must expose both so the
    /// detail pane can show them separately.
    #[test]
    fn test_commit_info_exposes_author_and_committer_dates() {
        let dir = tempfile::tempdir().unwrap();
        let git_repo = git2::Repository::init(dir.path()).unwrap();
        let tree_oid = git_repo.index().unwrap().write_tree().unwrap();
        let tree = git_repo.find_tree(tree_oid).unwrap();
        let author_time = git2::Time::new(1_700_000_000, 0);
        let committer_time = git2::Time::new(1_700_100_000, 0);
        let author = git2::Signature::new("Author", "author@example.com", &author_time).unwrap();
        let committer =
            git2::Signature::new("Committer", "committer@example.com", &committer_time).unwrap();
        let oid = git_repo
            .commit(Some("HEAD"), &author, &committer, "both dates", &tree, &[])
            .unwrap();

        let repo = Repository::open(dir.path()).unwrap();
        let info = repo.get_commit(&oid.to_string()).unwrap();
        assert_eq!(info.timestamp, author_time.seconds());
        assert_eq!(info.commit_timestamp, committer_time.seconds());
        assert_ne!(info.timestamp, info.commit_timestamp);
    }

    #[test]
    fn checkpoint_refs_are_hidden_by_default() {
        let _guard = crate::ref_filter::TEST_LOCK.lock().unwrap();
        let (_dir, path) = create_repo_with_n_commits(5);
        let repo = Repository::open(&path).unwrap();
        let inner = repo.inner();

        // A commit reachable only through the checkpoint ref: it must
        // disappear from the graph walk while refs are hidden.
        let head_oid = inner.head().unwrap().target().unwrap();
        let head_commit = inner.find_commit(head_oid).unwrap();
        let tree = head_commit.tree().unwrap();
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        let checkpoint_oid = inner
            .commit(None, &sig, &sig, "checkpoint", &tree, &[&head_commit])
            .unwrap();
        inner
            .reference(
                "refs/orca/checkpoints/session/turn-deadbeef",
                checkpoint_oid,
                false,
                "checkpoint",
            )
            .unwrap();

        set_hide_checkpoint_refs(true);
        assert_eq!(repo.walk_commits(0, 100).unwrap().len(), 5);
        let detail = repo.get_commit(&checkpoint_oid.to_string()).unwrap();
        assert!(
            !detail
                .refs
                .iter()
                .any(|r| r.starts_with("refs/orca/checkpoints/")),
            "checkpoint ref must not decorate the commit"
        );

        set_hide_checkpoint_refs(false);
        assert_eq!(repo.walk_commits(0, 100).unwrap().len(), 6);
        let detail = repo.get_commit(&checkpoint_oid.to_string()).unwrap();
        assert!(
            detail
                .refs
                .iter()
                .any(|r| r.starts_with("refs/orca/checkpoints/")),
            "checkpoint ref should decorate the commit when enabled"
        );
        set_hide_checkpoint_refs(true);
    }

    #[test]
    fn test_walk_commits_returns_all() {
        let (_dir, path) = create_repo_with_n_commits(5);
        let repo = Repository::open(&path).unwrap();

        let commits = repo.walk_commits(0, 100).unwrap();
        assert_eq!(commits.len(), 5, "should return all 5 commits");
    }

    #[test]
    fn test_walk_commits_respects_offset() {
        let (_dir, path) = create_repo_with_n_commits(10);
        let repo = Repository::open(&path).unwrap();

        let all = repo.walk_commits(0, 100).unwrap();
        let skipped = repo.walk_commits(3, 100).unwrap();
        assert_eq!(all.len(), 10);
        assert_eq!(skipped.len(), 7);
        assert_eq!(
            skipped[0].oid, all[3].oid,
            "offset should skip the first 3 commits"
        );
    }

    #[test]
    fn test_walk_commits_offset_beyond_total_returns_empty() {
        let (_dir, path) = create_repo_with_n_commits(5);
        let repo = Repository::open(&path).unwrap();

        let result = repo.walk_commits(100, 100).unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn test_walk_commits_respects_max_count() {
        let (_dir, path) = create_repo_with_n_commits(10);
        let repo = Repository::open(&path).unwrap();

        let commits = repo.walk_commits(0, 3).unwrap();
        assert_eq!(commits.len(), 3, "should respect max_count of 3");
    }

    #[test]
    fn test_walk_commits_has_parent_info() {
        let (_dir, path) = create_repo_with_n_commits(3);
        let repo = Repository::open(&path).unwrap();

        let commits = repo.walk_commits(0, 100).unwrap();
        assert_eq!(commits.len(), 3);

        // Newest commit (index 0) should have one parent
        assert_eq!(commits[0].parents.len(), 1, "newest commit has 1 parent");
        // Middle commit should also have one parent
        assert_eq!(commits[1].parents.len(), 1, "middle commit has 1 parent");
        // Root commit should have no parents
        assert_eq!(commits[2].parents.len(), 0, "root commit has 0 parents");

        // Parent of commit[0] should be OID of commit[1]
        assert_eq!(commits[0].parents[0], commits[1].oid);
    }

    #[test]
    fn test_get_commit_by_oid() {
        let (_dir, path) = create_repo_with_n_commits(3);
        let repo = Repository::open(&path).unwrap();

        let commits = repo.walk_commits(0, 100).unwrap();
        assert!(!commits.is_empty());

        // Pick the middle commit
        let target = &commits[1];
        let fetched = repo.get_commit(&target.oid).unwrap();

        assert_eq!(fetched.oid, target.oid);
        assert_eq!(fetched.summary, target.summary);
        assert_eq!(fetched.author, target.author);
        assert_eq!(fetched.parents, target.parents);
    }

    #[test]
    fn test_refs_are_fully_qualified_so_tags_are_not_confused_with_branches() {
        let (_dir, path) = create_repo_with_n_commits(2);
        let git_repo = git2::Repository::open(&path).unwrap();

        let head_branch = git_repo.head().unwrap().shorthand().unwrap().to_string();
        let head_oid = git_repo.head().unwrap().target().unwrap();
        let head_commit = git_repo.find_commit(head_oid).unwrap();
        // Lightweight tag on the tip: `refs/tags/v1.0.0` has the same
        // `shorthand()` (`v1.0.0`) as `refs/heads/v1.0.0` would, so the
        // qualification is what keeps the two kinds apart.
        git_repo
            .tag_lightweight("v1.0.0", &head_commit.into_object(), false)
            .unwrap();

        let repo = Repository::open(&path).unwrap();
        let commits = repo.walk_commits(0, 100).unwrap();
        let tagged = commits
            .iter()
            .find(|c| c.oid == head_oid.to_string())
            .unwrap();

        let branch_ref = format!("refs/heads/{head_branch}");
        assert!(
            tagged.refs.iter().any(|r| r == branch_ref.as_str()),
            "expected branch ref {branch_ref} in {:?}",
            tagged.refs
        );
        assert!(
            tagged.refs.iter().any(|r| r == "HEAD"),
            "the checked-out commit must carry HEAD in its refs: {:?}",
            tagged.refs
        );
        // A commit below HEAD is not the checked-out one.
        let older = commits
            .iter()
            .find(|c| c.oid != head_oid.to_string())
            .expect("repo has more than one commit");
        assert!(
            older.refs.iter().all(|r| r != "HEAD"),
            "only the checked-out commit carries HEAD: {:?}",
            older.refs
        );
        assert!(
            tagged.refs.iter().any(|r| r == "refs/tags/v1.0.0"),
            "expected tag ref refs/tags/v1.0.0 in {:?}",
            tagged.refs
        );
        assert!(
            tagged.refs.iter().all(|r| r != "v1.0.0"),
            "shorthand tag name must not leak into the ref list: {:?}",
            tagged.refs
        );

        // The single-commit path must agree with the walk path.
        let single = repo.get_commit(&tagged.oid).unwrap();
        assert_eq!(single.refs, tagged.refs);
    }

    #[test]
    fn test_walk_commits_first_parent_skips_merged_branch_commits() {
        let (_dir, path) = crate::test_support::create_repo_with_merged_branch();
        let repo = Repository::open(&path).unwrap();

        // Default walk sees the whole graph: merge + feature + 2 mainline.
        let all = repo.walk_commits(0, 100).unwrap();
        assert_eq!(all.len(), 4);
        assert!(all.iter().any(|c| c.summary == "feature work"));

        // First-parent walk follows only the mainline: merge, c2, c1.
        let fp = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    first_parent: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            fp.len(),
            3,
            "first-parent walk must skip the feature commit"
        );
        assert!(
            !fp.iter().any(|c| c.summary == "feature work"),
            "commit reachable only via a second parent must be excluded"
        );
        // The merge commit itself stays on the mainline and keeps both parents
        // in its metadata.
        let merge = fp.iter().find(|c| c.summary == "merge feature").unwrap();
        assert_eq!(merge.parents.len(), 2);
    }

    #[test]
    fn test_walk_commits_branch_scoped_excludes_other_branches() {
        let (_dir, path) = crate::test_support::create_repo_with_merged_branch();

        // Add a "side" branch ahead of the merge so the all-refs walk picks
        // up an extra commit that a branch-scoped walk must not see.
        let head_branch = {
            let git_repo = git2::Repository::open(&path).unwrap();
            let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
            let head = git_repo
                .find_commit(git_repo.head().unwrap().target().unwrap())
                .unwrap();
            let tree = head.tree().unwrap();
            let side_oid = git_repo
                .commit(None, &sig, &sig, "side work", &tree, &[&head])
                .unwrap();
            let side = git_repo.find_commit(side_oid).unwrap();
            git_repo.branch("side", &side, false).unwrap();
            git_repo.head().unwrap().shorthand().unwrap().to_string()
        };

        let repo = Repository::open(&path).unwrap();

        // All-refs walk: side + merge + feature + 2 mainline = 5.
        let all = repo.walk_commits(0, 100).unwrap();
        assert_eq!(all.len(), 5);

        // Scoped to the head branch: the side commit disappears.
        let scoped = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    branches: std::slice::from_ref(&head_branch),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(scoped.len(), 4);
        assert!(!scoped.iter().any(|c| c.summary == "side work"));

        // Scoped to "side": its own commit plus everything it inherits.
        let side_scoped = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    branches: &["side".to_string()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(side_scoped.len(), 5);
        assert_eq!(side_scoped[0].summary, "side work");
    }

    #[test]
    fn test_walk_commits_branch_scoped_includes_unpulled_upstream_commits() {
        let (_dir, path) = crate::test_support::create_repo_with_diverged_upstream();
        let repo = Repository::open(&path).unwrap();

        let scoped = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    branches: &["master".to_string()],
                    ..Default::default()
                },
            )
            .unwrap();

        // Local `master` stops at "base 1"; a fetch put "remote only" into
        // `origin/master` and nothing pulled it. Scoping to the branch walks
        // the line of work, not whichever end the local copy reached.
        assert_eq!(scoped.len(), 3, "fetched commits belong in the scope");
        assert!(scoped.iter().any(|c| c.summary == "remote only"));

        // Naming the remote-tracking branch is the same question, so it must
        // give the same answer — otherwise the two entries would be a user
        // choice rather than a view of one branch.
        let by_remote = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    branches: &["origin/master".to_string()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            by_remote.iter().map(|c| c.oid.clone()).collect::<Vec<_>>(),
            scoped.iter().map(|c| c.oid.clone()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn test_walk_commits_branch_scoped_synced_upstream_stays_one_tip() {
        let (_dir, path) = crate::test_support::create_repo_with_diverged_upstream();
        // Pull, so the upstream tip and the local tip become one commit.
        crate::test_support::run_git(&path, &["merge", "-q", "--ff-only", "origin/master"]);
        let repo = Repository::open(&path).unwrap();

        let branches = ["master".to_string()];
        let scoped = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    branches: &branches,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(scoped.len(), 3);

        // The dedupe is what keeps an in-sync branch — the ordinary case —
        // eligible for the anchored fast path. Without it every tracked branch
        // would look like a two-branch selection and lose the pagination.
        assert!(
            repo.supports_anchored_pagination(CommitWalkOptions {
                first_parent: true,
                branches: &branches,
            })
            .unwrap()
        );
    }

    #[test]
    fn test_walk_commits_branch_scoped_diverged_upstream_declines_anchor() {
        let (_dir, path) = crate::test_support::create_repo_with_diverged_upstream();
        let repo = Repository::open(&path).unwrap();

        // Two tips push two first-parent chains that interleave into the tail,
        // so the anchored walk would not match the offset walk.
        assert!(
            !repo
                .supports_anchored_pagination(CommitWalkOptions {
                    first_parent: true,
                    branches: &["master".to_string()],
                })
                .unwrap()
        );
    }

    #[test]
    fn test_walk_commits_branch_scoped_survives_deleted_upstream() {
        let (_dir, path) = crate::test_support::create_repo_with_diverged_upstream();
        // The state behind `upstream_gone`: config still names origin/master,
        // the ref is gone.
        crate::test_support::run_git(&path, &["update-ref", "-d", "refs/remotes/origin/master"]);
        let repo = Repository::open(&path).unwrap();

        let scoped = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    branches: &["master".to_string()],
                    ..Default::default()
                },
            )
            .unwrap();

        // A bonus tip that cannot resolve must not fail the walk — that would
        // blank the canvas over a bookkeeping detail.
        assert_eq!(scoped.len(), 2);
        assert!(!scoped.iter().any(|c| c.summary == "remote only"));
    }

    #[test]
    fn test_walk_commits_multi_branch_scoped_unions_reachable_sets() {
        let (_dir, path) = crate::test_support::create_repo_with_merged_branch();

        // Add a "side" branch ahead of the merge — reachable only from itself.
        let head_branch = {
            let git_repo = git2::Repository::open(&path).unwrap();
            let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
            let head = git_repo
                .find_commit(git_repo.head().unwrap().target().unwrap())
                .unwrap();
            let tree = head.tree().unwrap();
            let side_oid = git_repo
                .commit(None, &sig, &sig, "side work", &tree, &[&head])
                .unwrap();
            let side = git_repo.find_commit(side_oid).unwrap();
            git_repo.branch("side", &side, false).unwrap();
            git_repo.head().unwrap().shorthand().unwrap().to_string()
        };

        let repo = Repository::open(&path).unwrap();

        // Both branches selected → the union of their reachable sets, i.e. the
        // same 5 commits the all-refs walk yields for this repo.
        let multi = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    branches: &[head_branch.clone(), "side".to_string()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(multi.len(), 5);
        assert!(multi.iter().any(|c| c.summary == "side work"));
        assert!(multi.iter().any(|c| c.summary == "feature work"));

        // Order must not matter — the walk is a set union either way.
        let reversed = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    branches: &["side".to_string(), head_branch.clone()],
                    ..Default::default()
                },
            )
            .unwrap();
        fn sorted_summaries(cs: &[CommitInfo]) -> Vec<String> {
            let mut v: Vec<String> = cs.iter().map(|c| c.summary.clone()).collect();
            v.sort();
            v
        }
        assert_eq!(sorted_summaries(&multi), sorted_summaries(&reversed));
    }

    #[test]
    fn test_walk_commits_branch_scoped_composes_with_first_parent() {
        let (_dir, path) = crate::test_support::create_repo_with_merged_branch();
        let repo = Repository::open(&path).unwrap();
        let head_branch = {
            let git_repo = git2::Repository::open(&path).unwrap();
            git_repo.head().unwrap().shorthand().unwrap().to_string()
        };

        let clean = repo
            .walk_commits_with_options(
                0,
                100,
                CommitWalkOptions {
                    first_parent: true,
                    branches: std::slice::from_ref(&head_branch),
                },
            )
            .unwrap();
        assert_eq!(clean.len(), 3, "mainline of the branch: m, c2, c1");
        assert!(!clean.iter().any(|c| c.summary == "feature work"));
    }

    #[test]
    fn test_walk_commits_branch_scoped_unknown_branch_errors() {
        let (_dir, path) = create_repo_with_n_commits(2);
        let repo = Repository::open(&path).unwrap();
        let result = repo.walk_commits_with_options(
            0,
            100,
            CommitWalkOptions {
                branches: &["does-not-exist".to_string()],
                ..Default::default()
            },
        );
        assert!(result.is_err(), "unknown branch must surface an error");
    }

    #[test]
    fn test_walk_commits_first_parent_default_options_match_walk_commits() {
        let (_dir, path) = create_repo_with_n_commits(5);
        let repo = Repository::open(&path).unwrap();

        let a = repo.walk_commits(0, 100).unwrap();
        let b = repo
            .walk_commits_with_options(0, 100, CommitWalkOptions::default())
            .unwrap();
        assert_eq!(
            a.iter().map(|c| &c.oid).collect::<Vec<_>>(),
            b.iter().map(|c| &c.oid).collect::<Vec<_>>(),
        );
    }

    #[test]
    fn test_walk_commits_filtered_by_author() {
        let (_dir, path) = create_repo_with_n_commits(3);
        let repo = Repository::open(&path).unwrap();

        // Filter by existing author
        let commits = repo
            .walk_commits_filtered(0, 100, None, Some("Test User"), None, None)
            .unwrap();
        assert_eq!(commits.len(), 3, "all commits are by Test User");

        // Filter by nonexistent author
        let commits = repo
            .walk_commits_filtered(0, 100, None, Some("Nonexistent"), None, None)
            .unwrap();
        assert!(commits.is_empty(), "no commits by Nonexistent");
    }

    #[test]
    fn test_walk_commits_filtered_by_message() {
        let (_dir, path) = create_repo_with_n_commits(5);
        let repo = Repository::open(&path).unwrap();

        // Filter by message substring matching a single commit
        let commits = repo
            .walk_commits_filtered(0, 100, None, None, Some("Commit 3"), None)
            .unwrap();
        assert_eq!(commits.len(), 1, "only one commit matches 'Commit 3'");
        assert_eq!(commits[0].summary, "Commit 3");

        // Filter by common substring matching all commits
        let commits = repo
            .walk_commits_filtered(0, 100, None, None, Some("Commit"), None)
            .unwrap();
        assert_eq!(commits.len(), 5, "all commits match 'Commit'");
    }

    #[test]
    fn test_walk_commits_filtered_by_sha() {
        let (_dir, path) = create_repo_with_n_commits(3);
        let repo = Repository::open(&path).unwrap();

        let all = repo.walk_commits(0, 100).unwrap();
        let target = &all[1];
        let sha_prefix = &target.oid[..8];

        let commits = repo
            .walk_commits_filtered(0, 100, None, None, None, Some(sha_prefix))
            .unwrap();
        assert_eq!(commits.len(), 1, "exactly one commit matches SHA prefix");
        assert_eq!(commits[0].oid, target.oid);
    }

    #[test]
    fn test_walk_commits_filtered_by_branch() {
        let (_dir, path) = create_repo_with_n_commits(2);
        let git_repo = git2::Repository::open(&path).unwrap();

        // Create a "feature" branch from HEAD
        let head_commit = git_repo
            .find_commit(git_repo.head().unwrap().target().unwrap())
            .unwrap();
        git_repo.branch("feature", &head_commit, false).unwrap();

        // Add one more commit on "feature"
        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        let tree = git_repo
            .find_tree(git_repo.index().unwrap().write_tree().unwrap())
            .unwrap();
        git_repo
            .commit(
                Some("refs/heads/feature"),
                &sig,
                &sig,
                "Feature commit",
                &tree,
                &[&head_commit],
            )
            .unwrap();

        let repo = Repository::open(&path).unwrap();
        let commits = repo
            .walk_commits_filtered(0, 100, Some("feature"), None, None, None)
            .unwrap();

        assert!(
            commits.len() >= 3,
            "feature branch should include its own commit plus inherited ones"
        );
        assert!(
            commits.iter().any(|c| c.summary == "Feature commit"),
            "should contain the feature-only commit"
        );
    }

    #[test]
    fn test_walk_commits_filtered_no_match() {
        let (_dir, path) = create_repo_with_n_commits(3);
        let repo = Repository::open(&path).unwrap();

        let commits = repo
            .walk_commits_filtered(
                0,
                100,
                Some("nonexistent-branch"),
                Some("Nobody"),
                Some("zzz"),
                Some("0000000"),
            )
            .unwrap();
        assert!(
            commits.is_empty(),
            "no commits should match all bad filters"
        );
    }

    #[test]
    fn test_branch_commits() {
        let (_dir, path) = create_repo_with_n_commits(2);
        let git_repo = git2::Repository::open(&path).unwrap();

        // Create a "feature" branch and add a commit to it
        let head_commit = git_repo
            .find_commit(git_repo.head().unwrap().target().unwrap())
            .unwrap();
        git_repo.branch("feature", &head_commit, false).unwrap();

        let sig = git2::Signature::now("Test User", "test@example.com").unwrap();
        let tree = git_repo
            .find_tree(git_repo.index().unwrap().write_tree().unwrap())
            .unwrap();
        git_repo
            .commit(
                Some("refs/heads/feature"),
                &sig,
                &sig,
                "Feature work",
                &tree,
                &[&head_commit],
            )
            .unwrap();

        let repo = Repository::open(&path).unwrap();
        let commits = repo.branch_commits("feature", 100).unwrap();

        assert_eq!(commits.len(), 3, "feature has 1 own + 2 inherited commits");
        assert_eq!(commits[0].summary, "Feature work");
    }

    #[test]
    fn test_branch_commits_nonexistent() {
        let (_dir, path) = create_repo_with_n_commits(2);
        let repo = Repository::open(&path).unwrap();

        let result = repo.branch_commits("nonexistent", 100);
        assert!(result.is_err(), "nonexistent branch should return an error");
    }

    #[test]
    fn test_simple_advance_collects_linear_range() {
        let (_dir, path) = create_repo_with_n_commits(3);
        let repo = Repository::open(&path).unwrap();
        let all = repo.walk_commits(0, 100).unwrap(); // newest-first: [c3, c2, c1]
        let new_tip = &all[0].oid;
        let old_tip = &all[2].oid;

        let (commits, _refs) = repo
            .simple_advance_commits(old_tip, new_tip, 100)
            .unwrap()
            .expect("linear range is a simple advance");
        // c3 and c2 are new relative to c1; c1 (old_tip) is excluded.
        assert_eq!(commits.len(), 2);
        assert_eq!(&commits[0].oid, new_tip);
        assert_eq!(commits[1].oid, all[1].oid);
    }

    #[test]
    fn test_simple_advance_none_when_equal_or_over_cap() {
        let (_dir, path) = create_repo_with_n_commits(3);
        let repo = Repository::open(&path).unwrap();
        let all = repo.walk_commits(0, 100).unwrap();

        // Same tip → nothing advanced.
        assert!(
            repo.simple_advance_commits(&all[0].oid, &all[0].oid, 100)
                .unwrap()
                .is_none()
        );
        // old_tip unreachable within the cap → fall back.
        assert!(
            repo.simple_advance_commits(&all[2].oid, &all[0].oid, 1)
                .unwrap()
                .is_none()
        );
    }

    // ── Anchored-walk equality.
    //
    // The anchored chunk must reproduce the offset chunk at the same position
    // for every eligible walk (see `supports_anchored_pagination`: first-parent
    // + single tip = a strictly linear chain). The eligibility gate itself is
    // covered by `supports_anchored_pagination_*` below; the divergence tests
    // pin down the excluded shapes so the gate can't silently loosen.

    /// Build a single-head repo whose head is a merge of two independent
    /// branches with interleaved commit times, forcing libgit2 to intermix the
    /// two sides under `TOPOLOGICAL | TIME`. Returns the temp dir (keep alive)
    /// and path. Full-history order is `[m, b2, a2, b1, a1, base]`.
    fn interleaved_merge_repo() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_path_buf();
        let repo = git2::Repository::init(&path).unwrap();
        let tree = {
            let mut idx = repo.index().unwrap();
            let tid = idx.write_tree().unwrap();
            repo.find_tree(tid).unwrap()
        };
        let sig = |secs: i64| git2::Signature::new("T", "t@e", &git2::Time::new(secs, 0)).unwrap();
        let base = repo
            .commit(None, &sig(100), &sig(100), "base", &tree, &[])
            .unwrap();
        let bc = repo.find_commit(base).unwrap();
        let a1 = repo
            .commit(None, &sig(110), &sig(110), "a1", &tree, &[&bc])
            .unwrap();
        let b1 = repo
            .commit(None, &sig(120), &sig(120), "b1", &tree, &[&bc])
            .unwrap();
        let a1c = repo.find_commit(a1).unwrap();
        let b1c = repo.find_commit(b1).unwrap();
        let a2 = repo
            .commit(None, &sig(130), &sig(130), "a2", &tree, &[&a1c])
            .unwrap();
        let b2 = repo
            .commit(None, &sig(140), &sig(140), "b2", &tree, &[&b1c])
            .unwrap();
        let a2c = repo.find_commit(a2).unwrap();
        let b2c = repo.find_commit(b2).unwrap();
        repo.commit(
            Some("HEAD"),
            &sig(150),
            &sig(150),
            "m",
            &tree,
            &[&a2c, &b2c],
        )
        .unwrap();
        (dir, path)
    }

    /// Assert `walk_commits_after_with_options(anchor, limit)` equals
    /// `walk_commits_with_options(offset, limit)` for *every* sequential anchor
    /// position in the given walk.
    fn assert_anchored_matches_offset_everywhere(
        repo: &Repository,
        options: CommitWalkOptions<'_>,
        limit: usize,
    ) {
        let all = repo
            .walk_commits_with_options(0, 1_000_000, options)
            .unwrap();
        assert!(all.len() >= 2, "fixture too small to exercise anchors");
        for offset in 1..all.len() {
            let anchor = &all[offset - 1].oid;
            let expected: Vec<&String> = all[offset..(offset + limit).min(all.len())]
                .iter()
                .map(|c| &c.oid)
                .collect();
            let anchored = repo
                .walk_commits_after_with_options(anchor, limit, options)
                .unwrap();
            let got: Vec<&String> = anchored.iter().map(|c| &c.oid).collect();
            assert_eq!(
                got, expected,
                "anchored chunk at offset {offset} (anchor {anchor}) diverged from offset walk"
            );
        }
    }

    /// Report the first anchor position where the *non*-first-parent anchored
    /// walk diverges from the offset walk, or `None` if it never does.
    fn first_default_divergence(repo: &Repository, limit: usize) -> Option<usize> {
        let all = repo.walk_commits(0, 1_000_000).unwrap();
        (1..all.len()).find(|&offset| {
            let anchor = &all[offset - 1].oid;
            let expected: Vec<&String> = all[offset..(offset + limit).min(all.len())]
                .iter()
                .map(|c| &c.oid)
                .collect();
            let anchored = repo
                .walk_commits_after_with_options(anchor, limit, CommitWalkOptions::default())
                .unwrap();
            let got: Vec<&String> = anchored.iter().map(|c| &c.oid).collect();
            got != expected
        })
    }

    #[test]
    fn anchored_first_parent_linear_matches_offset() {
        let (_dir, path) = create_repo_with_n_commits(40);
        let repo = Repository::open(&path).unwrap();
        assert_anchored_matches_offset_everywhere(
            &repo,
            CommitWalkOptions {
                first_parent: true,
                ..Default::default()
            },
            7,
        );
    }

    #[test]
    fn anchored_first_parent_merge_heavy_matches_offset() {
        // Single-head merge fixture; first-parent collapses it to a line.
        let (_dir, path) = crate::test_support::create_repo_with_merged_branch();
        let repo = Repository::open(&path).unwrap();
        assert_anchored_matches_offset_everywhere(
            &repo,
            CommitWalkOptions {
                first_parent: true,
                ..Default::default()
            },
            3,
        );
    }

    #[test]
    fn anchored_first_parent_branch_scoped_matches_offset() {
        // Mainline with feature branches merged back — many refs, but scoping to
        // one branch and following first parents yields a single linear chain.
        let (_dir, path) = crate::test_support::create_synthetic_repo(300, 20);
        let head_branch = {
            let git_repo = git2::Repository::open(&path).unwrap();
            git_repo.head().unwrap().shorthand().unwrap().to_string()
        };
        let repo = Repository::open(&path).unwrap();
        assert_anchored_matches_offset_everywhere(
            &repo,
            CommitWalkOptions {
                first_parent: true,
                branches: std::slice::from_ref(&head_branch),
            },
            50,
        );
    }

    #[test]
    fn anchored_first_parent_rescues_interleaved_merge() {
        // The non-first-parent walk of this fixture intermixes the two merge
        // sides and diverges (see below); first-parent flattens it to a line, so
        // the anchored walk matches the offset walk at every anchor.
        let (_dir, path) = interleaved_merge_repo();
        let repo = Repository::open(&path).unwrap();
        assert_anchored_matches_offset_everywhere(
            &repo,
            CommitWalkOptions {
                first_parent: true,
                ..Default::default()
            },
            2,
        );
    }

    #[test]
    fn anchored_single_head_merge_non_first_parent_diverges() {
        // A single-head merge of two independent branches: libgit2 emits
        // [m, b2, a2, b1, a1, base], so an anchor on the A side leaves B's
        // commits unreachable in the tail. This is why the fast path requires
        // first-parent even for single-head repos.
        let (_dir, path) = interleaved_merge_repo();
        let repo = Repository::open(&path).unwrap();
        assert_eq!(
            first_default_divergence(&repo, 100),
            Some(2),
            "single-head merge must diverge on the non-first-parent walk"
        );
    }

    #[test]
    fn anchored_multi_head_default_walk_diverges() {
        // Multiple sibling branch tips → the default all-refs walk interleaves
        // commits unreachable from a given anchor into the tail, so the fast
        // path must exclude this case.
        let (_dir, path) =
            crate::test_support::create_repo_with_branches(&["b0", "b1", "b2", "b3", "b4", "b5"]);
        let repo = Repository::open(&path).unwrap();
        assert!(
            first_default_divergence(&repo, 10).is_some(),
            "expected a multi-head divergence justifying the offset fallback"
        );
    }

    #[test]
    fn supports_anchored_pagination_requires_first_parent() {
        let (_dir, path) = create_repo_with_n_commits(3);
        let repo = Repository::open(&path).unwrap();
        // Single-head linear repo, but a non-first-parent walk is never eligible.
        assert!(
            !repo
                .supports_anchored_pagination(CommitWalkOptions::default())
                .unwrap()
        );
        // First-parent on the same single-tip repo is eligible.
        assert!(
            repo.supports_anchored_pagination(CommitWalkOptions {
                first_parent: true,
                ..Default::default()
            })
            .unwrap()
        );
    }

    #[test]
    fn supports_anchored_pagination_branch_scoped_is_single_tip() {
        let (_dir, path) = crate::test_support::create_repo_with_branches(&["b0", "b1", "b2"]);
        let repo = Repository::open(&path).unwrap();
        // Multi-head repo: the default first-parent walk pushes several tips.
        assert!(
            !repo
                .supports_anchored_pagination(CommitWalkOptions {
                    first_parent: true,
                    ..Default::default()
                })
                .unwrap()
        );
        // Scoping to one branch pushes exactly one tip → eligible.
        assert!(
            repo.supports_anchored_pagination(CommitWalkOptions {
                first_parent: true,
                branches: &["b0".to_string()],
            })
            .unwrap()
        );
        // Scoping to two branches pushes two tips, whose first-parent chains
        // interleave into the tail → the fast path must be declined, or deep
        // scroll would silently return the wrong window.
        assert!(
            !repo
                .supports_anchored_pagination(CommitWalkOptions {
                    first_parent: true,
                    branches: &["b0".to_string(), "b1".to_string()],
                })
                .unwrap()
        );
    }

    #[test]
    fn test_simple_advance_none_across_a_merge() {
        let (_dir, path) = crate::test_support::create_repo_with_merged_branch();
        let repo = Repository::open(&path).unwrap();
        // HEAD is the merge commit "m"; walking from it hits a 2-parent commit
        // immediately, so it's never a simple advance.
        let all = repo.walk_commits(0, 100).unwrap();
        let merge = all.iter().find(|c| c.summary == "merge feature").unwrap();
        let root = all.iter().find(|c| c.parents.is_empty()).unwrap();
        assert!(
            repo.simple_advance_commits(&root.oid, &merge.oid, 100)
                .unwrap()
                .is_none(),
            "a range containing a merge must not be a simple advance"
        );
    }

    // ── Compare-view range semantics (merge_base / commits_between).
    //
    // Verified against the `git` CLI on a diverged-branch fixture so the
    // engine's answers match `git merge-base` / `git rev-list` exactly.

    /// Run `git` in `path` and return trimmed stdout, panicking on failure.
    fn git_stdout(path: &std::path::Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(path)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn merge_base_matches_git_cli() {
        let (_dir, path) = crate::test_support::create_repo_with_diverged_branches();
        let repo = Repository::open(&path).unwrap();

        let expected = git_stdout(&path, &["merge-base", "main", "feature"]);
        let got = repo.merge_base("main", "feature").unwrap();
        assert_eq!(
            got,
            Some(expected),
            "merge_base must match `git merge-base`"
        );

        // Argument order is symmetric.
        assert_eq!(
            repo.merge_base("feature", "main").unwrap(),
            repo.merge_base("main", "feature").unwrap(),
        );
    }

    #[test]
    fn merge_base_none_for_unrelated_histories() {
        let (_dir, path) = crate::test_support::create_repo_with_diverged_branches();
        let repo = Repository::open(&path).unwrap();
        let git_repo = git2::Repository::open(&path).unwrap();
        // An orphan root with no shared history with `main`.
        let sig = git2::Signature::now("T", "t@e").unwrap();
        let mut tb = git_repo.treebuilder(None).unwrap();
        let blob = git_repo.blob(b"x\n").unwrap();
        tb.insert("orphan.txt", blob, 0o100644).unwrap();
        let tree = git_repo.find_tree(tb.write().unwrap()).unwrap();
        let orphan = git_repo
            .commit(None, &sig, &sig, "orphan", &tree, &[])
            .unwrap();
        git_repo
            .branch("orphan", &git_repo.find_commit(orphan).unwrap(), true)
            .unwrap();

        assert_eq!(
            repo.merge_base("main", "orphan").unwrap(),
            None,
            "unrelated histories have no merge base"
        );
    }

    #[test]
    fn commits_between_matches_git_rev_list() {
        let (_dir, path) = crate::test_support::create_repo_with_diverged_branches();
        let repo = Repository::open(&path).unwrap();

        // main..feature — the commits `feature` adds over `main`.
        let expected: Vec<String> = git_stdout(&path, &["rev-list", "main..feature"])
            .lines()
            .map(|l| l.to_string())
            .collect();
        let got: Vec<String> = repo
            .commits_between("main", "feature", 100, None)
            .unwrap()
            .into_iter()
            .map(|c| c.oid)
            .collect();
        assert_eq!(got, expected, "count + order must match `git rev-list`");
        assert_eq!(got.len(), 2, "feature adds feat_a + feat_b over main");

        // Reverse direction — the commits `main` adds over `feature`.
        let behind: Vec<String> = git_stdout(&path, &["rev-list", "feature..main"])
            .lines()
            .map(|l| l.to_string())
            .collect();
        let behind_got: Vec<String> = repo
            .commits_between("feature", "main", 100, None)
            .unwrap()
            .into_iter()
            .map(|c| c.oid)
            .collect();
        assert_eq!(behind_got, behind);
        assert_eq!(behind_got.len(), 1, "main adds one commit over feature");
    }

    #[test]
    fn commits_between_respects_limit_and_anchor() {
        let (_dir, path) = crate::test_support::create_repo_with_diverged_branches();
        let repo = Repository::open(&path).unwrap();

        // Page 1: one commit (the newest, feat_b).
        let page1 = repo.commits_between("main", "feature", 1, None).unwrap();
        assert_eq!(page1.len(), 1);

        // Page 2: resume after the last-shown OID → the next (feat_a).
        let page2 = repo
            .commits_between("main", "feature", 1, Some(&page1[0].oid))
            .unwrap();
        assert_eq!(page2.len(), 1);
        assert_ne!(page1[0].oid, page2[0].oid);

        // The concatenation equals the un-paginated walk.
        let full = repo.commits_between("main", "feature", 100, None).unwrap();
        assert_eq!(
            vec![page1[0].oid.clone(), page2[0].oid.clone()],
            full.iter().map(|c| c.oid.clone()).collect::<Vec<_>>(),
        );
    }
}
