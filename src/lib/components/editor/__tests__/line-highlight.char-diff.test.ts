import { describe, it, expect } from "vitest";
import { highlightLineHtml } from "../line-highlight";

describe("highlightLineHtml — character-level marks", () => {
  it("wraps only the changed characters", () => {
    expect(highlightLineHtml(null, "const x = 1;", { from: 10, to: 11 }, "add")).toBe(
      'const x = <span class="char-diff-add">1</span>;',
    );
  });

  it("uses the remove class on the removed side", () => {
    expect(highlightLineHtml(null, "old", { from: 0, to: 3 }, "remove")).toBe(
      '<span class="char-diff-remove">old</span>',
    );
  });

  it("escapes source text even inside a changed span", () => {
    expect(highlightLineHtml(null, "<script>", { from: 0, to: 8 }, "add")).toBe(
      '<span class="char-diff-add">&lt;script&gt;</span>',
    );
  });

  it("falls back to the plain line when no range is given", () => {
    expect(highlightLineHtml(null, "a < b", null)).toBe("a &lt; b");
  });

  it("ignores an empty range", () => {
    expect(highlightLineHtml(null, "hello", { from: 2, to: 2 }, "add")).toBe("hello");
  });
});
