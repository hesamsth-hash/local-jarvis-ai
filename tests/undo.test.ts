// File-undo plumbing. Every dangerous file op must hand back a handle that
// restores exactly the entry it touched — and must report failure instead of
// claiming success when the backup is gone.

import { afterEach, describe, expect, test } from "bun:test";
import {
  consumeFileUndo,
  deletePath,
  renamePath,
  setBackend,
  undoFileOp,
  type FsBackend,
} from "../src/lib/jarvis/fs-tools";
import { runFsAction } from "../src/lib/jarvis/brain-fs";

interface FakeCalls {
  deletes: string[];
  restores: { trashName: string; target: string }[];
  renames: string[];
}

function makeBackend(): { backend: FsBackend; calls: FakeCalls } {
  const calls: FakeCalls = { deletes: [], restores: [], renames: [] };
  const trash = new Map<string, string>();
  let seq = 0;
  const backend: FsBackend = {
    name: () => "fake",
    listDir: async () => ({ path: "", entries: [] }),
    readFile: async () => "",
    writeFile: async () => "ok",
    makeDir: async () => "ok",
    renamePath: async (from, to) => {
      calls.renames.push(`${from} -> ${to}`);
      return `Renamed ${from} → ${to}`;
    },
    movePath: async () => "ok",
    deletePath: async (path) => `Deleted ${path}`,
    deletePathWithUndo: async (path) => {
      const trashName = `${path.split("/").pop()}.${++seq}`;
      trash.set(trashName, path);
      calls.deletes.push(trashName);
      return { message: `Deleted ${path}`, trashName };
    },
    restoreDeleted: async (trashName, target) => {
      if (!trash.has(trashName)) throw new Error(`no backup named ${trashName}`);
      trash.delete(trashName);
      calls.restores.push({ trashName, target });
      return `Restored ${target}`;
    },
    restoreLastDeleted: async () => "Restored the newest entry",
    exists: async () => true,
  };
  return { backend, calls };
}

/** A tiny in-memory filesystem so the real file-tool path can be exercised. */
function makeFs() {
  const files = new Map<string, string>();
  const dirs = new Set<string>([""]);
  const trash = new Map<string, { content: string; isDir: boolean }>();
  let seq = 0;
  const backend: FsBackend = {
    name: () => "fake-fs",
    listDir: async (p) => ({ path: p, entries: [] }),
    readFile: async (p) => {
      const content = files.get(p);
      if (content === undefined) throw new Error(`No such file: ${p}`);
      return content;
    },
    writeFile: async (p, c) => {
      files.set(p, c);
      return `Wrote ${c.length} bytes to ${p}`;
    },
    makeDir: async (p) => {
      dirs.add(p);
      return `Created folder ${p}`;
    },
    renamePath: async (from, to) => {
      const content = files.get(from);
      if (content === undefined) throw new Error(`No such file: ${from}`);
      files.delete(from);
      files.set(to, content);
      return `Renamed ${from} → ${to}`;
    },
    movePath: async (from, toDir) => {
      const content = files.get(from);
      if (content === undefined) throw new Error(`No such file: ${from}`);
      const name = from.split("/").pop()!;
      files.delete(from);
      files.set(`${toDir.replace(/\/+$/, "")}/${name}`, content);
      return `Moved ${name} to ${toDir}`;
    },
    deletePath: async (p) => {
      files.delete(p);
      return `Deleted ${p}`;
    },
    deletePathWithUndo: async (p) => {
      const content = files.get(p);
      if (content === undefined) throw new Error(`No such file: ${p}`);
      const trashName = `${p.split("/").pop()}.${++seq}`;
      trash.set(trashName, { content, isDir: false });
      files.delete(p);
      return { message: `Deleted ${p}`, trashName };
    },
    restoreDeleted: async (trashName, target) => {
      const entry = trash.get(trashName);
      if (!entry) throw new Error(`no backup named ${trashName}`);
      trash.delete(trashName);
      files.set(target, entry.content);
      return `Restored ${target}`;
    },
    restoreLastDeleted: async () => "Restored the newest entry",
    exists: async (p) => files.has(p) || dirs.has(p),
  };
  return { backend, files };
}

afterEach(() => setBackend(null));

describe("file undo handles", () => {
  test("a delete hands back the exact trash entry it created", async () => {
    const { backend, calls } = makeBackend();
    setBackend(backend);

    await deletePath("notes/todo.txt");
    const op = consumeFileUndo();
    expect(op).toEqual({ kind: "delete", from: "notes/todo.txt", trashName: "todo.txt.1" });

    const result = await undoFileOp(op!);
    expect(result.ok).toBe(true);
    expect(calls.restores).toEqual([{ trashName: "todo.txt.1", target: "notes/todo.txt" }]);
  });

  test("undo restores the entry that was picked, not the newest one", async () => {
    const { backend, calls } = makeBackend();
    setBackend(backend);

    await deletePath("a.txt");
    const first = consumeFileUndo();
    await deletePath("b.txt");
    const second = consumeFileUndo();
    expect(first?.trashName).toBe("a.txt.1");
    expect(second?.trashName).toBe("b.txt.2");

    // newest is b; undoing the first card must still restore a.
    const result = await undoFileOp(first!);
    expect(result.ok).toBe(true);
    expect(calls.restores).toEqual([{ trashName: "a.txt.1", target: "a.txt" }]);
  });

  test("a move hands back the reverse path", async () => {
    const { backend, calls } = makeBackend();
    setBackend(backend);

    await renamePath("notes/todo.txt", "archive/todo.txt");
    const op = consumeFileUndo();
    expect(op).toEqual({ kind: "rename", from: "notes/todo.txt", to: "archive/todo.txt" });

    const result = await undoFileOp(op!);
    expect(result.ok).toBe(true);
    // the forward move, then the reverse one
    expect(calls.renames).toEqual([
      "notes/todo.txt -> archive/todo.txt",
      "archive/todo.txt -> notes/todo.txt",
    ]);
  });

  test("a backup that no longer exists reports failure, not success", async () => {
    const { backend, calls } = makeBackend();
    setBackend(backend);

    await deletePath("gone.txt");
    const op = consumeFileUndo();
    const once = await undoFileOp(op!);
    expect(once.ok).toBe(true);

    const again = await undoFileOp(op!);
    expect(again.ok).toBe(false);
    expect(again.message).toContain("no backup named");
    expect(calls.restores).toHaveLength(1);
  });

  test("the leftover handle is cleared after it is consumed", async () => {
    const { backend } = makeBackend();
    setBackend(backend);

    await deletePath("once.txt");
    expect(consumeFileUndo()).not.toBeNull();
    expect(consumeFileUndo()).toBeNull();
  });
});

describe("delete and move through the file tool", () => {
  test("\"delete notes.txt\" restores the same content on undo", async () => {
    const { backend, files } = makeFs();
    setBackend(backend);
    files.set("notes.txt", "remember this");

    const del = await runFsAction("delete notes.txt", () => true);
    expect(del.ok).toBe(true);
    expect(files.has("notes.txt")).toBe(false);

    const op = consumeFileUndo();
    expect(op).not.toBeNull();
    const undo = await undoFileOp(op!);
    expect(undo.ok).toBe(true);
    expect(files.get("notes.txt")).toBe("remember this");
  });

  test("\"move a.txt to sub\" puts the file back on undo", async () => {
    const { backend, files } = makeFs();
    setBackend(backend);
    files.set("a.txt", "payload");

    const mv = await runFsAction("move a.txt to sub", () => true);
    expect(mv.ok).toBe(true);
    expect(files.has("a.txt")).toBe(false);
    expect(files.get("sub/a.txt")).toBe("payload");

    const op = consumeFileUndo();
    expect(op).not.toBeNull();
    const undo = await undoFileOp(op!);
    expect(undo.ok).toBe(true);
    expect(files.get("a.txt")).toBe("payload");
    expect(files.has("sub/a.txt")).toBe(false);
  });
});
