/**
 * Shared CodeMirror search support.
 *
 * `search()` registers the search state, panel, highlighter and base
 * theme; `searchKeymap` binds Mod-f / Mod-Shift-f / Enter / Escape both
 * in the editor and in the panel. Keeping the pair in one extension
 * means every CodeMirror surface gets the same behaviour — an editor
 * that only includes `searchKeymap` still works (openSearchPanel lazily
 * installs the state), but the highlighter and panel styling arrive
 * late, so we include both up front.
 *
 * Note this is an editor-level facility: read-only diff panes get it
 * too. Hand-rolled renderers (the staging hunk list) and plain
 * `<textarea>` fields are outside CodeMirror and don't use it.
 */

import type { Extension } from "@codemirror/state";
import {
  gotoLine,
  openSearchPanel,
  search,
  searchKeymap,
  findNext,
  findPrevious,
  selectNextOccurrence,
  selectSelectionMatches,
} from "@codemirror/search";
import { keymap } from "@codemirror/view";

/**
 * `@codemirror/view` resolves `Mod` from `navigator.platform` when its
 * module loads. A webview that reports an unexpected platform silently
 * turns every `Mod-…` binding into `Ctrl-…`, so ⌘F would hit nothing.
 * Bind both modifiers explicitly in addition to `searchKeymap`, which
 * keeps F3/Escape and the rest, and makes find work either way.
 */
const platformSafeBindings = [
  ...searchKeymap,
  ...(["Meta", "Ctrl"] as const).flatMap((mod) => [
    { key: `${mod}-f`, run: openSearchPanel, scope: "editor search-panel" },
    {
      key: `${mod}-g`,
      run: findNext,
      shift: findPrevious,
      scope: "editor search-panel",
      preventDefault: true,
    },
    { key: `${mod}-Shift-l`, run: selectSelectionMatches },
    { key: `${mod}-Alt-g`, run: gotoLine },
    { key: `${mod}-d`, run: selectNextOccurrence, preventDefault: true },
  ]),
];

export const editorSearch: Extension = [search(), keymap.of(platformSafeBindings)];
