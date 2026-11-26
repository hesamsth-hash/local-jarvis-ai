// Local memory + transcript: the pieces that make JARVIS feel continuous.
// localStorage is shimmed so these run in Bun with no browser.

import { beforeEach, describe, expect, test } from "bun:test";

const store = new Map<string, string>();

(globalThis as unknown as { localStorage: Storage }).localStorage = {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => {
    store.set(k, String(v));
  },
  removeItem: (k: string) => {
    store.delete(k);
  },
  clear: () => store.clear(),
  key: (i: number) => [...store.keys()][i] ?? null,
  get length() {
    return store.size;
  },
} as Storage;

const {
  clearTranscript,
  extractFileName,
  forget,
  inMs,
  loadTranscript,
  recall,
  remember,
  saveTranscript,
} = await import("../src/lib/jarvis/memory");

describe("memory entries", () => {
  beforeEach(() => {
    store.clear();
  });

  test("remember → recall round-trips and trims", () => {
    expect(remember("  my laptop is a Legion 5  ").ok).toBe(true);
    const entries = recall();
    expect(entries.length).toBe(1);
    expect(entries[0]!.text).toBe("my laptop is a Legion 5");
    expect(entries[0]!.kind).toBe("fact");
  });

  test("notes are tagged separately from facts", () => {
    remember("prefers short answers", "note");
    expect(recall()[0]!.kind).toBe("note");
  });

  test("duplicates are not stored twice", () => {
    remember("favourite editor is neovim");
    const again = remember("Favourite editor is neovim");
    expect(again.ok).toBe(true);
    expect(again.data).toMatch(/already remembered/i);
    expect(recall().length).toBe(1);
  });

  test("empty and oversized input are refused", () => {
    expect(remember("   ").ok).toBe(false);
    expect(remember("x".repeat(501)).ok).toBe(false);
  });

  test("recall filters by substring and honours the limit", () => {
    remember("the studio is upstairs");
    remember("the kitchen is downstairs");
    remember("my car is blue");
    expect(recall("studio").length).toBe(1);
    expect(recall("downstairs")[0]!.text).toContain("kitchen");
    expect(recall("").length).toBe(3);
    expect(recall("", 2).length).toBe(2);
  });

  test("forget removes matches, reports misses, and wipes on blank", () => {
    remember("project is called jarvis");
    remember("user lives in Berlin");

    const miss = forget("nothing-matches-this");
    expect(miss.ok).toBe(false);
    expect(miss.data).toMatch(/nothing in memory/i);

    const hit = forget("jarvis");
    expect(hit.ok).toBe(true);
    expect(recall().length).toBe(1);

    const wiped = forget("");
    expect(wiped.ok).toBe(true);
    expect(recall().length).toBe(0);
  });

  test("recall survives corrupt storage", () => {
    store.set("jarvis.memory.v1", "{not json");
    expect(recall()).toEqual([]);
  });
});

describe("helpers", () => {
  test("inMs schedules at least a minute ahead", () => {
    const before = Date.now();
    const due = inMs(5);
    expect(due).toBeGreaterThanOrEqual(before + 5 * 60_000);
    expect(due - before).toBeLessThan(5 * 60_000 + 2_000);
    expect(inMs(0)).toBeGreaterThan(Date.now()); // clamped to 1 minute
  });

  test("extractFileName picks the file out of free text", () => {
    expect(extractFileName("open notes.txt")).toContain("notes.txt");
    expect(extractFileName("summarise report-2024.pdf please")).toContain("report-2024.pdf");
    expect(extractFileName("no file here")).toBeUndefined();
  });
});

describe("transcript", () => {
  beforeEach(() => {
    store.clear();
  });

  test("saves, loads and clears the conversation", () => {
    saveTranscript([
      { id: "a", role: "user", content: "hi", createdAt: 1 },
      { id: "b", role: "jarvis", content: "hello", createdAt: 2 },
    ] as never);
    const loaded = loadTranscript();
    expect(loaded.length).toBe(2);
    expect(loaded[1]!.content).toBe("hello");

    expect(clearTranscript()).toBe(2);
    expect(loadTranscript()).toEqual([]);
  });

  test("malformed transcript entries are dropped, not fatal", () => {
    store.set(
      "jarvis.transcript.v1",
      JSON.stringify([{ id: "ok", role: "user", content: "x", createdAt: 1 }, { nope: true }]),
    );
    expect(loadTranscript().length).toBe(1);
  });
});
