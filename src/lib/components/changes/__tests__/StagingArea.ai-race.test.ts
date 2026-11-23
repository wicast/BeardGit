/**
 * Regression test for the AI commit-message race: on the open_ai HTTP path
 * the task reaches its terminal state INSIDE the `ai_generate_commit_message`
 * invoke, so per-task `task-completed`/`task-failed` listeners registered
 * afterwards miss the events. Recovery lives in `aiCommitMessage.ts`: it
 * reads the authoritative backend snapshot (`get_tasks` + `get_task_output`)
 * and settles the task into the per-project draft / a toast. These tests
 * verify that path end-to-end through the StagingArea button.
 */

import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { cleanup, fireEvent, render, waitFor } from "@testing-library/svelte";
import { get, writable } from "svelte/store";
import { mockInvokeResponse } from "../../../../test/setup";
import { listen } from "@tauri-apps/api/event";

const aiGenerateCommitMessage = vi.hoisted(() => vi.fn());

// `activeProject` is a derived store in production; StagingArea short-circuits
// the AI button when it has no path, so seed a minimal writable stand-in.
const activeProject = vi.hoisted(() => {
  let value: { path: string } | null = { path: "/repo" };
  const subs = new Set<(v: { path: string } | null) => void>();
  return {
    subscribe(fn: (v: { path: string } | null) => void) {
      fn(value);
      subs.add(fn);
      return () => subs.delete(fn);
    },
    set(v: { path: string } | null) {
      value = v;
      for (const fn of subs) fn(value);
    },
  };
});

vi.mock("$lib/stores/ai", () => ({
  aiProviders: writable([
    { kind: "open_ai", binary_path: "<openai-compatible>", version: null, is_http: true },
  ]),
  aiEnabled: writable(true),
  aiSurfacesVisible: writable(true),
  aiProvidersDetecting: writable(false),
  preferredAiProvider: writable("open_ai"),
  hasAiProvider: writable(true),
  aiGenerateCommitMessage,
  aiReviewCode: vi.fn(),
}));

vi.mock("$lib/stores/projects", async (importOriginal) => {
  const actual = await importOriginal<Record<string, unknown>>();
  return { ...actual, activeProject };
});

import StagingArea from "../StagingArea.svelte";
import type { TaskInfo, TaskOutputLine } from "../../../types";
import { toasts } from "../../../stores/toast";
import { commitDrafts, resetCommitDrafts } from "../../../stores/commitDraft";
import { stopAiCommitBridge } from "../../../stores/aiCommitMessage";

const REPO = "/repo";
const STAGED = [{ path: "src/app.ts", status: "modified", is_staged: true }];

function taskInfo(id: number, status: TaskInfo["status"]): TaskInfo {
  return {
    id,
    label: "AI: generate commit message",
    status,
    cancellable: false,
    elapsed_secs: 1,
    command: "POST http://localhost:11434/v1/chat/completions",
    started_at_ms: 1,
    exit_code: null,
  };
}

function failedTaskInfo(id: number, error: string): TaskInfo {
  return taskInfo(id, { state: "failed", error });
}

/** Seed the authoritative backend snapshot the recovery path reads. */
function seedSnapshot(task: TaskInfo, lines: TaskOutputLine[] = []) {
  mockInvokeResponse("get_tasks", [task]);
  mockInvokeResponse("get_task_output", lines);
}

async function clickGenerate(container: HTMLElement) {
  const genBtn = await waitFor(() => {
    const btn = container.querySelector<HTMLButtonElement>(
      'button[aria-label="AI Commit Message"]',
    );
    expect(btn).toBeTruthy();
    return btn!;
  });
  await fireEvent.click(genBtn);
}

describe("StagingArea AI commit-message race recovery", () => {
  beforeEach(() => {
    aiGenerateCommitMessage.mockReset();
    // `inFlight` / `pendingByTask` are module-level and shared across tests.
    stopAiCommitBridge();
    resetCommitDrafts();
    toasts.set([]);
    vi.mocked(listen).mockClear();
    // StagingArea's onMount refreshes these; keep the derived `staged`
    // list non-empty so the AI button is enabled.
    mockInvokeResponse("get_file_statuses", STAGED);
    mockInvokeResponse("get_diff_stats_workdir", []);
    mockInvokeResponse("get_diff_stats_index", []);
  });

  afterEach(() => cleanup());

  it("surfaces a failed task via toast when the terminal event was missed", async () => {
    const error =
      "OpenAI endpoint unreachable (http://localhost:11434/v1/chat/completions): boom";
    aiGenerateCommitMessage.mockResolvedValue(42);
    seedSnapshot(failedTaskInfo(42, error));

    const { container } = render(StagingArea);
    await clickGenerate(container);

    await waitFor(() => {
      const errorToast = get(toasts).find((t) => t.type === "error");
      expect(errorToast).toBeTruthy();
      expect(errorToast?.message).toContain("OpenAI endpoint unreachable");
      expect(errorToast?.details).toBe(error);
    });
  });

  it("does not double-fire when the listener also catches the event", async () => {
    aiGenerateCommitMessage.mockResolvedValue(7);
    seedSnapshot(failedTaskInfo(7, "boom"));

    const { container } = render(StagingArea);
    await clickGenerate(container);

    await waitFor(() =>
      expect(get(toasts).filter((t) => t.type === "error")).toHaveLength(1),
    );

    // A late `task-failed` event must be swallowed: settle() already removed
    // the id from `pendingByTask`, so onTaskEvent finds no owning project.
    const failedHandler = vi
      .mocked(listen)
      .mock.calls.find(([event]) => event === "task-failed")?.[1] as
      | ((e: { payload: TaskInfo }) => void)
      | undefined;
    expect(failedHandler).toBeTypeOf("function");
    failedHandler?.({ payload: failedTaskInfo(7, "boom") });

    expect(get(toasts).filter((t) => t.type === "error")).toHaveLength(1);
  });

  it("fills the commit message box from a completed task's output (snapshot path)", async () => {
    aiGenerateCommitMessage.mockResolvedValue(9);
    seedSnapshot(taskInfo(9, { state: "completed" }), [
      { stream: "stdout", text: "fix: resolve the event race" },
    ]);

    const { container } = render(StagingArea);
    await clickGenerate(container);

    await waitFor(() => {
      const summary = container.querySelector<HTMLInputElement>(
        '[data-testid="commit-message"]',
      );
      expect(summary?.value).toBe("fix: resolve the event race");
    });
    expect(get(commitDrafts)[REPO]?.summary).toBe("fix: resolve the event race");
    // Loading must be cleared.
    const genBtnAfter = container.querySelector<HTMLButtonElement>(
      'button[aria-label="AI Commit Message"]',
    );
    expect(genBtnAfter?.disabled).toBe(false);
  });

  it("fills the box from the authoritative backend snapshot when no event/store ever arrived", async () => {
    aiGenerateCommitMessage.mockResolvedValue(55);
    seedSnapshot(taskInfo(55, { state: "completed" }), [
      { stream: "stdout", text: "fix: backend snapshot is authoritative" },
    ]);

    const { container } = render(StagingArea);
    await clickGenerate(container);

    await waitFor(() => {
      const summary = container.querySelector<HTMLInputElement>(
        '[data-testid="commit-message"]',
      );
      expect(summary?.value).toBe("fix: backend snapshot is authoritative");
    });
  });

  it("fills BOTH summary and description from a multi-line AI output", async () => {
    aiGenerateCommitMessage.mockResolvedValue(57);
    seedSnapshot(taskInfo(57, { state: "completed" }), [
      { stream: "stdout", text: "feat: support folder selection" },
      { stream: "stdout", text: "" },
      { stream: "stdout", text: "- directories now have a recursive checkbox" },
      { stream: "stdout", text: "- collapse indicator is a unicode chevron" },
    ]);

    const { container } = render(StagingArea);
    await clickGenerate(container);

    await waitFor(() => {
      const summary = container.querySelector<HTMLInputElement>(
        '[data-testid="commit-message"]',
      );
      expect(summary?.value).toBe("feat: support folder selection");
      const description = container.querySelector<HTMLTextAreaElement>(
        '[data-testid="commit-description"]',
      );
      expect(description?.value).toBe(
        "- directories now have a recursive checkbox\n- collapse indicator is a unicode chevron",
      );
    });
  });

  it("toasts the backend error from the snapshot when the task failed server-side", async () => {
    aiGenerateCommitMessage.mockResolvedValue(56);
    seedSnapshot(
      failedTaskInfo(56, "OpenAI endpoint returned HTTP 401: bad key"),
    );

    const { container } = render(StagingArea);
    await clickGenerate(container);

    await waitFor(() => {
      const errorToast = get(toasts).find((t) => t.type === "error");
      expect(errorToast?.message).toContain("HTTP 401");
    });
    // Box stays empty on failure.
    const summary = container.querySelector<HTMLInputElement>(
      '[data-testid="commit-message"]',
    );
    expect(summary?.value).toBe("");
  });

  it("recovers output via the get_task_output back-fill when all events were missed", async () => {
    aiGenerateCommitMessage.mockResolvedValue(21);
    seedSnapshot(taskInfo(21, { state: "completed" }), [
      { stream: "stdout", text: "feat: recovered via backfill" },
    ]);

    const { container } = render(StagingArea);
    await clickGenerate(container);

    await waitFor(() => {
      const summary = container.querySelector<HTMLInputElement>(
        '[data-testid="commit-message"]',
      );
      expect(summary?.value).toBe("feat: recovered via backfill");
    });
  });
});
