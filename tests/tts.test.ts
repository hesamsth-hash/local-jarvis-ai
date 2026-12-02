// Speech chunking: the split decides how quickly the voice starts, so it is
// worth pinning down. No audio is played here — only the text pipeline.

import { describe, expect, test } from "bun:test";
import { splitForSpeech } from "../src/lib/jarvis/kokoro-tts";

describe("splitForSpeech", () => {
  test("empty input produces no chunks", () => {
    expect(splitForSpeech("")).toEqual([]);
    expect(splitForSpeech("   \n\t ")).toEqual([]);
  });

  test("one short sentence stays whole", () => {
    expect(splitForSpeech("Good evening.")).toEqual(["Good evening."]);
  });

  test("short neighbouring sentences merge into one chunk", () => {
    const chunks = splitForSpeech("Ready. Standing by.");
    expect(chunks.length).toBe(1);
    expect(chunks[0]).toBe("Ready. Standing by.");
  });

  test("long text is split so the first chunk plays early", () => {
    const sentence = "This is one reasonably long sentence about the reactor core. ";
    const text = sentence.repeat(6);
    const chunks = splitForSpeech(text);
    expect(chunks.length).toBeGreaterThan(1);
    // first chunk must be small enough to synthesise quickly
    expect(chunks[0]!.length).toBeLessThanOrEqual(230);
    expect(chunks[0]!.endsWith(".")).toBe(true);
  });

  test("a single over-long sentence is kept intact, not cut mid-word", () => {
    const long = `${"word ".repeat(60)}end.`;
    const chunks = splitForSpeech(long);
    expect(chunks.length).toBe(1);
    expect(chunks[0]).toBe(long.trim());
  });

  test("whitespace is normalised and order preserved", () => {
    const chunks = splitForSpeech("First   line.\n\nSecond   line.");
    expect(chunks.join(" ")).toBe("First line. Second line.");
  });

  test("quotes and closing punctuation stay attached", () => {
    const chunks = splitForSpeech('He said "go now." Then he left.');
    expect(chunks[0]).toContain('"go now."');
  });
});
