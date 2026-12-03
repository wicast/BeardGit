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
import { search, searchKeymap } from "@codemirror/search";
import { keymap } from "@codemirror/view";

export const editorSearch: Extension = [search(), keymap.of(searchKeymap)];
