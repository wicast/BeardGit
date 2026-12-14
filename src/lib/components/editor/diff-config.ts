/**
 * Diff options for every `MergeView` in the app (`DiffEditor`).
 *
 * `@codemirror/merge` defaults to `{ scanLimit: 500 }`, which bounds how much
 * *changed text* its precise (Myers) pass may scan. When a differing region
 * is larger than `scanLimit * 64` characters — 16 KB with the default — it
 * stops trying and returns **one change spanning the whole region**, and
 * `MergeView` renders such a chunk by tinting every line inside it.
 *
 * The symptom is a diff that marks hundreds of unchanged lines: editing a
 * 30 KB C# file a handful of times painted everything from the first edit to
 * the last as one red/green block, `namespace UI.Panels {` and
 * `/// <summary>` included, even though both sides hold identical text.
 * Ordinary source files cross the 16 KB line easily, so the defaults are
 * unusable for a commit/file diff viewer.
 *
 * Raising `scanLimit` alone is not enough: the precise pass is quadratic in
 * the character edit distance, so a heavily edited file needs seconds and a
 * timeout then falls back to the same coarse blocks. {@link
 * lineAlignedChanges} therefore replaces the package's diff with a line-first
 * one, and the budget below only remains as the fallback it uses internally
 * (and for files with more distinct lines than the line-id space).
 */
import type { DiffConfig, DirectMergeConfig } from "@codemirror/merge";
import { MergeView } from "@codemirror/merge";
import { lineAlignedChanges } from "$lib/utils/line-diff";

export const MERGE_DIFF_CONFIG: DiffConfig = {
  scanLimit: 100_000,
  timeout: 300,
  override: lineAlignedChanges,
};

/**
 * Build a `MergeView` with {@link MERGE_DIFF_CONFIG} always applied.
 *
 * Every diff surface in the app goes through this: the single-commit
 * detail, the aggregated multi-commit selection (both the net and the
 * precise tree-merge mode), compare, tags, stash and PR/MR. They all
 * render through `DiffEditor`, and keeping the constructor here means a new
 * surface cannot silently pick up the package default and show the coarse
 * "everything from the first edit on is changed" blocks again.
 */
export function createMergeView(config: DirectMergeConfig): MergeView {
  return new MergeView({ ...config, diffConfig: MERGE_DIFF_CONFIG });
}