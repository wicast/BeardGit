/**
 * Character-level ranges for hand-rolled (line-based) diff renderers.
 *
 * The staging panel in Changes owns its own DOM — hunk checkboxes,
 * stage/discard buttons — so it cannot host a CodeMirror MergeView.
 * CodeMirror's merge algorithm already does this calculation for the
 * side-by-side view; here we reproduce just the intra-line part so both
 * renderers can show *where* in a line the edit happened, not only that
 * the line changed.
 *
 * The algorithm is the classic longest-common-prefix / longest-common-
 * suffix scan. It is intentionally cheap (O(n) per line pair) because it
 * runs inside the render path of every changed line in a hunk.
 */

/** Half-open character range `[from, to)` inside a line. */
export interface CharRange {
  from: number;
  to: number;
}

/** The changed spans on both sides of a removed/added line pair. */
export interface IntraLineChange {
  old: CharRange;
  new: CharRange;
}

/** A single diff line, as consumed by `buildIntraLineRanges`. */
export interface DiffLineLike {
  origin: string;
  content: string;
}

/**
 * Find the changed character span in `oldText` / `newText`.
 *
 * Returns `null` when the two strings are identical or when the common
 * prefix/suffix covers the whole of both (nothing to highlight).
 */
export function computeIntraLineChange(oldText: string, newText: string): IntraLineChange | null {
  if (oldText === newText) return null;

  const maxPrefix = Math.min(oldText.length, newText.length);
  let prefix = 0;
  while (prefix < maxPrefix && oldText[prefix] === newText[prefix]) prefix++;

  // Never let the suffix overlap the prefix.
  const maxSuffix = maxPrefix - prefix;
  let suffix = 0;
  while (
    suffix < maxSuffix &&
    oldText[oldText.length - 1 - suffix] === newText[newText.length - 1 - suffix]
  ) {
    suffix++;
  }

  return {
    old: { from: prefix, to: oldText.length - suffix },
    new: { from: prefix, to: newText.length - suffix },
  };
}

/**
 * Map hunk line indices to the character span that actually changed.
 *
 * Removed (`-`) and added (`+`) lines that sit next to each other form a
 * change block. Within a block, lines are paired by their position so a
 * one-line edit — by far the common case — gets an exact match. When the
 * block has unequal sides, unpaired lines keep the whole-line highlight.
 */
export function buildIntraLineRanges(lines: readonly DiffLineLike[]): Map<number, CharRange> {
  const ranges = new Map<number, CharRange>();
  let removed: number[] = [];
  let added: number[] = [];

  const flush = () => {
    const pairs = Math.min(removed.length, added.length);
    for (let i = 0; i < pairs; i++) {
      const oldIdx = removed[i];
      const newIdx = added[i];
      const change = computeIntraLineChange(lines[oldIdx].content, lines[newIdx].content);
      if (!change) continue;
      if (change.old.from < change.old.to) ranges.set(oldIdx, change.old);
      if (change.new.from < change.new.to) ranges.set(newIdx, change.new);
    }
    removed = [];
    added = [];
  };

  for (let i = 0; i < lines.length; i++) {
    const origin = lines[i].origin;
    if (origin === "-") {
      removed.push(i);
    } else if (origin === "+") {
      added.push(i);
    } else {
      flush();
    }
  }
  flush();

  return ranges;
}
