/**
 * Persistent per-project Graph view state.
 *
 * The graph's viewport slice is already disk-backed via `ProjectSnapshot`
 * (`graph_viewport_cache`), but view options (first-parent, branch scope),
 * scroll offset, and the selected commit were either session-only or lived
 * in RAM-only `viewMemory`. This module mirrors them to localStorage keyed
 * by project path so switching projects — or closing and reopening BeardGit
 * — lands back on the exact graph view the user left.
 */

const STORAGE_KEY = "beardgit:graph-view-state:v1";

export interface GraphViewState {
  firstParent: boolean;
  branches: string[];
  selectedOid: string | null;
  offset: number;
}

type StateMap = Record<string, GraphViewState>;

let cache: StateMap | null = null;

function readAll(): StateMap {
  if (cache) return cache;
  let loaded: StateMap = {};
  if (typeof localStorage !== "undefined") {
    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      const parsed = raw ? JSON.parse(raw) : {};
      if (parsed && typeof parsed === "object") loaded = parsed;
    } catch {
      // Corrupt or unavailable storage — start fresh.
    }
  }
  cache = loaded;
  return loaded;
}

function writeAll(map: StateMap): void {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(map));
  } catch {
    // Quota exceeded or storage disabled — in-memory state still works.
  }
}

/** Read one project's saved graph view state, or `null` if never saved. */
export function getGraphViewState(path: string | null): GraphViewState | null {
  if (!path) return null;
  return readAll()[path] ?? null;
}

/** Merge `patch` into `path`'s saved graph state and persist immediately. */
export function saveGraphViewState(
  path: string | null,
  patch: Partial<GraphViewState>,
): void {
  if (!path) return;
  const all = readAll();
  const previous: GraphViewState = all[path] ?? {
    firstParent: false,
    branches: [],
    selectedOid: null,
    offset: 0,
  };
  all[path] = { ...previous, ...patch };
  writeAll(all);
}

/** Test helper — drop all persisted graph view state. */
export function __resetGraphViewState(clearStorage = true): void {
  cache = null;
  if (clearStorage && typeof localStorage !== "undefined") {
    try {
      localStorage.removeItem(STORAGE_KEY);
    } catch {
      // Storage disabled — nothing to clear.
    }
  }
}
