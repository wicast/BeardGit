<!--
  MultiCommitDetail — summary pane for a Ctrl/Shift multi-selection in the
  graph. Lists every selected commit and the aggregated (net) changed files.
  Single-commit detail stays in CommitDetail.svelte; this component only
  handles the N >= 2 case so the existing pane is untouched.
-->
<script lang="ts">
  import type { CommitInfo, CommitFileChange } from "../../types";
  import * as m from "$lib/paraglide/messages";
  import FileChangeList from "../common/FileChangeList.svelte";
  import ContextMenu from "../common/ContextMenu.svelte";
  import type { MenuItem } from "../common/ContextMenu.svelte";
  import { scoped } from "$lib/stores/viewMemory";
  import { IconButton } from "$lib/components/ui";
  import { openBlame, blameActiveTab } from "$lib/stores/blame";
  import { activeProject } from "$lib/stores/projects";
  import { copyPathMenuItems } from "$lib/utils/copy-path-menu";
  import { revealInFileManager } from "$lib/api/tauri";
  import { getErrorMessage } from "$lib/api/errors";
  import { addToast } from "$lib/stores/toast";
  import { get } from "svelte/store";

  let {
    commits,
    files = [],
    loading = false,
    onFileClick,
    onClose,
    onNavigate,
  }: {
    commits: CommitInfo[];
    files?: CommitFileChange[];
    loading?: boolean;
    onFileClick?: (path: string, oldPath?: string | null) => void;
    onClose?: () => void;
    onNavigate?: (view: string) => void;
  } = $props();

  // Remount the file list (and pick a fresh memory cell) whenever the
  // selection changes — the same pattern CommitDetail uses per commit.
  let selectionKey = $derived(commits.map((c) => c.oid).join("."));
  // Aggregate diff's tip (newest selection). Blame/history of a changed file
  // is anchored here — its content in the tip is the post-selection state.
  let tipOid = $derived(commits[0]?.oid ?? "");

  let ctxVisible = $state(false);
  let ctxX = $state(0);
  let ctxY = $state(0);
  let ctxFile = $state<string | null>(null);

  function handleFileSelect(path: string) {
    const file = files.find((f) => f.path === path);
    onFileClick?.(path, file?.old_path ?? null);
  }

  function openFileContextMenu(e: MouseEvent, path: string) {
    e.preventDefault();
    ctxFile = path;
    ctxX = e.clientX;
    ctxY = e.clientY;
    ctxVisible = true;
  }

  function buildFileContextItems(path: string): MenuItem[] {
    const items: MenuItem[] = [
      {
        label: m.context_blame(),
        action: () => {
          openBlame(path, tipOid);
          onNavigate?.("blame");
        },
      },
      {
        label: m.context_file_history(),
        action: () => {
          openBlame(path, tipOid);
          blameActiveTab.set("history");
          onNavigate?.("blame");
        },
      },
      {
        label: m.context_reveal_in_file_manager(),
        action: () =>
          void revealInFileManager(path).catch((err) =>
            addToast({ type: "error", message: getErrorMessage(err) }),
          ),
      },
    ];
    items.push({ separator: true });
    items.push(...copyPathMenuItems(path, get(activeProject)?.path ?? null));
    return items;
  }
</script>

<aside class="commit-detail">
  <div class="detail-header">
    <h3 class="detail-title">{m.multi_commit_selection({ count: String(commits.length) })}</h3>
    <div class="detail-header-actions">
      {#if onClose}
        <IconButton icon={"\uF00D"} description={m.tooltip_close()} onclick={() => onClose!()} />
      {/if}
    </div>
  </div>

  <div class="detail-body">
    <div class="detail-section">
      <div class="commit-list">
        {#each commits as commit (commit.oid)}
          <div class="commit-row">
            <span class="commit-oid">{commit.oid.substring(0, 8)}</span>
            <span class="commit-summary" title={commit.summary}>{commit.summary}</span>
          </div>
        {/each}
      </div>
    </div>

    <div class="detail-section">
      <div class="detail-label">{m.commit_detail_files({ count: String(files.length) })}</div>
      {#if loading}
        <div class="multi-loading"><div class="spinner"></div></div>
      {:else if files.length > 0}
        {#key selectionKey}
          <FileChangeList
            files={files}
            onSelect={handleFileSelect}
            onContextMenu={openFileContextMenu}
            memoryKey={scoped(`commitDetail.multi.${selectionKey}`)}
            treeToggle
          />
        {/key}
      {/if}
    </div>
  </div>
</aside>

<ContextMenu
  items={ctxFile ? buildFileContextItems(ctxFile) : []}
  x={ctxX}
  y={ctxY}
  visible={ctxVisible}
  onClose={() => (ctxVisible = false)}
/>

<style>
  .commit-detail {
    min-width: 0;
    flex: 1;
    background: var(--bg-secondary);
    border-left: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    overflow-y: auto;
  }

  .detail-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 10px 12px;
    border-bottom: 1px solid var(--border);
  }

  .detail-header-actions {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .detail-title {
    font-size: var(--font-size-sm);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.5px;
    color: var(--text-secondary);
  }

  .detail-body {
    padding: 0;
  }

  .detail-section {
    padding: 10px 12px;
    border-bottom: 1px solid var(--border);
  }

  .detail-section:last-child {
    border-bottom: none;
  }

  .detail-label {
    font-size: var(--font-size-xs);
    font-weight: 600;
    color: var(--text-secondary);
    text-transform: uppercase;
    letter-spacing: 0.3px;
  }

  .commit-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 180px;
    overflow-y: auto;
  }

  .commit-row {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }

  .commit-oid {
    font-family: var(--font-mono);
    font-size: var(--font-size-xs);
    color: var(--accent-orange);
    flex-shrink: 0;
  }

  .commit-summary {
    font-size: var(--font-size-sm);
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .multi-loading {
    display: flex;
    justify-content: center;
    padding: 16px;
  }

  .spinner {
    width: 16px;
    height: 16px;
    border: 2px solid var(--border);
    border-top-color: var(--accent-primary);
    border-radius: 50%;
    animation: multi-spin 0.8s linear infinite;
  }

  @keyframes multi-spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
