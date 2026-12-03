/**
 * The character-level diff theme is opt-in: the base CodeMirror theme
 * deliberately hides `.cm-changedText`, so this extension has to put a
 * visible, theme-token-derived background back for both sides.
 */
import { describe, expect, it } from "vitest";
import { createCharDiffTheme } from "../codemirror-theme";

function stringValues(node: unknown, out: string[] = [], seen = new WeakSet<object>()): string[] {
  if (typeof node === "string") {
    out.push(node);
    return out;
  }
  if (!node || typeof node !== "object") return out;
  if (seen.has(node)) return out;
  seen.add(node);
  for (const value of Object.values(node)) stringValues(value, out, seen);
  return out;
}

describe("createCharDiffTheme", () => {
  it("overrides the base theme's hidden .cm-changedText with a background", () => {
    const values = stringValues(createCharDiffTheme());
    const joined = values.join("|");

    expect(joined).toContain("cm-merge-a .cm-changedText");
    expect(joined).toContain("cm-merge-b .cm-changedText");
    expect(joined).toContain("!important");
  });

  it("uses theme tokens rather than baked-in colours", () => {
    const values = stringValues(createCharDiffTheme()).join("|");
    expect(values).toContain("var(--accent-red)");
    expect(values).toContain("var(--accent-green)");
    expect(values).not.toMatch(/#[0-9a-fA-F]{3,8}\b/);
  });
});
