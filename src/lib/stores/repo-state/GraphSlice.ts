/**
 * Per-repo commit-graph state (RepoState slice).
 *
 * Holds one repo's rendered viewport window, scroll offset, commit selection,
 * ref-badge diff, and the file-diff panel. Because every open repo owns its
 * own `GraphSlice`, the graph position + selection survive tab switches as a
 * pointer swap (`setActiveRepoPath`) instead of the old `viewportCache` Map +
 * `clearGraphState` choreography that used to live in `stores/graph.ts` and be
 * driven from `projects.ts` (spec 08).
 *
 * View options (`graphViewOptions`) and the current user's identities
 * (`userEmails`) are NOT here: the first-parent toggle is a session preference
 * and the lane budget is derived from the window width, so both are
 * window-scoped and stay module-level in `graph.ts`.
 *
 * Fields are plain Svelte `writable`s (not `$state` runes) — see the note in
 * `./index.ts` for why the fallback was chosen for this migration step.
 */

import { writable } from "svelte/store";
import type { GraphViewport, CommitInfo, CommitFileChange } from "../../types";
import type { RawDiffContent } from "../graph";

export class GraphSlice {
  /** The rendered viewport window (nodes + lane geometry). */
  readonly viewport = writable<GraphViewport | null>(null);
  /** Scroll offset of the top visible row. */
  readonly graphOffset = writable(0);
  /** OID of the selected commit (drives CommitDetail). */
  readonly selectedOid = writable<string | null>(null);
  /** Group ID of the selected lane segment (dims other branches). */
  readonly selectedGroup = writable<number | null>(null);
  readonly selectedCommit = writable<CommitInfo | null>(null);
  readonly selectedCommitFiles = writable<CommitFileChange[]>([]);
  /** Ref name of the currently expanded merge-badge diff. */
  readonly selectedRef = writable<string | null>(null);
  /** Files changed between the merge commit's parents (for ref badge click). */
  readonly refFiles = writable<CommitFileChange[] | null>(null);
  readonly loadingRefFiles = writable(false);
  readonly fileDiffPanel = writable<RawDiffContent | null>(null);
  readonly loadingFileDiff = writable(false);

  // ── Multi-commit selection (Ctrl / Shift click in the graph) ─────────
  /** OIDs of all selected commits, in graph order (index 0 = newest / tip). */
  readonly selectedOids = writable<string[]>([]);
  /** OID anchoring Shift-range selection. Stored as OID, not row, so it
   *  survives scrolling. */
  readonly selectionAnchor = writable<string | null>(null);
  /** Detail of each selected commit, for the multi-commit summary panel. */
  readonly multiCommits = writable<CommitInfo[]>([]);
  /** Endpoints of the aggregated (net) diff across the selection. */
  readonly multiBaseOid = writable<string | null>(null);
  readonly multiTipOid = writable<string | null>(null);
  /** True when a non-contiguous selection shows a precise aggregated diff
   *  (replayed selected commits) rather than the two-endpoint net diff. */
  readonly aggregatePrecise = writable(false);
  /** Base commit of the precise aggregate (oldest selection's parent). */
  readonly aggregateBaseOid = writable<string | null>(null);
  /** Result tree oid of the precise aggregate (dangling tree). Empty in net mode. */
  readonly aggregateResultTree = writable<string | null>(null);
  /** Union of changed files across the selected commits. */
  readonly aggregatedFiles = writable<CommitFileChange[]>([]);
  readonly loadingAggregated = writable(false);
  /** Bumped on every selection change; invalidates in-flight responses. */
  readonly multiVersion = writable(0);

  /** Reset selection/detail state, keeping the viewport. Mirrors the old
   *  `clearGraphState` — the viewport is either restored from a sibling
   *  slice on tab switch or replaced when `loadViewport()` returns fresh. */
  clear(): void {
    this.selectedOid.set(null);
    this.selectedCommit.set(null);
    this.selectedCommitFiles.set([]);
    this.selectedRef.set(null);
    this.refFiles.set(null);
    this.loadingRefFiles.set(false);
    this.fileDiffPanel.set(null);
    this.loadingFileDiff.set(false);
    this.selectedGroup.set(null);
    this.selectedOids.set([]);
    this.selectionAnchor.set(null);
    this.multiCommits.set([]);
    this.multiBaseOid.set(null);
    this.multiTipOid.set(null);
    this.aggregatedFiles.set([]);
    this.loadingAggregated.set(false);
    this.multiVersion.update((v) => v + 1);
  }

  /** Full reset including the viewport. Mirrors the old `resetGraphState`. */
  reset(): void {
    this.clear();
    this.viewport.set(null);
    this.graphOffset.set(0);
  }
}
