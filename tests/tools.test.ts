// Tool registry + executor guards. These are the checks that keep the model
// honest: every tool is well-formed, dangerous ones are clearly described, and
// a refused confirmation never runs the handler.

import { describe, expect, test } from "bun:test";
import {
  CATEGORIES,
  TOOLS,
  describeDangerousAction,
  executeTool,
  findTool,
  toolsForLlm,
  type ToolContext,
  type ToolResult,
} from "../src/lib/jarvis/tools";

function makeCtx(overrides: Partial<ToolContext> = {}): ToolContext {
  return {
    connected: false,
    sub: async (): Promise<ToolResult> => ({ ok: true, data: "stub" }),
    ...overrides,
  } as unknown as ToolContext;
}

describe("tool registry", () => {
  test("ids are unique and slug-shaped", () => {
    const ids = TOOLS.map((t) => t.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const id of ids) expect(id).toMatch(/^[a-z0-9_.]+$/);
  });

  test("every tool is complete enough for the UI and the model", () => {
    const categories = new Set(CATEGORIES.map((c) => c.id));
    for (const tool of TOOLS) {
      expect(tool.name.length).toBeGreaterThan(0);
      expect(tool.description.length).toBeGreaterThan(0);
      expect(tool.llmDescription.length).toBeGreaterThan(0);
      expect(typeof tool.argHint).toBe("string");
      expect(categories.has(tool.category)).toBe(true);
      expect(typeof tool.handler).toBe("function");
    }
  });

  test("findTool locates real tools and misses unknown ones", () => {
    const first = TOOLS[0]!;
    expect(findTool(first.id)?.id).toBe(first.id);
    expect(findTool("no_such_tool")).toBeUndefined();
  });

  test("toolsForLlm mirrors the registry", () => {
    const specs = toolsForLlm();
    expect(specs.length).toBe(TOOLS.length);
    for (const [i, spec] of specs.entries()) {
      expect(spec.id).toBe(TOOLS[i]!.id);
      expect(spec.description).toBe(TOOLS[i]!.llmDescription);
    }
  });
});

describe("dangerous actions are described from the actual call", () => {
  test("shell shows the command being run", () => {
    const d = describeDangerousAction("execute", "rm -rf build");
    expect(d.title).toMatch(/shell/i);
    expect(d.detail).toContain("rm -rf build");
  });

  test("file tool falls back to a generic warning with no arg", () => {
    const d = describeDangerousAction("file_controller", "   ");
    expect(d.title).toMatch(/file/i);
    expect(d.detail).toMatch(/overwrite or delete/i);
  });

  test("unknown tool still names itself in the confirmation", () => {
    const d = describeDangerousAction("mystery_tool", "do it");
    expect(d.title).toContain("mystery_tool");
    expect(d.detail).toContain("do it");
  });
});

describe("executeTool guards", () => {
  test("unknown tool id is refused", async () => {
    const r = await executeTool("no_such_tool", "", makeCtx());
    expect(r.ok).toBe(false);
    expect(r.data).toMatch(/unknown tool/i);
  });

  test("refused confirmation cancels without running anything", async () => {
    let ran = false;
    const tool = findTool("open_app")!;
    const original = tool.handler!;
    tool.handler = async () => {
      ran = true;
      return { ok: true, data: "should not happen" };
    };
    try {
      let asked: { title: string; detail: string } | null = null;
      const r = await executeTool(
        "open_app",
        "notepad",
        makeCtx({
          confirmAction: async (title, detail) => {
            asked = { title, detail };
            return false;
          },
        }),
      );
      expect(r.ok).toBe(false);
      expect(r.data).toMatch(/cancelled/i);
      expect(ran).toBe(false);
      expect(asked!.detail).toContain("notepad");
    } finally {
      tool.handler = original;
    }
  });

  test("trust mode logs an action that ran without a prompt", async () => {
    const tool = findTool("open_app")!;
    const original = tool.handler!;
    tool.handler = async () => ({ ok: true, data: "launched" });
    try {
      const seen: { toolId: string; title: string; ok: boolean }[] = [];
      const r = await executeTool(
        "open_app",
        "notepad",
        makeCtx({
          confirmAction: async () => true,
          trustMode: true,
          onAutoApproved: (e) =>
            seen.push({ toolId: e.toolId, title: e.title, ok: e.ok }),
        }),
      );
      expect(r.ok).toBe(true);
      expect(seen).toHaveLength(1);
      expect(seen[0]!.toolId).toBe("open_app");
      expect(seen[0]!.ok).toBe(true);
    } finally {
      tool.handler = original;
    }
  });

  test("an action the user approved is not logged as auto-approved", async () => {
    const tool = findTool("open_app")!;
    const original = tool.handler!;
    tool.handler = async () => ({ ok: true, data: "launched" });
    try {
      let logged = 0;
      await executeTool(
        "open_app",
        "notepad",
        makeCtx({
          confirmAction: async () => true,
          trustMode: false,
          onAutoApproved: () => {
            logged += 1;
          },
        }),
      );
      expect(logged).toBe(0);
    } finally {
      tool.handler = original;
    }
  });
});
