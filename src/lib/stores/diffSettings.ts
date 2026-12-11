/**
 * Diff-display settings store.
 *
 * Wraps the persisted `AppConfig` diff flags in Svelte writables so any
 * open diff view re-renders immediately when the user flips a toggle in
 * Settings → General. Each setting round-trips through Tauri commands
 * so the value is preserved across app restarts.
 *
 * Defaults mirror the backend defaults so the very first paint on a
 * cold start — before the `load…` calls return — matches what a fresh
 * install will see.
 */

import { writable, get } from "svelte/store";

import {
  getDiffShowWhitespace as apiGetShowWhitespace,
  setDiffShowWhitespace as apiSetShowWhitespace,
  getDiffLineWrapping as apiGetLineWrapping,
  setDiffLineWrapping as apiSetLineWrapping,
  getDiffCharLevel as apiGetCharLevel,
  setDiffCharLevel as apiSetCharLevel,
  getHideCheckpointRefs as apiGetHideCheckpointRefs,
  setHideCheckpointRefs as apiSetHideCheckpointRefs,
  getHiddenRefPatterns as apiGetHiddenRefPatterns,
  setHiddenRefPatterns as apiSetHiddenRefPatterns,
} from "$lib/api/tauri";
import { reloadGraph } from "./graph";

/** Reactive flag consumed by `DiffEditor`. Default off. */
export const diffShowWhitespace = writable<boolean>(false);

/**
 * Reactive flag consumed by every diff view (commit, PR/MR, stash, tag,
 * and the staging panel in Changes). When ON, long lines soft-wrap so
 * the whole content stays visible. When OFF, lines render with
 * `white-space: pre` and the surrounding container exposes a horizontal
 * scrollbar. Default ON. Independent from the file-editor's own
 * `line_wrapping` preference.
 */
export const diffLineWrapping = writable<boolean>(true);

/**
 * Reactive flag consumed by every diff view. When ON, the exact changed
 * characters inside a line are highlighted (character-level diff); when
 * OFF only the whole line is marked. Default ON, mirroring the backend.
 */
export const diffCharLevel = writable<boolean>(true);

/**
 * Reactive flag for hiding Orca's per-turn checkpoint refs. Default ON —
 * they are tool bookkeeping, not branches or tags, and otherwise show up
 * as extra tips in the graph.
 */
export const hideCheckpointRefs = writable<boolean>(true);

/** Glob patterns for hidden refs; mirrors AppConfig::hidden_ref_patterns. */
export const hiddenRefPatterns = writable<string[]>([
  "refs/*/checkpoints/**",
  "refs/checkpoints/**",
]);

/**
 * Hydrate the store from the persisted config. Called once at app
 * startup from `+layout.svelte`. Failures are non-fatal — the default
 * (`false`) stays in place.
 */
export async function loadDiffShowWhitespace(): Promise<void> {
  try {
    const value = await apiGetShowWhitespace();
    diffShowWhitespace.set(value);
  } catch {
    // IPC unavailable (tests, dev) — keep the default.
  }
}

/**
 * Persist a new value, then update the store on success. Reverts the
 * store on failure so the UI stays in sync with what's actually on
 * disk.
 */
export async function updateDiffShowWhitespace(value: boolean): Promise<void> {
  const previous = get(diffShowWhitespace);
  diffShowWhitespace.set(value);
  try {
    await apiSetShowWhitespace(value);
  } catch (err) {
    diffShowWhitespace.set(previous);
    throw err;
  }
}

/**
 * Hydrate the diff-line-wrapping store from the persisted config.
 * Called once at app startup. Failures are non-fatal — the default
 * (`true`) stays in place.
 */
export async function loadDiffLineWrapping(): Promise<void> {
  try {
    const value = await apiGetLineWrapping();
    diffLineWrapping.set(value);
  } catch {
    // IPC unavailable (tests, dev) — keep the default.
  }
}

/**
 * Persist a new line-wrapping value, then update the store on success.
 * Reverts on failure to stay in sync with disk.
 */
export async function updateDiffLineWrapping(value: boolean): Promise<void> {
  const previous = get(diffLineWrapping);
  diffLineWrapping.set(value);
  try {
    await apiSetLineWrapping(value);
  } catch (err) {
    diffLineWrapping.set(previous);
    throw err;
  }
}

/**
 * Hydrate the character-level diff flag from the persisted config.
 * Called once at app startup. Failures are non-fatal — the default
 * (`true`) stays in place.
 */
export async function loadDiffCharLevel(): Promise<void> {
  try {
    const value = await apiGetCharLevel();
    diffCharLevel.set(value);
  } catch {
    // IPC unavailable (tests, dev) — keep the default.
  }
}

/** Persist a character-level diff value, reverting on IPC failure. */
export async function updateDiffCharLevel(value: boolean): Promise<void> {
  const previous = get(diffCharLevel);
  diffCharLevel.set(value);
  try {
    await apiSetCharLevel(value);
  } catch (err) {
    diffCharLevel.set(previous);
    throw err;
  }
}

/** Hydrate checkpoint-ref visibility from the persisted config. */
export async function loadHideCheckpointRefs(): Promise<void> {
  try {
    const value = await apiGetHideCheckpointRefs();
    hideCheckpointRefs.set(value);
  } catch {
    // IPC unavailable (tests, dev) — keep the default.
  }
}

/** Persist checkpoint-ref visibility, reverting on IPC failure. */
export async function updateHideCheckpointRefs(value: boolean): Promise<void> {
  const previous = get(hideCheckpointRefs);
  hideCheckpointRefs.set(value);
  try {
    await apiSetHideCheckpointRefs(value);
    // The backend flips its global ref filter; re-fetch the viewport so
    // the graph rebuilds instead of showing the pre-toggle layout.
    await reloadGraph().catch(() => {});
  } catch (err) {
    hideCheckpointRefs.set(previous);
    throw err;
  }
}

/** Hydrate ref-hiding patterns from the persisted config. */
export async function loadHiddenRefPatterns(): Promise<void> {
  try {
    const value = await apiGetHiddenRefPatterns();
    hiddenRefPatterns.set(value);
  } catch {
    // IPC unavailable (tests, dev) — keep the defaults.
  }
}

/** Persist ref-hiding patterns, reverting on IPC failure. */
export async function updateHiddenRefPatterns(value: string[]): Promise<void> {
  const previous = get(hiddenRefPatterns);
  hiddenRefPatterns.set(value);
  try {
    await apiSetHiddenRefPatterns(value);
    await reloadGraph().catch(() => {});
  } catch (err) {
    hiddenRefPatterns.set(previous);
    throw err;
  }
}
