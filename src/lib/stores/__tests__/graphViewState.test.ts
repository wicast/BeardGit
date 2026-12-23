/**
 * Persistent per-project Graph view state: switching projects or restarting
 * BeardGit must restore first-parent, branch scope, scroll offset, and the
 * selected commit independently for each repository.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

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

import {
  __resetGraphViewState,
  getGraphViewState,
  saveGraphViewState,
} from "../graphViewState";

beforeEach(() => {
  __resetGraphViewState();
  lsStore.clear();
});
afterEach(__resetGraphViewState);

describe("graphViewState", () => {
  it("persists partial updates and keeps projects separate", () => {
    saveGraphViewState("/repo/a", {
      firstParent: true,
      branches: ["feature/x"],
      selectedOid: "abc",
      offset: 42,
    });
    saveGraphViewState("/repo/a", { offset: 90 });

    expect(getGraphViewState("/repo/a")).toEqual({
      firstParent: true,
      branches: ["feature/x"],
      selectedOid: "abc",
      offset: 90,
    });
    expect(getGraphViewState("/repo/b")).toBeNull();
    expect(getGraphViewState(null)).toBeNull();
  });

  it("survives a fresh module cache (app restart)", () => {
    saveGraphViewState("/repo/a", { firstParent: true, branches: ["main"] });
    // Simulate a new process: drop the in-memory cache, keep localStorage.
    __resetGraphViewState(false);
    expect(getGraphViewState("/repo/a")).toEqual({
      firstParent: true,
      branches: ["main"],
      selectedOid: null,
      offset: 0,
    });
  });
});
