import { describe, it, expect } from "vitest";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { MERGE_DIFF_CONFIG } from "../diff-config";

/**
 * Every diff surface — single commit, the aggregated multi-commit
 * selection (net and precise tree-merge mode), compare, tags, stash,
 * PR/MR — renders through `DiffEditor`, so they share one `MergeView`
 * configuration by construction. This guard keeps it that way: a second
 * `new MergeView(...)` call site that forgot `diffConfig` would fall back
 * to the package default and start painting whole hunks (unchanged lines
 * included) as modified again.
 */
const SRC = join(process.cwd(), "src");
const WRAPPER = join("lib", "components", "editor", "diff-config.ts");

function walk(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    if (name === "node_modules" || name.startsWith(".")) continue;
    const full = join(dir, name);
    if (statSync(full).isDirectory()) walk(full, out);
    else if (/\.(ts|svelte)$/.test(name) && !name.endsWith(".test.ts")) out.push(full);
  }
  return out;
}

describe("MergeView construction", () => {
  it("keeps the precision budget out of the package default", () => {
    // The default `scanLimit: 500` collapses any >16 KB change region into
    // one change; 100_000 pushes the surrender point past anything a source
    // diff realistically reaches.
    expect(MERGE_DIFF_CONFIG.scanLimit).toBeGreaterThan(16_000 / 32);
    expect(MERGE_DIFF_CONFIG.timeout).toBeGreaterThan(0);
  });

  it("only ever happens through diff-config.ts", () => {
    const offenders = walk(SRC)
      .filter((file) => {
        const text = readFileSync(file, "utf8");
        return /new MergeView\(|unifiedMergeView\(/.test(text);
      })
      .map((file) => relative(SRC, file).split(sep).join("/"))
      .filter((file) => file !== WRAPPER.split(sep).join("/"));

    expect(offenders).toEqual([]);
  });
});