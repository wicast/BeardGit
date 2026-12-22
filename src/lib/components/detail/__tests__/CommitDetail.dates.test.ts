/** Commit detail must show both author and committer dates — they differ
 * for rebased / cherry-picked commits, and the old single "Date" row hid
 * that distinction. */
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render } from "@testing-library/svelte";
import CommitDetail from "../CommitDetail.svelte";
import type { CommitInfo } from "$lib/types";

vi.mock("$lib/api/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("$lib/api/tauri")>()),
  getCommitSignature: vi.fn(async () => ({ present: false, format: null })),
  verifyCommitSignature: vi.fn(),
  revealInFileManager: vi.fn(),
}));

afterEach(cleanup);

const commit: CommitInfo = {
  oid: "a".repeat(40),
  summary: "rebased commit",
  body: "",
  author: "Author",
  email: "author@example.com",
  timestamp: 1_700_000_000,
  commit_timestamp: 1_700_100_000,
  parents: [],
  refs: [],
};

describe("CommitDetail dates", () => {
  it("renders both author date and commit date rows", () => {
    const { container } = render(CommitDetail, { props: { commit } });
    const text = container.textContent ?? "";
    expect(text).toContain("Author date");
    expect(text).toContain("Commit date");
    const values = [...container.querySelectorAll(".detail-row")]
      .filter((row) => /date/i.test(row.textContent ?? ""))
      .map((row) => row.querySelector(".detail-value")?.textContent);
    expect(values).toHaveLength(2);
    expect(values[0]).not.toBe(values[1]);
  });
});
