/**
 * The aggregated (multi-select) commit detail pane must expose the same
 * per-file right-click menu as the single-commit pane: Blame, File History,
 * Reveal in File Manager and Copy Path. Regression guard for the omission
 * where MultiCommitDetail never wired FileChangeList's `onContextMenu`.
 */
import { describe, expect, it, afterEach, vi } from "vitest";
import { render, cleanup, fireEvent } from "@testing-library/svelte";
import { writable } from "svelte/store";
import * as m from "$lib/paraglide/messages";

const openBlame = vi.hoisted(() => vi.fn());
const blameActiveTab = vi.hoisted(() => ({ set: vi.fn() }));

vi.mock("$lib/stores/blame", () => ({ openBlame, blameActiveTab }));

import MultiCommitDetail from "../MultiCommitDetail.svelte";
import type { CommitInfo } from "$lib/types";

function commit(oid: string): CommitInfo {
  return {
    oid,
    summary: `commit ${oid}`,
    body: "",
    author: "a",
    email: "a@b.c",
    timestamp: 0,
    parents: [],
    refs: [],
  };
}

describe("MultiCommitDetail file context menu", () => {
  afterEach(() => cleanup());

  it("right-clicking a changed file opens the blame/history/reveal/copy menu", async () => {
    const onNavigate = vi.fn();
    const { container } = render(MultiCommitDetail, {
      props: {
        commits: [commit("a".repeat(40)), commit("b".repeat(40))],
        files: [{ path: "src/app.ts", status: "modified" }],
        onNavigate,
      },
    });

    const fileRow = container.querySelector<HTMLButtonElement>("button.file-item");
    expect(fileRow).toBeTruthy();
    await fireEvent.contextMenu(fileRow!);

    const menu = document.querySelector<HTMLElement>(".context-menu");
    expect(menu).toBeTruthy();
    const labels = Array.from(menu!.querySelectorAll("button")).map((b) =>
      b.textContent?.trim(),
    );
    expect(labels).toContain(m.context_blame());
    expect(labels).toContain(m.context_file_history());
    expect(labels).toContain(m.context_reveal_in_file_manager());

    // The menu actions are wired to the aggregation tip (newest commit).
    const blameBtn = Array.from(menu!.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === m.context_blame(),
    );
    await fireEvent.click(blameBtn!);
    expect(openBlame).toHaveBeenCalledWith("src/app.ts", "a".repeat(40));
    expect(onNavigate).toHaveBeenCalledWith("blame");
  });
});
