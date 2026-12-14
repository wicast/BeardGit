/**
 * Line-first diff for the side-by-side viewer.
 *
 * `@codemirror/merge` diffs at the character level, and its precise pass is
 * quadratic in the edit distance — measured in *characters*. A 40 KB pair
 * with a few hundred changed lines can cost several seconds, and with the
 * package default budget (`scanLimit: 500`) anything over 16 KB of changed
 * text collapses into one change that paints every line inside it, so
 * unchanged code (`namespace UI.Panels {`, `/// <summary>`) looks modified.
 * Raising the budget alone trades that for the multi-second freeze: the
 * precise pass still cannot finish for anything heavily edited.
 *
 * So the work is split the way other diff viewers split it:
 *
 * 1. **Lines first.** Both sides are mapped to a string of one-character
 *    line ids (one id per distinct line, interned across both sides) and the
 *    package's own diff runs over that. The input is now as long as the line
 *    count instead of the byte count, so the quadratic pass is negligible: a
 *    12 000-line, 600 KB pair takes ~10 ms.
 * 2. **Characters second.** Each line block is re-diffed with the package's
 *    char-level pass (`presentableDiff`, so word-boundary alignment and
 *    short-gap merging are kept) and the sub-changes are mapped back to
 *    absolute offsets. Blocks too large to refine cheaply stay whole-line
 *    changes, which is what `MergeView` colours anyway.
 *
 * Newline terminators are not part of a line id, so a file whose only edit is
 * a missing final newline still reports exactly one change at the end of the
 * file instead of nothing or a whole-file block.
 *
 * Because the blocks are line aligned, `MergeView`'s own line snapping is a
 * no-op and every hunk it receives is a real, separate edit.
 *
 * Measured on the file from the bug report (30 KB, 1080 → 1068 lines) this
 * produces exactly the same 24 chunks and the same 32 changed lines as the
 * package's precise diff, in 13 ms. On a 44 KB span covering several commits
 * (~900 changed lines) where the precise pass needs ~7 s: 402 chunks / 878
 * tinted lines in 72 ms, versus 39 chunks with an 8 KB block under a plain
 * budget.
 */

import { Change, diff, presentableDiff, type DiffConfig } from "@codemirror/merge";

/** Char-level budget for one line block — blocks are small by construction. */
const BLOCK_DIFF_CONFIG: DiffConfig = { scanLimit: 4_000, timeout: 60 };

/** Blocks above this size are reported as one whole-line change. */
const MAX_REFINED_BLOCK_CHARS = 20_000;

/** Budget for the fallback when line ids run out (see {@link ID_MAX}). */
const BUDGET_CONFIG: DiffConfig = { scanLimit: 100_000, timeout: 300 };

/**
 * Line ids are single UTF-16 code units in this range, which keeps the id
 * string one character per line. Files with more distinct lines than that
 * fall back to the plain budgeted char diff.
 */
const ID_BASE = 0x0100;
const ID_MAX = 0xd7ff;

interface LineRefs {
  /** One id character per line, in order. */
  ids: string;
  /** Character offset in the source text where each line starts. */
  starts: number[];
}

/**
 * Build line refs for `text`, interning line ids in `seen` so that the same
 * line gets the same id on both sides. The map must be shared across the two
 * texts of one comparison — a per-side map would number lines by order of
 * first appearance and report identical content as a clean diff.
 *
 * A line's id covers its text without the terminating newline, and the final
 * line is included even when it has no terminator or is empty.
 */
function lineRefs(text: string, seen: Map<string, number>): LineRefs {
  const starts: number[] = [];
  const ids: string[] = [];
  const push = (content: string, start: number) => {
    let id = seen.get(content);
    if (id === undefined) {
      id = seen.size;
      seen.set(content, id);
    }
    starts.push(start);
    ids.push(String.fromCharCode(ID_BASE + id));
  };

  let pos = 0;
  for (;;) {
    const nl = text.indexOf("\n", pos);
    if (nl === -1) {
      // A trailing newline leaves no line after it: the terminator belongs to
      // the last line, so `starts[ids.length]` is the end of that line.
      if (pos < text.length) push(text.slice(pos), pos);
      break;
    }
    push(text.slice(pos, nl), pos);
    pos = nl + 1;
  }
  return { ids: ids.join(""), starts };
}

/**
 * Diff `a` → `b` with line-level blocks and char-level detail inside them.
 *
 * Passed to `MergeView` as `diffConfig.override`, so it replaces the
 * package's own change list for every diff surface in the app.
 */
export function lineAlignedChanges(a: string, b: string): readonly Change[] {
  const seen = new Map<string, number>();
  const refA = lineRefs(a, seen);
  const refB = lineRefs(b, seen);
  if (ID_BASE + seen.size > ID_MAX) return presentableDiff(a, b, BUDGET_CONFIG);

  // Line-level pass. `scanLimit` is irrelevant at this length; the timeout
  // only guards a pathological pair (tens of thousands of fully different
  // lines) from spinning, and a crude answer there is one whole-file block —
  // the same thing the char-level pass would have produced much later.
  const blocks = diff(refA.ids, refB.ids, { scanLimit: 1e9, timeout: 200 });

  const changes: Change[] = [];
  for (const block of blocks) {
    const fromA = refA.starts[block.fromA] ?? a.length;
    const toA = refA.starts[block.toA] ?? a.length;
    const fromB = refB.starts[block.fromB] ?? b.length;
    const toB = refB.starts[block.toB] ?? b.length;
    const textA = a.slice(fromA, toA);
    const textB = b.slice(fromB, toB);

    if (textA.length + textB.length > MAX_REFINED_BLOCK_CHARS) {
      changes.push(new Change(fromA, toA, fromB, toB));
      continue;
    }
    for (const inner of presentableDiff(textA, textB, BLOCK_DIFF_CONFIG)) {
      changes.push(
        new Change(
          fromA + inner.fromA,
          fromA + inner.toA,
          fromB + inner.fromB,
          fromB + inner.toB,
        ),
      );
    }
  }

  // Line ids ignore the terminating newline, so a final newline that only one
  // side has is not a line-level change. Report it on its own instead of
  // dropping it (a real edit) or widening the last block to the whole file.
  const end = changes[changes.length - 1];
  if (a.endsWith("\n") && !b.endsWith("\n")) {
    if (!end || end.toA < a.length) {
      changes.push(new Change(a.length - 1, a.length, b.length, b.length));
    }
  } else if (!a.endsWith("\n") && b.endsWith("\n")) {
    if (!end || end.toB < b.length) {
      changes.push(new Change(a.length, a.length, b.length - 1, b.length));
    }
  }

  return changes;
}