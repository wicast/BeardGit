import { writable } from "svelte/store";
import * as api from "../api/tauri";
import {
  setLocale as setParaglideLocale,
  getLocale as getParaglideLocale,
  overwriteGetLocale,
  locales,
  baseLocale,
} from "$lib/paraglide/runtime";

type Locale = (typeof locales)[number];

/**
 * Synchronous mirror of the persisted locale.
 *
 * Paraglide's default cookie strategy is unreliable under Tauri's custom
 * protocol (`tauri://localhost`): writing `document.cookie` can silently
 * fail, so `setLocale()` — which defaults to `reload: true` — ends up
 * reloading on every startup when the backend locale differs from the
 * cookie, producing an infinite reload loop. Reading our own localStorage
 * mirror at module evaluation time makes the very first render use the
 * saved language with no reload at all.
 */
const STORAGE_KEY = "beardgit:locale";

function readStoredLocale(): Locale | null {
  if (typeof localStorage === "undefined") return null;
  try {
    const value = localStorage.getItem(STORAGE_KEY);
    return value && (locales as readonly string[]).includes(value)
      ? (value as Locale)
      : null;
  } catch {
    return null;
  }
}

const originalGetLocale = getParaglideLocale;
overwriteGetLocale(() => readStoredLocale() ?? originalGetLocale());

export const currentLocale = writable<string>(readStoredLocale() ?? baseLocale);

/** Load persisted locale from backend and apply it without reloading. */
export async function initLocale() {
  try {
    const saved = await api.getLocale();
    if ((locales as readonly string[]).includes(saved)) {
      const previous = readStoredLocale();
      let stored = false;
      if (typeof localStorage !== "undefined") {
        try {
          localStorage.setItem(STORAGE_KEY, saved);
          stored = localStorage.getItem(STORAGE_KEY) === saved;
        } catch {
          // Storage disabled — in-memory locale still applies.
        }
      }
      setParaglideLocale(saved as Locale, { reload: false });
      currentLocale.set(saved);
      // First boot after upgrading to a non-default locale: the backend has
      // a saved locale but the mirror doesn't yet. One reload paints the
      // whole app in that language; on the next boot `previous === saved`
      // so no further reload happens. Guard on `stored` so an environment
      // without working localStorage can never loop.
      if (stored && previous !== saved && saved !== baseLocale) {
        window.location.reload();
      }
    }
  } catch {
    // Default to baseLocale on error
  }
}

/** Change locale: persist to backend, then reload the app to apply everywhere. */
export async function changeLocale(locale: string) {
  await api.setLocaleConfig(locale);
  if (typeof localStorage !== "undefined") {
    try {
      localStorage.setItem(STORAGE_KEY, locale);
    } catch {
      // Storage disabled — the backend config still holds the choice.
    }
  }
  window.location.reload();
}
