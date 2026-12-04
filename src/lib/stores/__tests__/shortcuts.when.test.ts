/**
 * A context-bound shortcut must stand down before claiming the key.
 * The listener runs in capture and calls preventDefault/stopPropagation,
 * which is why a globally-registered Mod+F used to kill Cmd+F inside
 * CodeMirror even though no search bar existed in that view.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  initShortcutListener,
  registerShortcuts,
  unregisterShortcuts,
} from "$lib/stores/shortcuts";

function pressModF(): KeyboardEvent {
  const event = new KeyboardEvent("keydown", {
    key: "f",
    ctrlKey: true,
    bubbles: true,
    cancelable: true,
  });
  window.dispatchEvent(event);
  return event;
}

describe("shortcut context guard", () => {
  let cleanup: () => void = () => {};
  const action = vi.fn();
  let enabled = false;

  beforeEach(() => {
    action.mockClear();
    enabled = false;
    cleanup = initShortcutListener();
    registerShortcuts([
      {
        id: "test.contextModF",
        keys: { mod: true, key: "f" },
        label: "Context find",
        category: "Test",
        when: () => enabled,
        action,
      },
    ]);
  });

  afterEach(() => {
    unregisterShortcuts(["test.contextModF"]);
    cleanup();
  });

  it("does not claim the key when the guard is false", () => {
    const event = pressModF();
    expect(action).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(false);
  });

  it("claims the key when the guard is true", () => {
    enabled = true;
    const event = pressModF();
    expect(action).toHaveBeenCalledTimes(1);
    expect(event.defaultPrevented).toBe(true);
  });
});
