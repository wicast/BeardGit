import { describe, it, expect } from "vitest";
import { presentableDiff } from "@codemirror/merge";
import { MERGE_DIFF_CONFIG } from "../diff-config";

/**
 * A ~35 KB C# file edited the way the CodexPanel commit edits its file:
 * a couple of `using` lines dropped, a doc comment rewritten, one class
 * declaration changed — with large stretches of identical code (including
 * a `/// <summary>` block) in between.
 */
const MARKER = "\t/// <summary>未改动的标记行</summary>";
const PAD = "\t\tSetLabel(node, \"lorem ipsum dolor sit amet consectetur adipiscing elit\");";

function buildPair(): { a: string; b: string } {
  const a: string[] = [];
  const b: string[] = [];
  const same = (line: string) => {
    a.push(line);
    b.push(line);
  };

  for (let i = 0; i < 5; i++) same(`using Lib${i};`);

  // Edit 1 — two imports removed (old side only).
  a.push("using Localization;", "using Localization.ILocalizeAndMono;");

  // Identical slab that pushes the differing region past the 16 KB
  // default budget of @codemirror/merge.
  for (let i = 0; i < 120; i++) same(`${PAD} // ${i}`);

  // Edit 2 — a doc-comment marker line stays identical, the declaration
  // right below it changes.
  a.push(MARKER, "\tpublic class CodexPanel : Panel<CodexDataSet, CodexView>, ILocalize");
  b.push(MARKER, "\tpublic class CodexPanel : Panel<CodexDataSet, CodexView>");

  for (let i = 0; i < 120; i++) same(`${PAD} // more ${i}`);

  // Edit 3 — three comment lines inserted (new side only).
  b.push(
    "\t/// 本地化同样按元素拆开，面板自己不做 ILocalize：",
    "\t/// 固定文案挂在节点上，由组件随语言切换刷新；",
    "\t/// DataSet 只放 key 的字段，节点上的 UIBind 负责 key→文案。",
  );

  for (let i = 0; i < 120; i++) same(`${PAD} // tail ${i}`);

  // Edit 4 — one line edited in place.
  a.push("\t\t_rebuildList(_lastTabIndex);");
  b.push("\t\t_rebuildList(_lastTabIndex, keepSelection: false);");

  for (let i = 0; i < 5; i++) same(`using Tail${i};`);

  return { a: a.join("\n"), b: b.join("\n") };
}

describe("MERGE_DIFF_CONFIG", () => {
  const { a, b } = buildPair();

  it("covers a fixture large enough for the package default to give up", () => {
    expect(a.length).toBeGreaterThan(20_000);
  });

  it("documents why the package default is unusable here", () => {
    // `@codemirror/merge` defaults to `{ scanLimit: 500 }`, which returns a
    // single change for the whole region once it exceeds 16 KB of changed
    // text. `MergeView` then tints every line in that change, unchanged
    // lines included — the "identical code marked as a diff" bug.
    const chunks = presentableDiff(a, b, { scanLimit: 500 });
    expect(chunks).toHaveLength(1);
  });

  it("keeps each edit a separate, small change", () => {
    const chunks = presentableDiff(a, b, MERGE_DIFF_CONFIG);
    expect(chunks.length).toBeGreaterThanOrEqual(4);
    for (const change of chunks) {
      // A real edit is a handful of characters; a coarse block is the poke.
      expect(change.toA - change.fromA).toBeLessThan(400);
      expect(change.toB - change.fromB).toBeLessThan(400);
    }
  });

  it("never swallows a line that both sides share", () => {
    const chunks = presentableDiff(a, b, MERGE_DIFF_CONFIG);
    for (const change of chunks) {
      expect(a.slice(change.fromA, change.toA)).not.toContain(MARKER.trim());
      expect(b.slice(change.fromB, change.toB)).not.toContain(MARKER.trim());
    }
  });
});