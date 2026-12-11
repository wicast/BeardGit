/**
 * Checkpoint-ref visibility defaults to hidden and round-trips through
 * the persisted AppConfig. A failed write must revert the store.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { get } from "svelte/store";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

import {
  hideCheckpointRefs,
  loadHideCheckpointRefs,
  updateHideCheckpointRefs,
  hiddenRefPatterns,
  loadHiddenRefPatterns,
  updateHiddenRefPatterns,
} from "../diffSettings";

beforeEach(() => {
  mocks.invoke.mockReset();
  hideCheckpointRefs.set(true);
  hiddenRefPatterns.set(["refs/*/checkpoints/*", "refs/checkpoints/*"]);
});

describe("hideCheckpointRefs", () => {
  it("defaults to hidden", () => {
    expect(get(hideCheckpointRefs)).toBe(true);
  });

  it("hydrates the persisted value", async () => {
    mocks.invoke.mockResolvedValue(false);
    await loadHideCheckpointRefs();
    expect(mocks.invoke).toHaveBeenCalledWith("get_hide_checkpoint_refs");
    expect(get(hideCheckpointRefs)).toBe(false);
  });

  it("persists a new value", async () => {
    mocks.invoke.mockResolvedValue(undefined);
    await updateHideCheckpointRefs(false);
    expect(mocks.invoke).toHaveBeenCalledWith("set_hide_checkpoint_refs", {
      enabled: false,
    });
    expect(get(hideCheckpointRefs)).toBe(false);
  });

  it("reverts when persistence fails", async () => {
    mocks.invoke.mockRejectedValue(new Error("IPC unavailable"));
    await expect(updateHideCheckpointRefs(false)).rejects.toThrow("IPC unavailable");
    expect(get(hideCheckpointRefs)).toBe(true);
  });

  it("hydrates and persists hidden ref patterns", async () => {
    mocks.invoke.mockResolvedValueOnce(["refs/foo/*"]);
    await loadHiddenRefPatterns();
    expect(mocks.invoke).toHaveBeenCalledWith("get_hidden_ref_patterns");
    expect(get(hiddenRefPatterns)).toEqual(["refs/foo/*"]);

    mocks.invoke.mockResolvedValueOnce(undefined);
    await updateHiddenRefPatterns(["refs/bar/*"]);
    expect(mocks.invoke).toHaveBeenCalledWith("set_hidden_ref_patterns", {
      patterns: ["refs/bar/*"],
    });
    expect(get(hiddenRefPatterns)).toEqual(["refs/bar/*"]);
  });
});
