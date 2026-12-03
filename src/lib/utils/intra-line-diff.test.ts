import { describe, it, expect } from "vitest";
import { computeIntraLineChange, buildIntraLineRanges, type DiffLineLike } from "./intra-line-diff";

describe("computeIntraLineChange", () => {
  it("returns null for identical strings", () => {
    expect(computeIntraLineChange("const x = 1;", "const x = 1;")).toBeNull();
  });

  it("narrows a single-token edit to the changed characters", () => {
    const change = computeIntraLineChange("const x = 1;", "const x = 2;");
    expect(change).not.toBeNull();
    expect(change!.old).toEqual({ from: 10, to: 11 });
    expect(change!.new).toEqual({ from: 10, to: 11 });
  });

  it("highlights only the inserted side of an insertion", () => {
    const change = computeIntraLineChange("hello world", "hello brave world");
    expect(change!.old).toEqual({ from: 6, to: 6 });
    expect(change!.new).toEqual({ from: 6, to: 12 });
  });

  it("keeps the common suffix out of the highlighted range", () => {
    const change = computeIntraLineChange("foo bar", "qux bar");
    expect(change!.old).toEqual({ from: 0, to: 3 });
    expect(change!.new).toEqual({ from: 0, to: 3 });
  });

  it("never overlaps prefix and suffix for repeated text", () => {
    const change = computeIntraLineChange("aaaa", "aa");
    expect(change!.old).toEqual({ from: 2, to: 4 });
    expect(change!.new).toEqual({ from: 2, to: 2 });
  });
});

describe("buildIntraLineRanges", () => {
  it("pairs a removed/added line and records both sides", () => {
    const lines: DiffLineLike[] = [
      { origin: " ", content: "context" },
      { origin: "-", content: "const x = 1;" },
      { origin: "+", content: "const x = 2;" },
    ];
    const ranges = buildIntraLineRanges(lines);
    expect(ranges.get(1)).toEqual({ from: 10, to: 11 });
    expect(ranges.get(2)).toEqual({ from: 10, to: 11 });
  });

  it("leaves context lines and unpaired lines alone", () => {
    const lines: DiffLineLike[] = [
      { origin: " ", content: "context" },
      { origin: "-", content: "old" },
      { origin: "+", content: "new one" },
      { origin: "+", content: "new two" },
    ];
    const ranges = buildIntraLineRanges(lines);
    expect(ranges.has(0)).toBe(false);
    expect(ranges.has(3)).toBe(false);
    expect(ranges.get(1)).toEqual({ from: 0, to: 3 });
    expect(ranges.get(2)).toEqual({ from: 0, to: 7 });
  });

  it("does not pair lines across a context line", () => {
    const lines: DiffLineLike[] = [
      { origin: "-", content: "remove me" },
      { origin: " ", content: "context" },
      { origin: "+", content: "add me" },
    ];
    const ranges = buildIntraLineRanges(lines);
    expect(ranges.size).toBe(0);
  });
});
