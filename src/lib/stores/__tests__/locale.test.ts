/**
 * Regression: switching to zh-CN used to trigger an infinite reload loop in
 * Tauri because Paraglide's cookie strategy is unreliable under the custom
 * protocol and `setLocale()` defaults to `reload: true`.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { get } from "svelte/store";

// jsdom's localStorage in this environment lacks removeItem/clear, so stub
// it before importing the locale module (which reads it at module load).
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

vi.mock("../../api/tauri", () => ({
  getLocale: vi.fn(async () => "en-US"),
  setLocaleConfig: vi.fn(async () => {}),
}));

import * as api from "../../api/tauri";
import { getLocale } from "$lib/paraglide/runtime";
import * as m from "$lib/paraglide/messages";
import { changeLocale, currentLocale, initLocale } from "../locale";

const originalLocation = Object.getOwnPropertyDescriptor(window, "location");
let reloadMock = vi.fn();

beforeEach(() => {
  lsStore.clear();
  reloadMock = vi.fn();
  Object.defineProperty(window, "location", {
    configurable: true,
    value: { href: "http://localhost/", reload: reloadMock },
  });
  vi.mocked(api.getLocale).mockResolvedValue("en-US");
  vi.mocked(api.setLocaleConfig).mockResolvedValue(undefined);
});

afterEach(() => {
  if (originalLocation) {
    Object.defineProperty(window, "location", originalLocation);
  }
});

describe("locale store", () => {
  it("applies the saved locale without reloading when the mirror is in sync", async () => {
    localStorage.setItem("beardgit:locale", "zh-CN");
    vi.mocked(api.getLocale).mockResolvedValue("zh-CN");

    await initLocale();

    expect(reloadMock).not.toHaveBeenCalled();
    expect(getLocale()).toBe("zh-CN");
    expect(get(currentLocale)).toBe("zh-CN");
    expect(m.sidebar_changes()).toBe("更改");
  });

  it("reloads at most once when migrating a saved non-default locale", async () => {
    vi.mocked(api.getLocale).mockResolvedValue("zh-CN");

    await initLocale();
    expect(reloadMock).toHaveBeenCalledTimes(1);
    expect(localStorage.getItem("beardgit:locale")).toBe("zh-CN");

    // Next boot: mirror matches, no reload.
    reloadMock.mockClear();
    await initLocale();
    expect(reloadMock).not.toHaveBeenCalled();
  });

  it("persists the new locale synchronously before reloading", async () => {
    await changeLocale("zh-CN");

    expect(api.setLocaleConfig).toHaveBeenCalledWith("zh-CN");
    expect(localStorage.getItem("beardgit:locale")).toBe("zh-CN");
    expect(getLocale()).toBe("zh-CN");
    expect(reloadMock).toHaveBeenCalledTimes(1);
  });
});
