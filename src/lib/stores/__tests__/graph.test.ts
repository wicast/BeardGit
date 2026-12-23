import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { get } from "svelte/store";

vi.mock("../../api/tauri", () => ({
  getGraphViewport: vi.fn(async (offset: number, limit: number) => ({
    nodes: [],
    total_count: 0,
    offset,
    limit,
  })),
  refreshGraphLayout: vi.fn(),
  // stubs for other imports the module pulls in
  getCommitDetail: vi.fn(),
  getCommitFiles: vi.fn(),
  getDiffBetweenCommits: vi.fn(),
  getCommitFileDiff: vi.fn(),
  getUserIdentities: vi.fn(),
  getCommitRow: vi.fn(),
  getFileAtCommit: vi.fn(),
  getFileAtCommitText: vi.fn(),
  getAggregatedDiff: vi.fn(),
}));

import {
  reloadGraph,
  graphOffset,
  viewport,
  reconcileViewport,
  refreshAndReloadGraph,
  selectedOids,
  selectionAnchor,
  multiCommits,
  aggregatedFiles,
  multiBaseOid,
  multiTipOid,
  aggregatePrecise,
  fileDiffPanel,
  toggleCommitSelection,
  selectCommit,
  selectCommitRange,
  clearCommitSelection,
  openAggregatedFileDiff,
  fetchDiffSides,
  applyGraphViewState,
  graphViewOptions,
} from "../graph";
import { __resetGraphViewState, saveGraphViewState } from "../graphViewState";
import { activeRepoPath, createRepoState, getRepoState } from "../repo-state";
import type { GraphViewport, LayoutNode, CommitInfo } from "$lib/types";
import {
  getGraphViewport,
  refreshGraphLayout,
  getCommitDetail,
  getCommitFiles,
  getDiffBetweenCommits,
  getFileAtCommit,
  getCommitRow,
  getAggregatedDiff,
} from "../../api/tauri";
import { toasts } from "../toast";

function makeNode(oid: string): LayoutNode {
  return {
    oid,
    lane: 0,
    row: 0,
    refs: [],
    summary: "",
    author: "",
    email: "",
    timestamp: 0,
    is_merge: false,
    is_root: false,
    segment_group: 0,
  };
}

function makeViewport(nodes: LayoutNode[], offset = 0): GraphViewport {
  return {
    nodes,
    lane_segments: [],
    merge_curves: [],
    total_count: nodes.length,
    offset,
    visible_lane_count: 0,
    total_lane_count: 0,
    head_lane: null,
    has_more: false,
  };
}

describe("reloadGraph", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("re-fetches the viewport at the current offset", async () => {
    graphOffset.set(300);
    await reloadGraph();
    expect(getGraphViewport).toHaveBeenCalledWith(
      300,
      expect.any(Number),
      expect.any(Object),
    );
  });

  it("defaults to offset 0 when none has been set", async () => {
    graphOffset.set(0);
    await reloadGraph();
    expect(getGraphViewport).toHaveBeenCalledWith(
      0,
      expect.any(Number),
      expect.any(Object),
    );
  });
});

describe("reconcileViewport", () => {
  beforeEach(() => {
    viewport.set(null);
    graphOffset.set(0);
  });

  it("silent replaces when top_oid matches (no offset change)", () => {
    viewport.set(makeViewport([makeNode("a"), makeNode("b")]));
    graphOffset.set(7);
    const fresh = makeViewport([makeNode("a"), makeNode("b"), makeNode("c")]);
    reconcileViewport(fresh);
    expect(get(viewport)).toBe(fresh);
    expect(get(graphOffset)).toBe(7);
  });

  it("preserves scroll anchor when new commits land above the old top", () => {
    viewport.set(makeViewport([makeNode("old-top"), makeNode("b")]));
    graphOffset.set(10);
    // Fresh data has two new commits above the old top
    const fresh = makeViewport([
      makeNode("new-1"),
      makeNode("new-2"),
      makeNode("old-top"),
      makeNode("b"),
    ]);
    reconcileViewport(fresh);
    expect(get(viewport)).toBe(fresh);
    // Old top is now at index 2 in the fresh window → bump by 2
    expect(get(graphOffset)).toBe(12);
  });

  it("snaps to the top when the old top_oid is not in the fresh window", () => {
    // The anchor fell outside the fresh window entirely (e.g. a pull
    // rewrote history above it). Keeping the stale offset would scroll
    // to an unrelated row, so reconcile snaps back to the newest commits.
    viewport.set(makeViewport([makeNode("gone")]));
    graphOffset.set(5);
    const fresh = makeViewport([makeNode("new-1"), makeNode("new-2")]);
    reconcileViewport(fresh);
    expect(get(viewport)).toBe(fresh);
    expect(get(graphOffset)).toBe(0);
  });

  it("atomic swaps when no cached viewport exists (cold start)", () => {
    viewport.set(null);
    graphOffset.set(0);
    const fresh = makeViewport([makeNode("first"), makeNode("second")]);
    reconcileViewport(fresh);
    expect(get(viewport)).toBe(fresh);
    expect(get(graphOffset)).toBe(0);
  });
});

describe("refreshAndReloadGraph", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    viewport.set(null);
    graphOffset.set(0);
  });

  it("rebuilds layout then reconciles via the reconciler", async () => {
    const fresh = makeViewport([makeNode("a")]);
    vi.mocked(getGraphViewport).mockResolvedValueOnce(fresh);
    await refreshAndReloadGraph();
    expect(refreshGraphLayout).toHaveBeenCalledTimes(1);
    expect(getGraphViewport).toHaveBeenCalledWith(
      0,
      expect.any(Number),
      expect.any(Object),
    );
    expect(get(viewport)).toBe(fresh);
  });

  it("still reconciles when refresh_graph_layout errors (best-effort)", async () => {
    vi.mocked(refreshGraphLayout).mockRejectedValueOnce(new Error("no repo"));
    const fresh = makeViewport([makeNode("x")]);
    vi.mocked(getGraphViewport).mockResolvedValueOnce(fresh);
    await refreshAndReloadGraph();
    expect(get(viewport)).toBe(fresh);
  });

  it("preserves the scroll anchor across a refresh that grows the head", async () => {
    viewport.set(makeViewport([makeNode("anchor"), makeNode("b")]));
    graphOffset.set(20);
    const fresh = makeViewport([
      makeNode("new"),
      makeNode("anchor"),
      makeNode("b"),
    ]);
    vi.mocked(getGraphViewport).mockResolvedValueOnce(fresh);
    await refreshAndReloadGraph();
    expect(get(graphOffset)).toBe(21);
    expect(get(viewport)).toBe(fresh);
  });
});

describe("multi-commit selection", () => {
  const detail = (oid: string, parents: string[]): CommitInfo => ({
    oid,
    summary: `summary-${oid}`,
    body: "",
    author: "author",
    email: "a@b.c",
    timestamp: 0,
    parents,
    refs: [],
  });

  beforeEach(() => {
    vi.clearAllMocks();
    clearCommitSelection();
    vi.mocked(getCommitDetail).mockImplementation(async (oid: string) =>
      detail(oid, oid === "c1" ? ["base"] : ["c1"]),
    );
    vi.mocked(getCommitFiles).mockResolvedValue([]);
    vi.mocked(getDiffBetweenCommits).mockResolvedValue([
      { path: "a.ts", status: "M" },
    ]);
    // Default: c2 is newer than c1 (matching the oid semantics below) and the
    // rows are adjacent, so the cheap net-diff path is used. Precise-path
    // tests override this.
    vi.mocked(getCommitRow).mockImplementation(async (oid: string) => {
      const idx = ["c2", "c1", "c3", "head", "root"].indexOf(oid);
      return idx === -1 ? null : idx;
    });
    toasts.set([]);
  });

  it("aggregates the net diff (base = oldest parent, tip = newest) for a Ctrl selection", async () => {
    toggleCommitSelection("c2");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["c2"]));
    toggleCommitSelection("c1");
    await vi.waitFor(() => expect(get(aggregatedFiles).length).toBe(1));

    expect(get(selectedOids)).toEqual(["c2", "c1"]);
    expect(get(multiTipOid)).toBe("c2");
    expect(get(multiBaseOid)).toBe("base");
    expect(get(multiCommits).map((c) => c.oid)).toEqual(["c2", "c1"]);
    expect(getDiffBetweenCommits).toHaveBeenCalledWith("base", "c2");
  });

  it("keeps a Ctrl selection in graph order even when clicked oldest-first", async () => {
    const nodes = [
      { oid: "c2", row: 0 },
      { oid: "c1", row: 1 },
    ];
    toggleCommitSelection("c1");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["c1"]));
    toggleCommitSelection("c2");
    await vi.waitFor(() => expect(get(aggregatedFiles).length).toBe(1));

    expect(get(selectedOids)).toEqual(["c2", "c1"]);
    expect(get(multiTipOid)).toBe("c2");
    expect(get(multiBaseOid)).toBe("base");
  });

  it("selects the contiguous range between anchor and target with Shift", async () => {
    // Make the three range rows adjacent and match the node order below.
    vi.mocked(getCommitRow).mockImplementation(async (oid: string) => {
      const idx = ["c1", "c2", "c3"].indexOf(oid);
      return idx === -1 ? null : idx;
    });
    toggleCommitSelection("c1");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["c1"]));

    selectCommitRange("c3", [
      { oid: "c1", row: 0 },
      { oid: "c2", row: 1 },
      { oid: "c3", row: 2 },
    ]);
    await vi.waitFor(() => expect(get(aggregatedFiles).length).toBe(1));

    expect(get(selectedOids)).toEqual(["c1", "c2", "c3"]);
    expect(get(selectionAnchor)).toBe("c1");
  });

  it("falls back to getCommitFiles when the oldest selected commit is a root", async () => {
    vi.mocked(getCommitDetail).mockImplementation(async (oid: string) =>
      detail(oid, oid === "root" ? [] : ["root"]),
    );
    vi.mocked(getCommitFiles).mockResolvedValue([{ path: "root.ts", status: "A" }]);
    vi.mocked(getDiffBetweenCommits).mockResolvedValue([
      { path: "next.ts", status: "M" },
    ]);

    toggleCommitSelection("head");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["head"]));
    toggleCommitSelection("root");
    await vi.waitFor(() => expect(get(aggregatedFiles).length).toBe(2));

    expect(get(multiBaseOid)).toBeNull();
    expect(get(aggregatedFiles).map((f) => f.path)).toEqual([
      "root.ts",
      "next.ts",
    ]);
    expect(getDiffBetweenCommits).toHaveBeenCalledWith("root", "head");
  });

  it("opens the aggregated file diff with base and tip contents", async () => {
    vi.mocked(getFileAtCommit).mockImplementation(async (oid: string) => ({
      kind: "text",
      data: oid === "base" ? "old" : "new",
    }));

    toggleCommitSelection("c2");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["c2"]));
    toggleCommitSelection("c1");
    await vi.waitFor(() => expect(get(multiBaseOid)).toBe("base"));

    await openAggregatedFileDiff("a.ts");
    expect(get(fileDiffPanel)).toEqual({
      oldContent: "old",
      newContent: "new",
      filename: "a.ts",
    });
    expect(getFileAtCommit).toHaveBeenCalledWith("base", "a.ts");
    expect(getFileAtCommit).toHaveBeenCalledWith("c2", "a.ts");
  });

  it("fetchDiffSides loads the old side from old_path for a rename", async () => {
    vi.mocked(getFileAtCommit).mockImplementation(async (oid: string, path: string) => ({
      kind: "text",
      data: `${oid}:${path}`,
    }));

    const panel = await fetchDiffSides("new-oid", "old-oid", "new.ts", "old.ts");
    expect(panel.oldContent).toBe("old-oid:old.ts");
    expect(panel.newContent).toBe("new-oid:new.ts");
    expect(getFileAtCommit).toHaveBeenCalledWith("old-oid", "old.ts");
    expect(getFileAtCommit).toHaveBeenCalledWith("new-oid", "new.ts");
  });

  it("uses the precise aggregate for a non-contiguous selection", async () => {
    // c2 and c1 are NOT adjacent (rows 0 and 2) → precise replay.
    vi.mocked(getCommitRow).mockImplementation(async (oid: string) =>
      oid === "c2" ? 0 : oid === "c1" ? 2 : null,
    );
    vi.mocked(getAggregatedDiff).mockResolvedValue({
      files: [{ path: "b.ts", status: "M" }],
      base_oid: "base",
      result_tree: "tree-oid",
      linear: true,
    });

    toggleCommitSelection("c2");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["c2"]));
    toggleCommitSelection("c1");
    await vi.waitFor(() => expect(get(aggregatePrecise)).toBe(true));

    expect(getAggregatedDiff).toHaveBeenCalledWith(["c2", "c1"]);
    expect(get(aggregatedFiles)).toEqual([{ path: "b.ts", status: "M" }]);
    expect(get(multiBaseOid)).toBe("base");
    expect(get(multiTipOid)).toBe("c2");
    // The precise path must not fall back to the two-endpoint net diff.
    expect(getDiffBetweenCommits).not.toHaveBeenCalled();
  });

  it("falls back to the net diff when the selection spans branches", async () => {
    vi.mocked(getCommitRow).mockImplementation(async (oid: string) =>
      oid === "c2" ? 0 : oid === "c1" ? 2 : null,
    );
    vi.mocked(getAggregatedDiff).mockResolvedValue({
      files: [],
      base_oid: "",
      result_tree: "",
      linear: false,
    });

    toggleCommitSelection("c2");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["c2"]));
    toggleCommitSelection("c1");
    await vi.waitFor(() => expect(get(aggregatedFiles).length).toBe(1));

    expect(get(aggregatePrecise)).toBe(false);
    expect(getDiffBetweenCommits).toHaveBeenCalledWith("base", "c2");
    expect(get(toasts).some((t) => t.type === "warning")).toBe(true);
  });

  it("falls back to the net diff above the precise-selection budget", async () => {
    // 201 commits (over the 200 cap) on non-adjacent rows → no replay.
    const oids = Array.from({ length: 201 }, (_, i) => `x${i}`);
    vi.mocked(getCommitDetail).mockImplementation(async (oid: string) => detail(oid, []));
    vi.mocked(getCommitRow).mockImplementation(async (oid: string) => oids.indexOf(oid) * 2);

    toggleCommitSelection("x0");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["x0"]));

    selectCommitRange(
      "x200",
      oids.map((oid, i) => ({ oid, row: i })),
    );
    await vi.waitFor(() => expect(get(aggregatedFiles).length).toBeGreaterThan(0));

    expect(getAggregatedDiff).not.toHaveBeenCalled();
    expect(get(aggregatePrecise)).toBe(false);
    expect(get(toasts).some((t) => t.type === "warning")).toBe(true);
  });

  it("supports Ctrl-selecting from the oldest commit upward", async () => {
    // Reverse of the common order: pick the oldest, then a newer one.
    const nodes = [
      { oid: "c3", row: 0 },
      { oid: "c2", row: 1 },
      { oid: "c1", row: 2 },
    ];
    vi.mocked(getCommitRow).mockImplementation(async (oid: string) => {
      const idx = nodes.findIndex((n) => n.oid === oid);
      return idx === -1 ? null : idx;
    });
    vi.mocked(getCommitDetail).mockImplementation(async (oid: string) =>
      detail(oid, oid === "c1" ? ["base"] : ["c1"]),
    );

    toggleCommitSelection("c1");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["c1"]));
    toggleCommitSelection("c3");
    await vi.waitFor(() => expect(get(aggregatedFiles).length).toBe(1));

    expect(get(selectedOids)).toEqual(["c3", "c1"]);
    expect(get(multiTipOid)).toBe("c3");
    expect(get(multiBaseOid)).toBe("base");
  });

  it("promotes a plain-clicked commit into the first Ctrl-click multi-selection", async () => {
    vi.mocked(getCommitRow).mockImplementation(async (oid: string) =>
      oid === "c3" ? 0 : oid === "c1" ? 1 : null,
    );
    vi.mocked(getCommitDetail).mockImplementation(async (oid: string) =>
      detail(oid, oid === "c1" ? ["base"] : ["c1"]),
    );

    // Plain click c3 first — it becomes the single-select focus only.
    await selectCommit("c3");
    expect(get(selectedOids)).toEqual([]);
    expect(get(multiTipOid)).toBeNull();

    // The first Ctrl-click must keep c3 and add c1.
    toggleCommitSelection("c1");
    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["c3", "c1"]));

    expect(get(multiTipOid)).toBe("c3");
    expect(get(multiBaseOid)).toBe("base");
    expect(get(aggregatedFiles).length).toBe(1);
  });

  it("keeps both commits when two Ctrl-clicks land before the first detail loads", async () => {
    const nodes = [
      { oid: "c3", row: 0 },
      { oid: "c2", row: 1 },
      { oid: "c1", row: 2 },
    ];
    vi.mocked(getCommitRow).mockImplementation(async (oid: string) => {
      const idx = nodes.findIndex((n) => n.oid === oid);
      return idx === -1 ? null : idx;
    });
    vi.mocked(getCommitDetail).mockImplementation(async (oid: string) =>
      detail(oid, oid === "c1" ? ["base"] : ["c1"]),
    );

    // No await between the clicks — reproduces rapid Ctrl-clicking.
    toggleCommitSelection("c1");
    toggleCommitSelection("c3");

    await vi.waitFor(() => expect(get(selectedOids)).toEqual(["c3", "c1"]));
  });
});

describe("persistent graph view state", () => {
  beforeEach(() => {
    __resetGraphViewState();
    graphViewOptions.set({});
  });

  afterEach(() => {
    activeRepoPath.set(null);
    __resetGraphViewState();
  });

  it("restores first-parent, branch scope, and offset for a project", () => {
    activeRepoPath.set("/repo/a");
    createRepoState("/repo/a");
    saveGraphViewState("/repo/a", {
      firstParent: true,
      branches: ["feature/x"],
      selectedOid: "abc",
      offset: 120,
    });

    const saved = applyGraphViewState("/repo/a", "main");
    expect(saved?.selectedOid).toBe("abc");
    expect(get(graphViewOptions)).toEqual({
      firstParent: true,
      branches: ["feature/x"],
    });
    expect(get(getRepoState("/repo/a")!.graph.graphOffset)).toBe(120);
  });

  it("defaults to the HEAD branch for a project with no saved state", () => {
    applyGraphViewState("/repo/b", "main");
    expect(get(graphViewOptions)).toEqual({ branches: ["main"] });
  });
});
