import { describe, it, expect } from "vitest";
import { presentableDiff, type Change } from "@codemirror/merge";
import { lineAlignedChanges } from "../line-diff";

const MARKER = "\t/// <summary>未改动的标记行</summary>";
const PAD =
  '\t\tSetLabel(node, "lorem ipsum dolor sit amet consectetur adipiscing elit");';

/**
 * Apply a change list to `a` and return the implied `b`. Every diff must
 * satisfy this — it is the property that catches offset arithmetic bugs in
 * the line→character mapping.
 */
function applyChanges(a: string, b: string, changes: readonly Change[]): string {
  let out = "";
  let pos = 0;
  for (const change of changes) {
    if (change.fromA < pos) throw new Error(`overlapping change at ${change.fromA}`);
    out += a.slice(pos, change.fromA) + b.slice(change.fromB, change.toB);
    pos = change.toA;
  }
  return out + a.slice(pos);
}

function roundTrip(a: string, b: string) {
  const changes = lineAlignedChanges(a, b);
  expect(applyChanges(a, b, changes)).toBe(b);
  return changes;
}

/** The commit from the bug report: a handful of edits in a ~35 KB file. */
function buildCSharpPair(): { a: string; b: string } {
  const a: string[] = [];
  const b: string[] = [];
  const same = (line: string) => {
    a.push(line);
    b.push(line);
  };

  for (let i = 0; i < 5; i++) same(`using Lib${i};`);
  a.push("using Localization;", "using Localization.ILocalizeAndMono;");

  for (let i = 0; i < 120; i++) same(`${PAD} // ${i}`);

  a.push(MARKER, "\tpublic class CodexPanel : Panel<CodexDataSet, CodexView>, ILocalize");
  b.push(MARKER, "\tpublic class CodexPanel : Panel<CodexDataSet, CodexView>");

  for (let i = 0; i < 120; i++) same(`${PAD} // more ${i}`);
  b.push(
    "\t/// 本地化同样按元素拆开，面板自己不做 ILocalize：",
    "\t/// 固定文案挂在节点上，由组件随语言切换刷新；",
    "\t/// DataSet 只放 key 的字段，节点上的 UIBind 负责 key→文案。",
  );

  for (let i = 0; i < 120; i++) same(`${PAD} // tail ${i}`);
  a.push("\t\t_rebuildList(_lastTabIndex);");
  b.push("\t\t_rebuildList(_lastTabIndex, keepSelection: false);");
  for (let i = 0; i < 5; i++) same(`using Tail${i};`);

  return { a: a.join("\n"), b: b.join("\n") };
}

/** Several commits' worth of churn between the two sides. */
function buildChurnedPair(): { a: string; b: string } {
  const a: string[] = [];
  const b: string[] = [];
  for (let i = 0; i < 400; i++) {
    a.push(`\t\tLegacyCall(${i}, "old path alpha");`);
    b.push(
      i % 3 === 0
        ? `\t\tNewCall(${i}, "new path beta", extra);`
        : `\t\tLegacyCall(${i}, "old path alpha");`,
    );
  }
  // A larger untouched tail keeps the file realistic.
  for (let i = 0; i < 200; i++) {
    a.push(`${PAD} // tail ${i}`);
    b.push(`${PAD} // tail ${i}`);
  }
  return { a: a.join("\n"), b: b.join("\n") };
}

describe("lineAlignedChanges", () => {
  it("rebuilds the new side for every shape of edit", () => {
    const cases: Array<[string, string, string]> = [
      ["identical", "a\nb\nc", "a\nb\nc"],
      ["empty both", "", ""],
      ["whole file added", "", "a\nb\n"],
      ["whole file deleted", "a\nb\n", ""],
      ["insert only", "a\nc", "a\nb\nc"],
      ["delete only", "a\nb\nc", "a\nc"],
      ["no trailing newline", "a\nb", "a\nB"],
      ["trailing newline added", "a\nb", "a\nb\n"],
      ["trailing newline removed", "a\nb\n", "a\nb"],
      ["only trailing newline differs", "a\nb", "a\nb\n"],
      ["single line replaced", "x", "y"],
      ["empty line inserted", "a\nb", "a\n\nb"],
      ["crlf content", "a\r\nb\r\nc", "a\r\nB\r\nc"],
      ["duplicate-heavy", "}\n}\n}\nx\n}\n}\n", "}\n}\ny\n}\n}\n"],
      ["reordered blocks", "one\ntwo\nthree\n", "three\none\ntwo\n"],
    ];
    for (const [label, a, b] of cases) {
      expect(roundTrip(a, b), label).toBeDefined();
    }
  });

  it("rebuilds the churned pair and a real-shaped commit pair", () => {
    const csharp = buildCSharpPair();
    const churned = buildChurnedPair();
    roundTrip(csharp.a, csharp.b);
    roundTrip(churned.a, churned.b);
    roundTrip(churned.b, churned.a);
  });

  it("reports a missing final newline as one small change", () => {
    const changes = lineAlignedChanges("a\nb", "a\nb\n");
    expect(changes).toHaveLength(1);
    expect(changes[0].toA - changes[0].fromA).toBe(0);
    expect(changes[0].toB - changes[0].fromB).toBe(1);
  });

  it("reports identical content as no change", () => {
    expect(lineAlignedChanges("a\nb\n", "a\nb\n")).toHaveLength(0);
  });

  it("keeps an untouched line out of the change blocks", () => {
    const { a, b } = buildCSharpPair();
    const changes = lineAlignedChanges(a, b);
    expect(changes.length).toBeGreaterThanOrEqual(4);
    for (const change of changes) {
      expect(a.slice(change.fromA, change.toA)).not.toContain(MARKER.trim());
      expect(b.slice(change.fromB, change.toB)).not.toContain(MARKER.trim());
      // Each edit is local: a block is not allowed to swallow the file.
      expect(change.toA - change.fromA).toBeLessThan(400);
      expect(change.toB - change.fromB).toBeLessThan(400);
    }
  });

  it("keeps heavy churn local instead of collapsing into one block", () => {
    const { a, b } = buildChurnedPair();
    const changes = lineAlignedChanges(a, b);
    expect(changes.length).toBeGreaterThan(100);
    for (const change of changes) {
      expect(change.toA - change.fromA).toBeLessThan(400);
    }
  });

  it("beats the package default on the same input", () => {
    const { a, b } = buildCSharpPair();
    expect(a.length).toBeGreaterThan(20_000);
    // The default budget gives up above 16 KB of changed text: one change.
    expect(presentableDiff(a, b, { scanLimit: 500 })).toHaveLength(1);
    expect(presentableDiff(a, b, { override: lineAlignedChanges }).length).toBeGreaterThan(3);
  });
});