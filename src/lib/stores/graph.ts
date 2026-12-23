/**
 * Graph store — manages the virtual-scroll commit graph viewport, commit
 * selection, ref-badge file diffs, and per-file diff panels.
 *
 * The graph canvas fetches a window of 300 rows at a time via `loadViewport`.
 * Selection uses a "last-wins" async guard to handle rapid clicks.
 *
 * ── Migrated to the RepoState container (spec 08) ─────────────────────
 * The per-repo graph state (viewport, scroll offset, selection, ref-badge
 * diff, file-diff panel) now lives in `RepoState.graph` (see
 * `repo-state/GraphSlice.ts`). The exports below are thin facades over the
 * *active* repo's slice, so the graph position + selection survive tab
 * switches as a pointer swap — this replaced the hand-rolled `viewportCache`
 * Map + the `cacheViewport`/`restoreCachedViewport` choreography that used to
 * live here and be driven from `projects.ts`. Only the session/window-scoped
 * `graphViewOptions` and `userEmails` stay module-level.
 */

import { writable, get } from "svelte/store";
import type { GraphViewport, GraphViewOptions, CommitInfo, CommitFileChange } from "../types";
import { getGraphViewport as apiGetGraphViewport, getCommitDetail as apiGetCommitDetail, getCommitFiles as apiGetCommitFiles, getDiffBetweenCommits, getCommitFileDiff, getUserIdentities as apiGetUserIdentities, getCommitRow as apiGetCommitRow, getFileAtCommit, refreshGraphLayout as apiRefreshGraphLayout, getAggregatedDiff as apiGetAggregatedDiff } from "../api/tauri";
import { activeField, activeRepoPath, getActiveRepoState, getRepoState, type GraphSlice } from "./repo-state";
import { getGraphViewState, saveGraphViewState, type GraphViewState } from "./graphViewState";
import { debounce } from "$lib/utils/debounce";
import { addToast } from "./toast";
import * as m from "$lib/paraglide/messages";

/** Holds raw file content for the DiffEditor panel. */
export interface RawDiffContent {
  oldContent: string;
  newContent: string;
  filename: string;
  /**
   * When set, the DiffEditor renders this string as a placeholder
   * instead of trying to compute a diff. Used for binary blobs and
   * for blobs that exceeded the server-side size cap (5 MB).
   */
  placeholder?: string;
}

/** Format a byte count in MB with one decimal — used in too-large messages. */
function formatMB(bytes: number): string {
  return (bytes / (1024 * 1024)).toFixed(1) + " MB";
}

/**
 * Fetch both sides of a file diff and classify the result.
 *
 * Handles:
 * - Missing parent (added file or root commit) — `parentOid === null`
 *   ⇒ old side is treated as empty text.
 * - Binary blob on either side ⇒ returns a placeholder marker.
 * - Blob exceeding the server-side cap (`MAX_FILE_AT_COMMIT_BYTES`)
 *   ⇒ returns a placeholder marker with the byte size.
 * - Fetch error (404, permission, …) ⇒ that side is treated as empty.
 *
 * Shared between the graph's own `openFileDiff` and detail panels
 * (Tag, Stash, …) that show the same diff layout outside the main
 * graph viewport.
 */
type FetchSide =
  | { kind: "text"; data: string }
  | { kind: "binary" }
  | { kind: "too_large"; size: number };

const EMPTY_TEXT: FetchSide = { kind: "text", data: "" };

export async function fetchDiffSides(
  oid: string,
  parentOid: string | null,
  path: string,
  oldPath?: string | null,
): Promise<RawDiffContent> {
  // A rename keeps its content under the pre-rename path on the old side.
  // Without `oldPath`, the lookup falls back to `path` (non-renames), and a
  // missing old blob would render the whole file as newly added.
  const oldSidePath = oldPath || path;
  const [oldRes, newRes]: [FetchSide, FetchSide] = await Promise.all([
    parentOid
      ? getFileAtCommit(parentOid, oldSidePath).catch(() => EMPTY_TEXT)
      : Promise.resolve(EMPTY_TEXT),
    getFileAtCommit(oid, path).catch(() => EMPTY_TEXT),
  ]);

  const tooLarge: FetchSide | undefined = [oldRes, newRes].find(
    (r) => r.kind === "too_large",
  );
  if (tooLarge && tooLarge.kind === "too_large") {
    return {
      oldContent: "",
      newContent: "",
      filename: path,
      placeholder: `File too large to diff (${formatMB(tooLarge.size)}).`,
    };
  }
  if (oldRes.kind === "binary" || newRes.kind === "binary") {
    return {
      oldContent: "",
      newContent: "",
      filename: path,
      placeholder: "Binary file — no text diff available.",
    };
  }

  // After the early returns, both sides must be `kind: "text"`.
  const oldData = oldRes.kind === "text" ? oldRes.data : "";
  const newData = newRes.kind === "text" ? newRes.data : "";
  return { oldContent: oldData, newContent: newData, filename: path };
}

// Facades over the active repo's GraphSlice. Components keep importing these
// unchanged; the data is now per-repo and survives tab switches (spec 08).
export const viewport = activeField<GraphViewport | null>((rs) => rs.graph.viewport);
/** OID of the selected commit in the graph (drives CommitDetail). */
export const selectedOid = activeField<string | null>((rs) => rs.graph.selectedOid);
/** Group ID of the selected lane segment (dims other branches). */
export const selectedGroup = activeField<number | null>((rs) => rs.graph.selectedGroup);
export const selectedCommit = activeField<CommitInfo | null>((rs) => rs.graph.selectedCommit);
export const selectedCommitFiles = activeField<CommitFileChange[]>((rs) => rs.graph.selectedCommitFiles);
export const graphOffset = activeField<number>((rs) => rs.graph.graphOffset);
/** Ref name of the currently expanded merge-badge diff. */
export const selectedRef = activeField<string | null>((rs) => rs.graph.selectedRef);
/** Files changed between the merge commit's parents (for ref badge click). */
export const refFiles = activeField<CommitFileChange[] | null>((rs) => rs.graph.refFiles);
export const loadingRefFiles = activeField<boolean>((rs) => rs.graph.loadingRefFiles);
export const fileDiffPanel = activeField<RawDiffContent | null>((rs) => rs.graph.fileDiffPanel);
export const loadingFileDiff = activeField<boolean>((rs) => rs.graph.loadingFileDiff);

// Multi-commit selection facades (Ctrl / Shift click in the graph).
export const selectedOids = activeField<string[]>((rs) => rs.graph.selectedOids);
export const selectionAnchor = activeField<string | null>((rs) => rs.graph.selectionAnchor);
export const multiCommits = activeField<CommitInfo[]>((rs) => rs.graph.multiCommits);
export const multiBaseOid = activeField<string | null>((rs) => rs.graph.multiBaseOid);
export const multiTipOid = activeField<string | null>((rs) => rs.graph.multiTipOid);
export const aggregatePrecise = activeField<boolean>((rs) => rs.graph.aggregatePrecise);
export const aggregateBaseOid = activeField<string | null>((rs) => rs.graph.aggregateBaseOid);
export const aggregateResultTree = activeField<string | null>((rs) => rs.graph.aggregateResultTree);
export const aggregatedFiles = activeField<CommitFileChange[]>((rs) => rs.graph.aggregatedFiles);
export const loadingAggregated = activeField<boolean>((rs) => rs.graph.loadingAggregated);

/**
 * Lowercased identity strings for highlighting the current user's commits.
 * Re-fetched per repo on activation but kept module-level (not a slice field)
 * — it feeds the canvas render, and the identities rarely differ across a
 * user's repos, so a session-wide store is simpler than per-repo isolation.
 */
export const userEmails = writable<string[]>([]);

const VIEWPORT_SIZE = 300;

/**
 * Active graph view mode — first-parent simplification and/or a
 * branch-scoped walk. Session-only (not persisted); every viewport
 * and refresh call sends it, and the backend keys its layout cache
 * by it. `maxLanes` is wired separately by the canvas component
 * based on the available width.
 */
export const graphViewOptions = writable<GraphViewOptions>({});

/**
 * Order-independent comparison of two branch selections.
 *
 * The backend canonicalises the list (sort + dedupe) before it decides
 * whether its cached layout still matches, so `[a, b]` and `[b, a]` describe
 * the same graph. This mirrors that: without it, right-clicking branches in
 * a different order would look like a structural change and throw away the
 * user's scroll position for a view that is in fact identical.
 */
function sameBranches(a: string[] | undefined, b: string[] | undefined): boolean {
  const left = [...new Set(a ?? [])].sort();
  const right = [...new Set(b ?? [])].sort();
  return left.length === right.length && left.every((v, i) => v === right[i]);
}

/**
 * Update the view mode and reload. A structural change (first-parent
 * toggle or branch scope) invalidates the per-project viewport cache,
 * drops the selection — the selected commit may not exist in the new
 * view (e.g. a merged-branch commit under first-parent) — and reloads
 * from the top. A lane-budget change (`maxLanes`) is cosmetic: the
 * same commits remain, so the scroll offset and selection are kept.
 */
export async function setGraphViewOptions(
  patch: Partial<GraphViewOptions>,
): Promise<void> {
  const current = get(graphViewOptions);
  const next = { ...current, ...patch };
  const structuralChange =
    (next.firstParent ?? false) !== (current.firstParent ?? false) ||
    !sameBranches(next.branches, current.branches);
  const laneChange = (next.maxLanes ?? null) !== (current.maxLanes ?? null);
  if (!structuralChange && !laneChange) return;

  graphViewOptions.set(next);
  saveGraphViewState(get(activeRepoPath), {
    firstParent: next.firstParent ?? false,
    branches: next.branches ?? [],
    // A structural change drops the selection — the selected commit may not
    // exist in the new view (e.g. a merged-branch commit under first-parent).
    ...(structuralChange ? { selectedOid: null } : {}),
  });
  if (structuralChange) {
    clearGraphState();
    await loadViewport(0);
  } else {
    await loadViewport(get(graphOffset));
  }
}

/** Persist the scroll offset without hitting storage on every wheel tick. */
const persistGraphOffset = debounce((path: string | null, offset: number) => {
  saveGraphViewState(path, { offset });
}, 200);

export async function loadViewport(offset: number) {
  const path = get(activeRepoPath);
  graphOffset.set(offset);
  persistGraphOffset(path, offset);
  const vp = await apiGetGraphViewport(offset, VIEWPORT_SIZE, get(graphViewOptions));
  viewport.set(vp);
}

/**
 * Follow a HEAD move with the graph's branch scope.
 *
 * The graph defaults to scoping itself to the current branch, so when the
 * user checks out a different branch in the Branches view the graph must
 * follow — otherwise the graph keeps showing the old branch's mainline
 * while the rest of the UI (title bar, sidebar, status bar) has already
 * moved, which reads as a stale view.
 *
 * "Was the scope tracking HEAD?" is decided by comparing the scope against
 * `previousHead`: the scope auto-follows only while it *is* the branch we
 * were on. Once the user picks something else explicitly — a different
 * branch, or the all-branches view — their choice wins and a later checkout
 * leaves it alone. That keeps the auto-follow from yanking the view away
 * from a deliberate choice, while still making the common case (scope was
 * never touched) track HEAD for free.
 *
 * Returns `true` when the scope changed, i.e. when the caller must NOT run
 * its own graph reload: `setGraphViewOptions` already reloaded from the top
 * as part of the structural change.
 */
export async function syncGraphScopeWithHead(
  previousHead: string | null | undefined,
  nextHead: string | null | undefined,
): Promise<boolean> {
  // A literal "HEAD" is what older backends report for a detached HEAD, and
  // `refs/heads/HEAD` is not a resolvable tip — scoping to it would make the
  // viewport rebuild fail and blank the canvas.
  const norm = (h: string | null | undefined): string | undefined =>
    h && h !== "HEAD" ? h : undefined;

  const prev = norm(previousHead);
  const next = norm(nextHead);
  const scope = get(graphViewOptions).branches ?? [];

  // Tracking HEAD exactly: a single-branch scope equal to the branch we
  // just left. The all-branches scope ([]) is an explicit choice, and a
  // multi-branch selection is likewise deliberate — neither follows.
  const wasTrackingHead = scope.length === 1 && scope[0] === prev;
  if (!wasTrackingHead) return false;

  const desired = next ? [next] : [];
  if (scope.length === desired.length && scope.every((b, i) => b === desired[i])) {
    return false;
  }

  await setGraphViewOptions({ branches: desired });
  return true;
}

/** Re-fetch the current viewport window. Used after mutations that change refs. */
export async function reloadGraph(): Promise<void> {
  await loadViewport(get(graphOffset));
}

/**
 * Reconcile a fresh viewport against the currently-displayed one,
 * preserving the user's scroll anchor by OID.
 *
 * Two paths:
 * 1. `top_oid` matches (nothing above the old top changed) → atomic
 *    `viewport.set(fresh)`. Svelte reactivity no-ops if the
 *    serialised content is identical; when it differs (e.g. refs
 *    moved but commits didn't) the canvas repaints in place.
 * 2. `top_oid` differs → new commits likely landed above the old
 *    top. Locate the old anchor in the fresh window and bump
 *    `graphOffset` so the same commit stays at the top of the
 *    visible viewport. When the anchor is outside the fresh
 *    window we keep the current offset — the fresh refresh will
 *    be re-attempted at the new offset on the next mutation.
 *
 * Exported so unit tests can exercise both branches without mocking
 * the entire refresh chain.
 */
export function reconcileViewport(fresh: GraphViewport): void {
  const cached = get(viewport);
  const cachedTopOid = cached?.nodes[0]?.oid;
  const freshTopOid = fresh.nodes[0]?.oid;
  if (cached && cachedTopOid && freshTopOid && cachedTopOid !== freshTopOid) {
    const idx = fresh.nodes.findIndex((n) => n.oid === cachedTopOid);
    if (idx > 0) {
      graphOffset.update((o) => o + idx);
    } else if (idx < 0) {
      // The old anchor fell outside the fresh window entirely (e.g. a
      // pull rewrote history above it, or it was squashed away). Keeping
      // the stale offset would scroll to an unrelated row — snap to the
      // top so the user lands on the newest commits instead.
      graphOffset.set(0);
    }
  }
  viewport.set(fresh);
}

/**
 * Rebuild the server-side cached layout, then reload the current
 * viewport window so new commits / moved refs become visible.
 *
 * `get_graph_viewport` slices a layout that lives in `ProjectSlot.layout`
 * on the Rust side; that field is only populated by `open_repo` and
 * `switch_project`. After a commit, amend, push, pull, rebase, reset,
 * etc. the layout goes stale. This helper invokes
 * `refresh_graph_layout` to rebuild the slot layout (honouring the
 * persistent on-disk cache — a HEAD/refs change misses and falls through
 * to a live walk) and then re-fetches the viewport so the UI shows the
 * fresh state.
 *
 * Reconciliation (Phase 8.4): the fresh viewport is compared against the
 * currently-displayed one by `top_oid`. When they match we do a silent
 * replace (no flicker); when they differ we preserve the scroll anchor
 * by locating the old `top_oid` in the fresh window and adjusting
 * `graphOffset` accordingly. The final paint is always a single
 * `viewport.set` — no partial states.
 *
 * Failures are swallowed: if the Rust command fails (e.g. no active
 * project) we still fall through to a viewport fetch against whatever
 * layout is currently cached, which matches the pre-regression
 * behaviour for edge cases like detached repos.
 */
export async function refreshAndReloadGraph(): Promise<void> {
  try {
    await apiRefreshGraphLayout();
  } catch {
    // Best-effort — fall through to the viewport fetch below.
  }
  const offset = get(graphOffset);
  const fresh = await apiGetGraphViewport(offset, VIEWPORT_SIZE, get(graphViewOptions));
  reconcileViewport(fresh);
}

/** Drop the multi-commit aggregate fields without touching the selection. */
function resetMultiAggregate(slice: GraphSlice): void {
  slice.multiCommits.set([]);
  slice.aggregatedFiles.set([]);
  slice.multiBaseOid.set(null);
  slice.multiTipOid.set(null);
  slice.aggregatePrecise.set(false);
  slice.aggregateBaseOid.set(null);
  slice.aggregateResultTree.set(null);
  slice.loadingAggregated.set(false);
  slice.fileDiffPanel.set(null);
  slice.loadingFileDiff.set(false);
}

/**
 * Load a commit's detail + files into the slice. Guarded by `selectedOid` so a
 * late response is dropped when another selection superseded it.
 */
async function loadCommitDetail(slice: GraphSlice, oid: string): Promise<void> {
  try {
    const [commit, files] = await Promise.all([
      apiGetCommitDetail(oid),
      apiGetCommitFiles(oid).catch(() => [] as CommitFileChange[]),
    ]);
    if (get(slice.selectedOid) !== oid) return;
    slice.selectedCommit.set(commit);
    slice.selectedCommitFiles.set(files);
  } catch {
    if (get(slice.selectedOid) !== oid) return;
    slice.selectedCommitFiles.set([]);
  }
}

/** Select a commit by OID, fetching detail + files in parallel. Uses last-wins guard.
 *  Captures the active repo's slice up front so a late response lands in the
 *  repo it belongs to even if the user switches tabs mid-flight; the
 *  per-slice `selectedOid` still cancels an older selection superseded by a
 *  newer one in the SAME repo. */
export async function selectCommit(oid: string) {
  const slice = getActiveRepoState().graph;
  // A plain click leaves multi-select mode. Invalidate any in-flight
  // aggregation and drop the multi-commit state before selecting.
  slice.multiVersion.update((v) => v + 1);
  slice.selectedOids.set([]);
  slice.selectionAnchor.set(oid);
  resetMultiAggregate(slice);
  slice.selectedOid.set(oid);
  slice.selectedCommit.set(null);
  slice.selectedCommitFiles.set([]);
  saveGraphViewState(get(activeRepoPath), { selectedOid: oid });
  await loadCommitDetail(slice, oid);
}

/** Commit-row shape needed for range selection (graph display order). */
type RangeNode = { oid: string; row: number };

/**
 * Order a selection newest-first using the graph rows from the backend, and
 * report whether the selected commits sit on adjacent rows.
 *
 * Ordering here — not from the caller's click order or the loaded viewport
 * nodes — matters: Ctrl-clicks can arrive oldest-first, and some OIDs may sit
 * outside the currently loaded window.
 */
async function orderSelectionByRow(
  oids: string[],
): Promise<{ oids: string[]; contiguous: boolean }> {
  const rows = await Promise.all(
    oids.map((oid) => apiGetCommitRow(oid).catch(() => null)),
  );
  const ordered = oids
    .map((oid, i) => ({ oid, row: rows[i] }))
    .sort((a, b) => (a.row ?? Infinity) - (b.row ?? Infinity))
    .map((p) => p.oid);
  const known = rows
    .filter((r): r is number => r !== null)
    .sort((a, b) => a - b);
  let contiguous = known.length === rows.length && known.length > 0;
  for (let i = 1; i < known.length; i++) {
    if (known[i] - known[i - 1] !== 1) {
      contiguous = false;
      break;
    }
  }
  return { oids: ordered, contiguous };
}

/** Above this many selected commits, skip the precise replay (O(N) merges)
 *  and fall back to the cheap two-endpoint net diff. */
const MAX_PRECISE_COMMITS = 200;

/** A precise aggregate ready to drop into the graph slice. */
type PreciseAggregate = {
  files: CommitFileChange[];
  base: string | null;
  tree: string;
};

/** Toast that we fell back to the net diff (cross-branch or oversized). */
function notifyPreciseFallback(): void {
  addToast({ type: "warning", message: m.multi_commit_precise_fallback() });
}

/**
 * Replay the selected commits on the backend (git2 merge_trees) so only their
 * own changes are aggregated. Returns null — after toasting — when the
 * selection isn't a single branch or the call fails, so the caller falls back
 * to the net diff. The version guard keeps a stale response off the store.
 */
async function computePreciseAggregate(
  oids: string[],
  version: number,
  slice: GraphSlice,
): Promise<PreciseAggregate | null> {
  try {
    const agg = await apiGetAggregatedDiff(oids);
    if (get(slice.multiVersion) !== version) return null;
    if (!agg.linear || !agg.result_tree) {
      notifyPreciseFallback();
      return null;
    }
    return {
      files: agg.files,
      base: agg.base_oid || null,
      tree: agg.result_tree,
    };
  } catch {
    if (get(slice.multiVersion) === version) notifyPreciseFallback();
    return null;
  }
}

/**
 * Enter multi-select with a concrete set of commits (any order — ordered
 * newest-first internally from graph rows). Bumps the version guard so an
 * earlier in-flight aggregation is discarded; one or zero commits fall back
 * to the ordinary single detail.
 */
async function applyMultiSelection(
  oids: string[],
  anchor: string,
  slice = getActiveRepoState().graph,
): Promise<void> {
  const version = get(slice.multiVersion) + 1;
  slice.multiVersion.set(version);
  slice.fileDiffPanel.set(null);
  slice.loadingFileDiff.set(false);

  if (oids.length < 2) {
    if (oids.length === 1) {
      // Record the selection synchronously: loading the single commit's
      // detail must not block a fast second Ctrl-click from growing this
      // into a multi-selection.
      slice.selectedOids.set(oids);
      slice.selectionAnchor.set(oids[0]);
      resetMultiAggregate(slice);
      slice.selectedOid.set(oids[0]);
      slice.selectedCommit.set(null);
      slice.selectedCommitFiles.set([]);
      void loadCommitDetail(slice, oids[0]);
    } else {
      clearCommitSelection();
    }
    return;
  }

  // Order newest-first from the backend graph rows; Ctrl-clicks can arrive in
  // either direction and some OIDs may be outside the loaded viewport.
  const ordered = await orderSelectionByRow(oids);
  if (get(slice.multiVersion) !== version) return;
  const sortedOids = ordered.oids;
  const contiguous = ordered.contiguous;

  slice.selectionAnchor.set(anchor);
  slice.selectedOids.set(sortedOids);
  slice.selectedCommit.set(null);
  slice.selectedCommitFiles.set([]);
  // Drop the single-commit focus so a late detail load from the first
  // Ctrl-click cannot repopulate the single pane mid-multi-selection.
  slice.selectedOid.set(null);
  resetMultiAggregate(slice);
  slice.loadingAggregated.set(true);

  try {
    const tip = sortedOids[0];
    const earliest = sortedOids[sortedOids.length - 1];
    const commits = await Promise.all(sortedOids.map((oid) => apiGetCommitDetail(oid)));
    if (get(slice.multiVersion) !== version) return;

    // Non-contiguous selections need the precise replay (only the selected
    // commits). Contiguous ones already equal the net diff; an oversized
    // selection stays on the net diff to avoid an O(N) merge storm.
    let precise: PreciseAggregate | null = null;
    if (!contiguous) {
      if (sortedOids.length > MAX_PRECISE_COMMITS) {
        notifyPreciseFallback();
      } else {
        precise = await computePreciseAggregate(sortedOids, version, slice);
        if (get(slice.multiVersion) !== version) return;
      }
    }

    let files: CommitFileChange[];
    if (precise) {
      files = precise.files;
      slice.aggregatePrecise.set(true);
      slice.aggregateBaseOid.set(precise.base);
      slice.aggregateResultTree.set(precise.tree);
      slice.multiBaseOid.set(precise.base);
      slice.multiTipOid.set(tip);
    } else {
      // Net diff: base = first parent of the oldest selection, tip = newest.
      // This is exact for contiguous selections and the fallback otherwise.
      const base = commits[commits.length - 1]?.parents?.[0] ?? null;
      if (base) {
        files = await getDiffBetweenCommits(base, tip);
      } else {
        // Root commit has no parent, and diff_commits needs two real OIDs.
        // Combine the root's own files with the diff from root to tip.
        const [rootFiles, rest] = await Promise.all([
          apiGetCommitFiles(earliest).catch(() => [] as CommitFileChange[]),
          getDiffBetweenCommits(earliest, tip).catch(() => [] as CommitFileChange[]),
        ]);
        const byPath = new Map<string, CommitFileChange>();
        for (const f of rootFiles) byPath.set(f.path, f);
        for (const f of rest) byPath.set(f.path, f);
        files = [...byPath.values()];
      }
      if (get(slice.multiVersion) !== version) return;
      slice.aggregatePrecise.set(false);
      slice.aggregateBaseOid.set(null);
      slice.aggregateResultTree.set(null);
      slice.multiBaseOid.set(base);
      slice.multiTipOid.set(tip);
    }

    slice.multiCommits.set(commits);
    slice.aggregatedFiles.set(files);
  } catch {
    if (get(slice.multiVersion) !== version) return;
    slice.multiCommits.set([]);
    slice.aggregatedFiles.set([]);
  } finally {
    if (get(slice.multiVersion) === version) slice.loadingAggregated.set(false);
  }
}

/** Ctrl/Meta-click: toggle a commit in the selection.
 *
 *  A plain-click single selection is promoted into the multi-selection on the
 *  first Ctrl-click, so the previously focused commit and the clicked one both
 *  stay selected (standard file-manager semantics). The list is re-ordered
 *  newest-first internally, so clicks may arrive in either direction. */
export function toggleCommitSelection(oid: string) {
  const slice = getActiveRepoState().graph;
  const current = get(slice.selectedOids);
  // No multi-selection yet: seed it from the single-select focus (unless the
  // user Ctrl-clicked that very commit, which keeps it single-selected).
  const focused = current.length === 0 ? get(slice.selectedOid) : null;
  const base = focused && focused !== oid ? [focused] : current;
  const next = base.includes(oid)
    ? base.filter((o) => o !== oid)
    : [...base, oid];
  const anchor = get(slice.selectionAnchor) ?? oid;
  void applyMultiSelection(next, anchor, slice);
}

/**
 * Shift-click: select the contiguous range between the anchor and `current`
 * in graph display order. `nodes` is the currently loaded window in display
 * order (newest first); if the anchor scrolled out of it we fall back to the
 * clicked commit alone.
 */
export function selectCommitRange(current: string, nodes: RangeNode[]) {
  const slice = getActiveRepoState().graph;
  const anchor = get(slice.selectionAnchor);
  if (!anchor || anchor === current || nodes.length === 0) {
    void applyMultiSelection([current], current, slice);
    return;
  }
  const ordered = [...nodes].sort((a, b) => a.row - b.row);
  const ai = ordered.findIndex((n) => n.oid === anchor);
  const ci = ordered.findIndex((n) => n.oid === current);
  if (ai < 0 || ci < 0) {
    void applyMultiSelection([current], current, slice);
    return;
  }
  const lo = Math.min(ai, ci);
  const hi = Math.max(ai, ci);
  void applyMultiSelection(
    ordered.slice(lo, hi + 1).map((n) => n.oid),
    anchor,
    slice,
  );
}

/** Drop the multi-commit selection and return to the empty graph state. */
export function clearCommitSelection() {
  const slice = getActiveRepoState().graph;
  slice.multiVersion.update((v) => v + 1);
  slice.selectedOid.set(null);
  slice.selectedCommit.set(null);
  slice.selectedCommitFiles.set([]);
  slice.selectedOids.set([]);
  slice.selectionAnchor.set(null);
  slice.multiCommits.set([]);
  slice.multiBaseOid.set(null);
  slice.multiTipOid.set(null);
  slice.aggregatePrecise.set(false);
  slice.aggregateBaseOid.set(null);
  slice.aggregateResultTree.set(null);
  slice.aggregatedFiles.set([]);
  slice.loadingAggregated.set(false);
  slice.fileDiffPanel.set(null);
  slice.loadingFileDiff.set(false);
  slice.selectedGroup.set(null);
}

/**
 * Open the aggregated file diff for the current multi-selection: the file at
 * `tip` vs the file at `base` (empty old side when the oldest commit is a
 * root). Reuses the normal file-diff panel; the version guard keeps a late
 * response from landing after the selection changed.
 */
export async function openAggregatedFileDiff(path: string, oldPath?: string | null) {
  const slice = getActiveRepoState().graph;
  const version = get(slice.multiVersion);
  // Precise mode diffs the aggregated result tree against the base commit
  // (get_file_at_commit accepts a tree oid); net mode diffs the newest
  // selected commit against the oldest selection's parent.
  const precise = get(slice.aggregatePrecise);
  const resultTree = get(slice.aggregateResultTree);
  const newSide = precise && resultTree ? resultTree : get(slice.multiTipOid);
  const oldSide = precise ? get(slice.aggregateBaseOid) : get(slice.multiBaseOid);
  if (!newSide) return;
  slice.loadingFileDiff.set(true);
  slice.fileDiffPanel.set(null);
  try {
    const panel = await fetchDiffSides(newSide, oldSide, path, oldPath);
    if (get(slice.multiVersion) !== version) return;
    slice.fileDiffPanel.set(panel);
  } finally {
    if (get(slice.multiVersion) === version) slice.loadingFileDiff.set(false);
  }
}

export async function loadRefFiles(parentOid: string, commitOid: string, ref: string) {
  const slice = getActiveRepoState().graph;
  slice.selectedRef.set(ref);
  slice.loadingRefFiles.set(true);
  slice.refFiles.set(null);
  try {
    const files = await getDiffBetweenCommits(parentOid, commitOid);
    if (get(slice.selectedRef) === ref) {
      slice.refFiles.set(files);
    }
  } finally {
    if (get(slice.selectedRef) === ref) {
      slice.loadingRefFiles.set(false);
    }
  }
}

export function clearRefFiles() {
  selectedRef.set(null);
  refFiles.set(null);
  loadingRefFiles.set(false);
}

/**
 * Fetch raw old/new content for a file at a given commit and display
 * it in the DiffEditor panel.  The "old" side is the file at the
 * commit's first parent; the "new" side is the file at the commit itself.
 */
export async function openFileDiff(oid: string, path: string, oldPath?: string | null) {
  loadingFileDiff.set(true);
  fileDiffPanel.set(null);
  try {
    const commit = get(selectedCommit);
    const parentOid = commit?.parents?.[0] ?? null;
    fileDiffPanel.set(await fetchDiffSides(oid, parentOid, path, oldPath));
  } finally {
    loadingFileDiff.set(false);
  }
}

export function closeFileDiff() {
  fileDiffPanel.set(null);
  loadingFileDiff.set(false);
}

export async function navigateToCommit(oid: string) {
  const row = await apiGetCommitRow(oid);
  if (row === null) return;
  const offset = Math.max(0, row - 15);
  await loadViewport(offset);
  await selectCommit(oid);
}

export async function refreshUserEmails() {
  try {
    const identities = await apiGetUserIdentities();
    userEmails.set(identities);
  } catch {
    userEmails.set([]);
  }
}

/** Move selection to the next commit (down) in the graph. */
export function graphNavigateDown(): void {
  const oid = get(selectedOid);
  const vp = get(viewport);
  if (!vp) return;
  const nodes = vp.nodes;
  if (!oid) {
    if (nodes.length > 0) {
      selectedOid.set(nodes[0].oid);
    }
    return;
  }
  const idx = nodes.findIndex((n) => n.oid === oid);
  if (idx >= 0 && idx < nodes.length - 1) {
    selectedOid.set(nodes[idx + 1].oid);
  }
}

/** Move selection to the previous commit (up) in the graph. */
export function graphNavigateUp(): void {
  const oid = get(selectedOid);
  const vp = get(viewport);
  if (!vp) return;
  const nodes = vp.nodes;
  if (!oid) {
    if (nodes.length > 0) {
      selectedOid.set(nodes[nodes.length - 1].oid);
    }
    return;
  }
  const idx = nodes.findIndex((n) => n.oid === oid);
  if (idx > 0) {
    selectedOid.set(nodes[idx - 1].oid);
  }
}

/** Jump selection to the first commit in the graph. */
export function graphNavigateFirst(): void {
  loadViewport(0).then(() => {
    const vp = get(viewport);
    if (vp && vp.nodes.length > 0) {
      selectedOid.set(vp.nodes[0].oid);
    }
  });
}

/** Jump selection to the last commit in the graph. */
export function graphNavigateLast(): void {
  const vp = get(viewport);
  if (!vp) return;
  const lastOffset = Math.max(0, vp.total_count - 50);
  loadViewport(lastOffset).then(() => {
    const newVp = get(viewport);
    if (newVp && newVp.nodes.length > 0) {
      selectedOid.set(newVp.nodes[newVp.nodes.length - 1].oid);
    }
  });
}

/** Reset the active repo's graph selection/detail state.
 *  The viewport is NOT cleared — it's either restored from a sibling
 *  slice on tab switch or replaced when loadViewport() returns fresh data. */
export function clearGraphState() {
  getActiveRepoState().graph.clear();
}

/**
 * Drop the project-specific part of the view mode. Called on project
 * switch: branch names don't carry across repos, while the
 * first-parent toggle is generic and survives.
 *
 * The graph now defaults to the *current* branch (HEAD) instead of
 * "all branches". Pass the new repo's `head_branch` to scope to it;
 * pass `undefined` (detached HEAD / no active repo) to fall back to
 * all branches.
 */
export function resetGraphViewScope(headBranch?: string | null) {
  graphViewOptions.update((o) => ({
    ...o,
    branches: headBranch ? [headBranch] : [],
  }));
}

/**
 * Restore `path`'s persisted graph view state on project activation.
 *
 * Returns the saved state (if any) so the caller can also re-select its
 * commit after the viewport reload. Projects with no saved state keep the
 * default "scope to HEAD branch" behaviour.
 */
export function applyGraphViewState(
  path: string,
  headBranch?: string | null,
): GraphViewState | null {
  const saved = getGraphViewState(path);
  if (saved) {
    graphViewOptions.set({
      firstParent: saved.firstParent,
      branches: saved.branches,
    });
    getRepoState(path)?.graph.graphOffset.set(saved.offset);
    return saved;
  }
  resetGraphViewScope(headBranch);
  return null;
}

/** Full reset including viewport (used when no cache is available). */
export function resetGraphState() {
  getActiveRepoState().graph.reset();
}
