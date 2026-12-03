/**
 * The character-level diff flag defaults to ON and round-trips through
 * the persisted AppConfig. A failed write must revert the store so the
 * toggle never claims a setting that wasn't saved.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { get } from "svelte/store";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

import { diffCharLevel, loadDiffCharLevel, updateDiffCharLevel } from "../diffSettings";

beforeEach(() => {
  mocks.invoke.mockReset();
  diffCharLevel.set(true);
});

describe("diffCharLevel", () => {
  it("defaults to on", () => {
    expect(get(diffCharLevel)).toBe(true);
  });

  it("hydrates the persisted value", async () => {
    mocks.invoke.mockResolvedValue(false);
    await loadDiffCharLevel();
    expect(mocks.invoke).toHaveBeenCalledWith("get_diff_char_level");
    expect(get(diffCharLevel)).toBe(false);
  });

  it("persists a new value and updates the store", async () => {
    mocks.invoke.mockResolvedValue(undefined);
    await updateDiffCharLevel(false);
    expect(mocks.invoke).toHaveBeenCalledWith("set_diff_char_level", {
      enabled: false,
    });
    expect(get(diffCharLevel)).toBe(false);
  });

  it("reverts the store when persistence fails", async () => {
    mocks.invoke.mockRejectedValue(new Error("IPC unavailable"));
    await expect(updateDiffCharLevel(false)).rejects.toThrow("IPC unavailable");
    expect(get(diffCharLevel)).toBe(true);
  });
});
