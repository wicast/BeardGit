/**
 * Every CodeMirror surface should get the same find behaviour from one
 * extension. The probe dispatches a real keydown at the editor's
 * content DOM — registering `searchKeymap` without `search()` would
 * still open a panel lazily, but asserting the panel exists catches a
 * missing keymap entirely.
 */
import { describe, it, expect } from "vitest";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { editorSearch } from "../search-support";

describe("editorSearch", () => {
  it("opens the CodeMirror search panel on Mod-f", () => {
    const parent = document.createElement("div");
    document.body.appendChild(parent);
    const view = new EditorView({
      state: EditorState.create({
        doc: "hello world",
        extensions: [editorSearch],
      }),
      parent,
    });

    view.focus();
    view.contentDOM.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "f",
        ctrlKey: true,
        bubbles: true,
        cancelable: true,
      }),
    );

    expect(parent.querySelectorAll(".cm-panel.cm-search")).toHaveLength(1);
    view.destroy();
    parent.remove();
  });

  it("opens on Meta-f too, independent of navigator.platform detection", () => {
    const parent = document.createElement("div");
    document.body.appendChild(parent);
    const view = new EditorView({
      state: EditorState.create({ doc: "hello world", extensions: [editorSearch] }),
      parent,
    });

    view.focus();
    view.contentDOM.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "f",
        metaKey: true,
        bubbles: true,
        cancelable: true,
      }),
    );

    expect(parent.querySelectorAll(".cm-panel.cm-search")).toHaveLength(1);
    view.destroy();
    parent.remove();
  });

  it("works in read-only views such as the diff panes", () => {
    const parent = document.createElement("div");
    document.body.appendChild(parent);
    const view = new EditorView({
      state: EditorState.create({
        doc: "hello world",
        extensions: [editorSearch, EditorState.readOnly.of(true), EditorView.editable.of(false)],
      }),
      parent,
    });

    view.focus();
    view.contentDOM.dispatchEvent(
      new KeyboardEvent("keydown", {
        key: "f",
        ctrlKey: true,
        bubbles: true,
        cancelable: true,
      }),
    );

    expect(parent.querySelectorAll(".cm-panel.cm-search")).toHaveLength(1);
    view.destroy();
    parent.remove();
  });
});
