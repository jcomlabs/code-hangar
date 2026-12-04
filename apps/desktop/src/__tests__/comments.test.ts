// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { fixtureApi } from "../fixtures";
import { formatCommentMeta, isAgentComment, validateCommentBody } from "../comments";
import type { Comment } from "../types";

const base: Comment = {
  id: 1,
  nodeId: 1,
  projectId: null,
  body: "body",
  author: "user",
  source: "user",
  createdAt: "2026-06-22T10:00:00Z",
  updatedAt: "2026-06-22T10:00:00Z",
};

describe("comment helpers", () => {
  it("validates body: trims, rejects empty, caps length", () => {
    expect(validateCommentBody("  hello  ")).toMatchObject({ ok: true, trimmed: "hello" });
    expect(validateCommentBody("   ").ok).toBe(false);
    expect(validateCommentBody("x".repeat(5000)).ok).toBe(false);
  });

  it("detects agent comments by source", () => {
    expect(isAgentComment(base)).toBe(false);
    expect(isAgentComment({ ...base, source: "agent", author: "claude-code" })).toBe(true);
  });

  it("formats meta with author and an edited marker", () => {
    expect(formatCommentMeta(base)).toContain("You");
    expect(formatCommentMeta(base)).not.toContain("edited");
    expect(formatCommentMeta({ ...base, updatedAt: "2026-06-22T11:00:00Z" })).toContain("edited");
    expect(formatCommentMeta({ ...base, source: "agent", author: "claude-code" })).toContain("claude-code");
  });
});

describe("comment fixture round-trip", () => {
  it("adds, lists, counts, edits and deletes, and supports agent authorship", async () => {
    const created = await fixtureApi.commentAdd(42, "  first  ");
    expect(created.body).toBe("first");
    expect(created.source).toBe("user");
    expect(await fixtureApi.commentsCountForNode(42)).toBe(1);

    const agent = await fixtureApi.commentAdd(42, "agent note", "claude-code", "agent");
    expect(agent.source).toBe("agent");
    expect(agent.author).toBe("claude-code");
    expect((await fixtureApi.commentsForNode(42)).length).toBe(2);

    const edited = await fixtureApi.commentEdit(created.id, "edited");
    expect(edited.body).toBe("edited");

    await fixtureApi.commentDelete(created.id);
    expect(await fixtureApi.commentsCountForNode(42)).toBe(1);

    await expect(fixtureApi.commentAdd(42, "   ")).rejects.toThrow();
  });
});

describe("CommentsPanel belongs to one node", () => {
  const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8") as string;

  it("is remounted for every node, so a late answer for node A never shows or acts under node B", () => {
    const inspector = read("../views/InspectorView.tsx");
    const projectHome = read("../views/ProjectHomeViews.tsx");
    const mounts = [...inspector.matchAll(/<CommentsPanel [^>]*\/>/g), ...projectHome.matchAll(/<CommentsPanel [^>]*\/>/g)].map((match) => match[0]);
    expect(mounts).toEqual([
      "<CommentsPanel key={`comments:${preview.nodeId}`} nodeId={preview.nodeId} connectorBuild={connectorBuild} />",
      // Prefixed: ProjectSummaryCard is a sibling keyed by the same project id.
      // showHelp: the project page has no "?" of its own for comments; the Inspector's File comments summary does.
      // scope="project": its title says "Project comments" (first-use review, 27 Nov 2026).
      "<CommentsPanel key={`comments:${project.id}`} nodeId={project.id} connectorBuild={connectorBuild} showHelp scope=\"project\" />"
    ]);
  });
});
