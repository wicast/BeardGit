<script lang="ts">
  import { onMount } from "svelte";
  import { debounce } from "../../utils/debounce";
  import ContextMenu from "../common/ContextMenu.svelte";
  import ConfirmDialog from "../common/ConfirmDialog.svelte";
  import EmptyState from "../common/EmptyState.svelte";
  import List from "../common/List.svelte";
  import BranchTreeNode from "./BranchTreeNode.svelte";
  import RenameBranchDialog from "./RenameBranchDialog.svelte";
  import BranchCleanupDialog from "./BranchCleanupDialog.svelte";
  import { IconButton, Skeleton } from "$lib/components/ui";
  import * as m from "$lib/paraglide/messages";
  import type { MenuItem } from "../common/ContextMenu.svelte";
  import type { BranchTreeNode as TreeNode } from "./branch-tree";
  import type { InitialSource } from "./suggest-local-name";
  import { parseRemoteBranch } from "./parse-remote-branch";
  import {
    branches,
    branchesLoading,
    selectedBranchName,
    localBranches,
    remoteBranches,
    selectBranch,
    refreshBranches,
    doCheckout,
    doDeleteBranch,
    doMergeBranch,
  } from "../../stores/branches";
  import { remotes, refreshRemotes } from "../../stores/remotes";
  import { openCreateBranchDialog } from "../../stores/createBranchDialog";
  import { openCompare } from "../../stores/compare";
  import {
    fetchBranch,
    rebaseBranch,
    pullRemote,
    pushRemote,
    deleteRemoteBranch,
    resetToCommit,
  } from "../../api/tauri";
  import { runMutation } from "../../api/runMutation";
  import { remembered, rememberedPersisted, scoped } from "../../stores/viewMemory";
  import type { BranchInfo } from "../../types";

  /**
   * Build a folder-tree from a flat branch list.
   * Branches with "/" in their name are nested under folder nodes.
   */
  function buildTree(branchList: BranchInfo[], headOid: string | null): TreeNode[] {
    const root: TreeNode[] = [];
    const childMaps = new WeakMap<TreeNode[], Map<string, TreeNode>>();

    function getMap(children: TreeNode[]): Map<string, TreeNode> {
      let map = childMaps.get(children);
      if (!map) {
        map = new Map();
        childMaps.set(children, map);
      }
      return map;
    }

    for (const branch of branchList) {
      const parts = branch.name.split("/");
      let current = root;

      for (let i = 0; i < parts.length; i++) {
        const part = parts[i];
        const isLeaf = i === parts.length - 1;
        const key = `${part}:${isLeaf ? "leaf" : "folder"}`;
        const map = getMap(current);

        let existing = map.get(key);
        if (!existing) {
          existing = {
            name: part,
            fullPath: isLeaf ? branch.name : parts.slice(0, i + 1).join("/"),
            isFolder: !isLeaf,
            isHead: isLeaf && branch.is_head,
            // A different local branch sitting on the exact same commit as
            // HEAD gets a distinct "same commit" marker, not the current-
            // branch marker. `is_head` itself is already unique (the backend
            // matches HEAD's branch name), so this can never flag the current
            // branch — only look-alikes sharing its tip.
            atHead:
              isLeaf && !branch.is_head && headOid !== null && branch.oid === headOid,
            isRemote: branch.is_remote,
            oid: isLeaf ? branch.oid : "",
            ahead: isLeaf ? branch.ahead : 0,
            behind: isLeaf ? branch.behind : 0,
            upstreamGone: isLeaf ? branch.upstream_gone : false,
            children: [],
          };
          current.push(existing);
          map.set(key, existing);
        }
        if (!isLeaf) {
          current = existing.children;
        }
      }
    }
    return root;
  }

  // Survives a section switch; the applied value is seeded from it so a
  // remount filters immediately instead of waiting for a keystroke.
  const filterInput = remembered(scoped("branches.filter"), "");
  let filterValue = $state($filterInput);

  const applyFilter = debounce((value: string) => {
    filterValue = value;
  }, 150);

  function onFilterInput(value: string) {
    $filterInput = value;
    applyFilter(value);
  }

  // Hoist the lowercased filter once per keystroke so the per-branch
  // `.includes()` doesn't re-lowercase the needle for every haystack
  // entry — at 5k branches that's a measurable win over the debounce
  // window and lets `$derived` short-circuit quickly when the filter
  // is empty (returns the same array reference, so downstream
  // `buildTree` derivations don't re-run on no-op updates).
  let filteredLocal = $derived.by(() => {
    if (!filterValue) return $localBranches;
    const needle = filterValue.toLowerCase();
    return $localBranches.filter((b) => b.name.toLowerCase().includes(needle));
  });

  let filteredRemote = $derived.by(() => {
    if (!filterValue) return $remoteBranches;
    const needle = filterValue.toLowerCase();
    return $remoteBranches.filter((b) => b.name.toLowerCase().includes(needle));
  });

  // Tip OID of the actually checked-out branch. `is_head` is unique after
  // the backend fix, so exactly one local branch contributes here (none in a
  // detached HEAD). Used to visually distinguish "current branch" from other
  // branches that merely point at the same commit.
  let headOid = $derived(
    $branches.find((b) => b.is_head && !b.is_remote)?.oid ?? null,
  );

  let localTree = $derived(buildTree(filteredLocal, headOid));
  let remoteTree = $derived(buildTree(filteredRemote, headOid));

  const localCollapsed = rememberedPersisted(scoped("branches.localCollapsed"), false);
  const remoteCollapsed = rememberedPersisted(scoped("branches.remoteCollapsed"), false);

  // Context menu state
  let menuVisible = $state(false);
  let menuX = $state(0);
  let menuY = $state(0);
  let contextBranch = $state("");
  let contextOid = $state("");
  let contextIsRemote = $state(false);
  let contextIsHead = $state(false);
  let confirmDelete = $state<string | null>(null);
  let forceDelete = $state(false);
  let confirmRebase = $state<string | null>(null);
  let confirmForcePush = $state<{ remote: string; branch: string } | null>(null);
  /**
   * Pending "reset current branch to a remote tip" confirmation. `ref` is the
   * `<remote>/<branch>` label shown in the dialog, `oid` is the remote-tracking
   * ref's tip that HEAD gets moved to, and `mode` is the git reset mode.
   */
  let confirmReset = $state<{
    ref: string;
    oid: string;
    mode: "soft" | "mixed" | "hard";
  } | null>(null);
  /**
   * Remote-branch deletion confirmation. The two fields hold the parsed
   * `<remote>/<branch>` split so the modal can show a clear "delete X
   * on Y" message and the IPC call passes the right pieces. `null`
   * means the dialog is closed.
   */
  let confirmDeleteRemote = $state<{
    remote: string;
    branch: string;
    fullPath: string;
  } | null>(null);

  // Rename dialog state — mounted locally so it has access to branch context
  let renameDialogOpen = $state(false);
  let renameTarget = $state("");

  // Bulk branch-cleanup dialog (spec 11).
  let cleanupDialogOpen = $state(false);

  function openRenameDialog(name: string) {
    renameTarget = name;
    renameDialogOpen = true;
  }

  /**
   * Trigger the remote branch deletion task. The task streams output
   * through the standard task drawer and the watcher picks up the
   * pruned `refs/remotes/<remote>/<branch>` to refresh the list.
   */
  async function doDeleteRemoteBranch(remote: string, branch: string) {
    try {
      await runMutation({
        kind: "remote_branch_delete",
        invoke: () => deleteRemoteBranch(remote, branch),
        successToast: () => `Deleted ${remote}/${branch}`,
        failureToastPrefix: "Remote branch delete failed",
        trackAsTask: true,
      });
    } catch {
      // runMutation already surfaced the toast.
    }
  }

  /**
   * Fetch `remote`'s tip for `branch` — `git fetch <remote> <branch>`
   * updates just that remote-tracking ref, leaving HEAD and the working
   * tree alone. This is the non-checked-out counterpart of {@link doPull}:
   * a pull always merges into HEAD, so a branch you are not on can only be
   * refreshed. Spawned as a background task; the watcher sees the moved
   * tracking ref and refreshes the list through the usual fan-out.
   */
  async function doFetch(remote: string, branch: string) {
    try {
      await runMutation({
        kind: "fetch",
        invoke: () => fetchBranch(remote, branch),
        successToast: () => `Fetched ${remote}/${branch}`,
        failureToastPrefix: "Fetch failed",
        trackAsTask: true,
      });
    } catch {
      // runMutation already surfaced the toast.
    }
  }

  /**
   * Push `branch` to `remote`. When `force` is true the operation is
   * guarded by `--force-with-lease` on the Rust side.
   */
  async function doPush(remote: string, branch: string, force: boolean) {
    try {
      await runMutation({
        kind: force ? "push_force" : "push",
        invoke: () => pushRemote(remote, branch, force),
        successToast: () => `Pushed ${remote}/${branch}`,
        failureToastPrefix: force ? "Force-push failed" : "Push failed",
        trackAsTask: true,
      });
    } catch {
      // runMutation already surfaced the toast.
    }
  }

  /**
   * Pull `remote/<branch>` into the currently checked-out branch
   * (`git pull` merges into HEAD). Spawned as a background task; the
   * watcher sees the moved HEAD ref and refreshes through the usual
   * `project-mutated` fan-out.
   */
  async function doPull(remote: string, branch: string) {
    try {
      await runMutation({
        kind: "pull",
        invoke: () => pullRemote(remote, branch),
        successToast: () => `Pulled ${remote}/${branch}`,
        failureToastPrefix: "Pull failed",
        trackAsTask: true,
      });
    } catch {
      // runMutation already surfaced the toast.
    }
  }

  /**
   * Build the "Push" context-menu item.
   * Single remote → fires directly. Multiple remotes → submenu.
   */
  function pushMenuItem(): MenuItem {
    const rs = $remotes;
    if (rs.length === 1) {
      const r = rs[0].name;
      return { label: `Push → ${r}`, action: () => doPush(r, contextBranch, false) };
    }
    return {
      label: "Push",
      children: rs.map((r) => ({
        label: r.name,
        action: () => doPush(r.name, contextBranch, false),
      })),
    };
  }

  /**
   * Build the "Pull" context-menu item. Only offered on the current
   * branch — `git pull <remote> <branch>` merges into HEAD, so running
   * it against a non-checked-out branch would land its changes on the
   * checked-out one instead. Single remote → fires directly. Multiple
   * remotes → submenu, mirroring Push.
   */
  function pullMenuItem(): MenuItem {
    const rs = $remotes;
    if (rs.length === 1) {
      const r = rs[0].name;
      return { label: `Pull from ${r}`, action: () => doPull(r, contextBranch) };
    }
    return {
      label: "Pull",
      children: rs.map((r) => ({
        label: r.name,
        action: () => doPull(r.name, contextBranch),
      })),
    };
  }

  /**
   * Build the "Fetch" context-menu item for a local branch that is *not*
   * checked out — the read-only half of {@link pullMenuItem}. Single remote
   * → fires directly. Multiple remotes → submenu, mirroring Push/Pull.
   */
  function fetchMenuItem(): MenuItem {
    const rs = $remotes;
    if (rs.length === 1) {
      const r = rs[0].name;
      return { label: `Fetch from ${r}`, action: () => doFetch(r, contextBranch) };
    }
    return {
      label: "Fetch",
      children: rs.map((r) => ({
        label: r.name,
        action: () => doFetch(r.name, contextBranch),
      })),
    };
  }

  /**
   * Build the "Push (force-with-lease)" context-menu item.
   * Always a submenu so force-push never happens on a single click.
   * Marked danger (red) so it is visually distinct from plain Push.
   */
  function forcePushMenuItem(): MenuItem {
    return {
      label: m.branch_force_push(),
      tone: "danger",
      children: $remotes.map((r) => ({
        label: r.name,
        tone: "danger",
        action: () => {
          confirmForcePush = { remote: r.name, branch: contextBranch };
        },
      })),
    };
  }

  /**
   * Build the "Reset to here" submenu for a remote-tracking branch. Each
   * mode moves the *currently checked-out* branch to the remote tip
   * (`contextOid`) — the read-only counterpart of a force-push: after
   * fetching a rewritten remote ref, reset local HEAD onto it with the
   * desired worktree/index treatment. Mirrors the graph's reset menu.
   */
  function resetMenuItem(): MenuItem {
    const ref = contextBranch;
    const oid = contextOid;
    const modes = [
      { mode: "soft", label: m.graph_reset_soft() },
      { mode: "mixed", label: m.graph_reset_mixed() },
      { mode: "hard", label: m.graph_reset_hard() },
    ] as const;
    return {
      label: m.graph_reset_to(),
      children: modes.map(({ mode, label }) => ({
        label,
        tone: mode === "hard" ? ("danger" as const) : ("default" as const),
        action: () => {
          confirmReset = { ref, oid, mode };
        },
      })),
    };
  }

  let menuItems: MenuItem[] = $derived.by(() => {
    const items: MenuItem[] = [];
    const parsedRemote = contextIsRemote ? parseRemoteBranch(contextBranch) : null;
    if (!contextIsRemote) {
      items.push({ label: "Checkout", action: () => doCheckout(contextBranch) });
    }
    items.push({
      label: "New branch from here",
      action: () =>
        openCreateBranchDialog({ kind: "ref", name: contextBranch, oid: contextOid }),
    });
    if (!contextIsRemote) {
      items.push({ label: "Rename", action: () => openRenameDialog(contextBranch) });
    }
    if (parsedRemote) {
      items.push({
        // Refresh `refs/remotes/<remote>/<branch>` on its own — no merge,
        // so the row's OID updates without touching HEAD.
        label: `Fetch from ${parsedRemote.remote}`,
        action: () => doFetch(parsedRemote.remote, parsedRemote.branch),
      });
      items.push({
        // `git pull <remote> <branch>` fetches the remote tip first, so
        // this is the fresh-ref counterpart of "Merge into current".
        label: "Pull into current branch",
        action: () => doPull(parsedRemote.remote, parsedRemote.branch),
      });
    }
    items.push({ label: "Merge into current", action: () => doMergeBranch(contextBranch) });
    items.push({
      // `git merge --no-ff --no-edit`: always records a merge commit, even
      // when a fast-forward would be possible.
      label: "Merge into current (--no-ff)",
      action: () => doMergeBranch(contextBranch, true),
    });
    items.push({
      // Base = current branch (HEAD); compare = this branch → "what this
      // branch adds over the current one" (the pre-PR review motion).
      label: m.compare_with_current_branch(),
      action: () => openCompare("HEAD", contextBranch),
    });
    items.push({
      label: m.branch_rebase_onto(),
      action: () => {
        confirmRebase = contextBranch;
      },
    });
    if (!contextIsRemote) {
      items.push({
        label: "Delete",
        action: () => {
          forceDelete = false;
          confirmDelete = contextBranch;
        },
      });
    }
    if (contextIsRemote) {
      if (contextOid) {
        // Reset the current branch onto this remote tip — the companion to
        // "Fetch from origin" for adopting a force-pushed ref. Kept as a
        // submenu so a reset --hard never happens on a single click.
        items.push({ separator: true });
        items.push(resetMenuItem());
      }
      if (parsedRemote) {
        items.push({ separator: true });
        items.push({
          label: "Delete on remote",
          action: () => {
            confirmDeleteRemote = { ...parsedRemote, fullPath: contextBranch };
          },
        });
      }
    }
    if (!contextIsRemote && $remotes.length > 0) {
      items.push({ separator: true });
      // HEAD gets Pull (fetch + merge into the checked-out branch) *and*
      // Fetch (refresh its upstream ref without merging) — the latter is
      // how you preview a force-pushed tip before deciding to reset onto it.
      // A non-HEAD local branch only gets Fetch, since a pull from there
      // would merge into HEAD instead.
      if (contextIsHead) {
        items.push(pullMenuItem());
      }
      items.push(fetchMenuItem());
      items.push(pushMenuItem());
      items.push(forcePushMenuItem());
    }
    return items;
  });

  function handleContextMenu(e: MouseEvent, node: TreeNode) {
    if (node.isFolder) return;
    e.preventDefault();
    contextBranch = node.fullPath;
    contextOid = node.oid;
    contextIsRemote = node.isRemote;
    contextIsHead = node.isHead;
    menuX = e.clientX;
    menuY = e.clientY;
    menuVisible = true;
  }

  function handleRefresh() {
    $filterInput = "";
    filterValue = "";
    refreshBranches();
  }

  // Seed the remotes store on mount so the first right-click has data
  // without waiting for a project-mutated event.
  onMount(() => {
    void refreshRemotes();
  });

  // Required by List type signature but unused — trees are rendered via customContent.
  function getKey(_item: BranchInfo): string {
    return "";
  }
</script>

<div class="branch-list" data-testid="branch-list">
<List
  items={[] as BranchInfo[]}
  loading={$branchesLoading}
  title="BRANCHES"
  selectedKey={$selectedBranchName}
  {getKey}
  memoryKey={scoped("branches.list")}
>
  {#snippet headerActions()}
    <IconButton
      icon={"\uF067"}
      description={m.tooltip_new_branch()}
      testid="branch-new-btn"
      onclick={() => openCreateBranchDialog({ kind: "head" })}
    />
    <IconButton
      icon={"\uE20E"}
      description={m.branch_cleanup_tooltip()}
      testid="branch-cleanup-btn"
      onclick={() => (cleanupDialogOpen = true)}
    />
    <IconButton
      icon={"\uF021"}
      description={m.tooltip_refresh()}
      loading={$branchesLoading}
      onclick={handleRefresh}
    />
  {/snippet}

  {#snippet afterHeader()}
    <div class="filter-row">
      <input
        type="text"
        class="filter-input"
        placeholder="Filter branches…"
        value={$filterInput}
        oninput={(e) => onFilterInput(e.currentTarget.value)}
        data-testid="branch-filter"
      />
    </div>
  {/snippet}

  {#snippet customContent()}
    <!-- LOCAL section -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="section-header"
      role="button"
      tabindex="0"
      onclick={() => ($localCollapsed = !$localCollapsed)}
      onkeydown={(e) => {
        if (e.key === "Enter" || e.key === " ") $localCollapsed = !$localCollapsed;
      }}
    >
      <span class="section-chevron nf" class:collapsed={$localCollapsed}>{""}</span>
      <span class="section-label">LOCAL</span>
      <span class="section-count">{$localBranches.length}</span>
    </div>

    {#if !$localCollapsed}
      {#if $branchesLoading && $branches.length === 0}
        <Skeleton rows={6} />
      {:else if localTree.length === 0}
        <EmptyState title={m.branches_no_local()} />
      {:else}
        {#each localTree as node (node.fullPath)}
          <BranchTreeNode
            {node}
            depth={0}
            selected={$selectedBranchName}
            onSelect={selectBranch}
            onContext={handleContextMenu}
          />
        {/each}
      {/if}
    {/if}

    <!-- REMOTE section -->
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="section-header"
      role="button"
      tabindex="0"
      onclick={() => ($remoteCollapsed = !$remoteCollapsed)}
      onkeydown={(e) => {
        if (e.key === "Enter" || e.key === " ") $remoteCollapsed = !$remoteCollapsed;
      }}
    >
      <span class="section-chevron nf" class:collapsed={$remoteCollapsed}>{""}</span>
      <span class="section-label">REMOTE</span>
      <span class="section-count">{$remoteBranches.length}</span>
    </div>

    {#if !$remoteCollapsed}
      {#if remoteTree.length === 0}
        <EmptyState title={m.branches_no_remote()} />
      {:else}
        {#each remoteTree as node (node.fullPath)}
          <BranchTreeNode
            {node}
            depth={0}
            selected={$selectedBranchName}
            onSelect={selectBranch}
            onContext={handleContextMenu}
          />
        {/each}
      {/if}
    {/if}
  {/snippet}
</List>
</div>

<ContextMenu
  items={menuItems}
  x={menuX}
  y={menuY}
  visible={menuVisible}
  onClose={() => (menuVisible = false)}
/>

<RenameBranchDialog
  open={renameDialogOpen}
  currentName={renameTarget}
  onClose={() => (renameDialogOpen = false)}
/>

{#if cleanupDialogOpen}
  <BranchCleanupDialog onClose={() => (cleanupDialogOpen = false)} />
{/if}

{#if confirmDelete !== null}
  <ConfirmDialog
    title="Delete Branch"
    detail={confirmDelete}
    message={`Are you sure you want to delete branch "${confirmDelete}"? This action cannot be undone.`}
    confirmLabel={forceDelete ? "Force Delete" : "Delete"}
    destructive={true}
    checkboxLabel="Force delete (allow unmerged commits)"
    bind:checkboxChecked={forceDelete}
    onConfirm={async () => {
      const target = confirmDelete!;
      const force = forceDelete;
      // Close the dialog before the IPC fires so success/failure
      // toasts sit against the underlying list rather than on top.
      confirmDelete = null;
      try {
        await doDeleteBranch(target, force);
      } catch {
        // `runMutation` already surfaced a sticky failure toast.
      }
    }}
    onCancel={() => (confirmDelete = null)}
  />
{/if}

{#if confirmRebase !== null}
  <ConfirmDialog
    title={m.branch_rebase_onto()}
    detail={confirmRebase}
    message={m.branch_rebase_confirm({ branch: confirmRebase })}
    confirmLabel={m.branch_rebase_onto()}
    destructive={false}
    onConfirm={async () => {
      const target = confirmRebase!;
      try {
        await runMutation({
          kind: "rebase",
          invoke: () => rebaseBranch(target),
          successToast: () => `Rebased onto ${target}`,
          failureToastPrefix: "Rebase failed",
          trackAsTask: true,
        });
      } catch {
        // runMutation already surfaced the toast.
      }
      confirmRebase = null;
    }}
    onCancel={() => (confirmRebase = null)}
  />
{/if}

{#if confirmForcePush !== null}
  <ConfirmDialog
    title={m.branch_force_push()}
    detail={`${confirmForcePush.remote}/${confirmForcePush.branch}`}
    message={m.branch_force_push_confirm({
      branch: confirmForcePush.branch,
      remote: confirmForcePush.remote,
    })}
    confirmLabel={m.branch_force_push_confirm_label()}
    destructive={true}
    onConfirm={async () => {
      const { remote, branch } = confirmForcePush!;
      confirmForcePush = null;
      await doPush(remote, branch, true);
    }}
    onCancel={() => (confirmForcePush = null)}
  />
{/if}

{#if confirmReset !== null}
  {@const resetMode = confirmReset.mode}
  {@const resetLabel =
    resetMode === "soft"
      ? m.graph_reset_soft()
      : resetMode === "mixed"
        ? m.graph_reset_mixed()
        : m.graph_reset_hard()}
  <ConfirmDialog
    title={m.graph_reset_to()}
    detail={confirmReset.ref}
    message={resetMode === "soft"
      ? m.graph_reset_confirm_soft({ sha: confirmReset.ref })
      : resetMode === "mixed"
        ? m.graph_reset_confirm_mixed({ sha: confirmReset.ref })
        : m.graph_reset_confirm_hard({ sha: confirmReset.ref })}
    confirmLabel={resetLabel}
    destructive={resetMode === "hard"}
    onConfirm={async () => {
      const { ref, oid, mode } = confirmReset!;
      confirmReset = null;
      try {
        await runMutation({
          kind: `reset_${mode}`,
          invoke: () => resetToCommit(oid, mode),
          successToast: () => `Reset (${mode}) to ${ref}`,
          failureToastPrefix: "Reset failed",
          trackAsTask: true,
        });
      } catch {
        // runMutation already surfaced the toast.
      }
    }}
    onCancel={() => (confirmReset = null)}
  />
{/if}

{#if confirmDeleteRemote !== null}
  <ConfirmDialog
    title="Delete branch on remote"
    detail={confirmDeleteRemote.fullPath}
    message={`This will delete branch "${confirmDeleteRemote.branch}" on remote "${confirmDeleteRemote.remote}". The branch is removed for everyone using this remote and cannot be undone from BeardGit.`}
    confirmLabel="Delete on remote"
    destructive={true}
    onConfirm={async () => {
      const { remote, branch } = confirmDeleteRemote!;
      confirmDeleteRemote = null;
      await doDeleteRemoteBranch(remote, branch);
    }}
    onCancel={() => (confirmDeleteRemote = null)}
  />
{/if}

<style>
  .branch-list {
    display: flex;
    flex-direction: column;
    /* Parent (.split-sidebar) is a plain block with a definite height, so
     * flex:1 does nothing here — without an explicit height the wrapper
     * grows with its content and .split-sidebar clips the overflow. */
    height: 100%;
    min-height: 0;
    min-width: 0;
  }

  .filter-row {
    padding: 4px 8px;
    border-bottom: 1px solid var(--border);
  }

  .filter-input {
    width: 100%;
    padding: 4px 8px;
    font-size: var(--font-size-sm);
    background: var(--bg-primary);
    border: 1px solid var(--border-strong);
    border-radius: 4px;
    color: var(--text-primary);
    box-sizing: border-box;
  }

  .filter-input:focus {
    outline: none;
    border-color: var(--accent-primary);
  }

  .section-header {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 12px;
    cursor: pointer;
    user-select: none;
    background: var(--bg-secondary);
    border-bottom: 1px solid var(--border);
  }

  .section-header:hover {
    background: color-mix(in srgb, var(--text-primary) 4%, transparent);
  }

  .section-chevron {
    font-size: 9px;
    color: var(--text-secondary);
    transition: transform 0.15s;
    display: inline-block;
  }

  .section-chevron.collapsed {
    transform: rotate(0deg);
  }

  .section-chevron:not(.collapsed) {
    transform: rotate(90deg);
  }

  .section-label {
    font-size: var(--font-size-2xs);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.5px;
    color: var(--text-secondary);
    flex: 1;
  }

  .section-count {
    font-size: var(--font-size-2xs);
    color: var(--text-secondary);
    background: color-mix(in srgb, var(--text-primary) 6%, transparent);
    padding: 1px 6px;
    border-radius: 10px;
  }

</style>
