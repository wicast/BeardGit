import { afterEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";

// jsdom's localStorage in this environment lacks removeItem/clear.
const lsStore = vi.hoisted(() => {
  const store = new Map<string, string>();
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => {
        store.set(key, value);
      },
      removeItem: (key: string) => {
        store.delete(key);
      },
      clear: () => store.clear(),
    },
  });
  return store;
});
import { activeRepoPath } from "../repo-state";
import { __resetViewMemory, forgetScope, remembered, rememberedPersisted, scoped } from "../viewMemory";

afterEach(() => {
  __resetViewMemory();
  activeRepoPath.set(null);
});

describe("viewMemory", () => {
  it("returns the same store for the same key, keeping the value", () => {
    const first = remembered("branches.filter", "");
    first.set("feat/");
    // A remount asks again with the initial value — the remembered one wins.
    const second = remembered("branches.filter", "");
    expect(second).toBe(first);
    expect(get(second)).toBe("feat/");
  });

  it("scopes keys to the active repository", () => {
    activeRepoPath.set("/repo/a");
    expect(scoped("k")).toBe("/repo/a::k");
    activeRepoPath.set(null);
    expect(scoped("k")).toBe("k");
  });

  it("forgetScope drops one repository's cells and nothing else", () => {
    activeRepoPath.set("/repo/a");
    remembered(scoped("k"), 1).set(2);
    activeRepoPath.set("/repo/b");
    remembered(scoped("k"), 1).set(3);
    remembered("global", 1).set(4);

    forgetScope("/repo/a");

    activeRepoPath.set("/repo/a");
    expect(get(remembered(scoped("k"), 1))).toBe(1);
    activeRepoPath.set("/repo/b");
    expect(get(remembered(scoped("k"), 1))).toBe(3);
    expect(get(remembered("global", 1))).toBe(4);
  });

  it("rememberedPersisted keeps a value after the memory cell is dropped", () => {
    activeRepoPath.set("/repo/a");
    rememberedPersisted(scoped("branches.localCollapsed"), false).set(true);

    // An app restart (or closing the project tab) drops RAM cells; the
    // localStorage mirror is what the next mount hydrates from.
    forgetScope("/repo/a");
    activeRepoPath.set("/repo/a");
    expect(get(rememberedPersisted(scoped("branches.localCollapsed"), false))).toBe(true);
  });

  it("rememberedPersisted round-trips a Set of collapsed folders", () => {
    activeRepoPath.set("/repo/a");
    const folders = rememberedPersisted(scoped("branches.collapsedFolders"), new Set<string>());
    folders.update((s) => new Set([...s, "local:feat/x"]));

    forgetScope("/repo/a");
    expect(get(rememberedPersisted(scoped("branches.collapsedFolders"), new Set<string>()))).toEqual(
      new Set(["local:feat/x"]),
    );
  });

  it("rememberedPersisted keeps repositories separate", () => {
    activeRepoPath.set("/repo/a");
    rememberedPersisted(scoped("branches.localCollapsed"), false).set(true);
    activeRepoPath.set("/repo/b");
    expect(get(rememberedPersisted(scoped("branches.localCollapsed"), false))).toBe(false);
  });
});
