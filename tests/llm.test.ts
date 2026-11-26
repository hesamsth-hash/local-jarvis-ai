// Brain presets + tool-call parsing. Pure logic only — nothing here opens a
// socket, so the suite is safe to run offline in CI.

import { describe, expect, test } from "bun:test";
import {
  DEFAULT_LLM_CONFIG,
  FAILOVER_PRESETS,
  PRESETS,
  keylessConfig,
  normalizeUrl,
  parseToolCall,
} from "../src/lib/jarvis/llm";

describe("brain presets", () => {
  test("every preset is well-formed", () => {
    expect(PRESETS.length).toBeGreaterThan(5);
    for (const p of PRESETS) {
      expect(p.id.length).toBeGreaterThan(0);
      expect(p.url).toMatch(/^https?:\/\//);
      expect(["ollama", "openai-compatible", "pollinations"]).toContain(p.provider);
    }
    const ids = PRESETS.map((p) => p.id);
    expect(new Set(ids).size).toBe(ids.length);
  });

  test("every failover preset is keyless and resolves to a config", () => {
    for (const id of FAILOVER_PRESETS) {
      const cfg = keylessConfig(id, DEFAULT_LLM_CONFIG);
      expect(cfg).not.toBeNull();
      expect(cfg!.presetId).toBe(id);
      expect(cfg!.url).toMatch(/^https:\/\//);
      expect(cfg!.provider).not.toBe("ollama"); // keyless failover must be HTTP cloud
    }
  });

  test("local-only presets are not keyless", () => {
    for (const id of ["ollama", "lmstudio", "llamacpp", "koboldcpp"]) {
      expect(keylessConfig(id, DEFAULT_LLM_CONFIG)).toBeNull();
    }
  });

  test("unknown preset id resolves to nothing", () => {
    expect(keylessConfig("definitely-not-a-preset", DEFAULT_LLM_CONFIG)).toBeNull();
  });

  test("keyless config keeps the user's other settings", () => {
    const current = { ...DEFAULT_LLM_CONFIG, apiKey: "keep-me", visionModel: "llava" };
    const cfg = keylessConfig("pollinations", current)!;
    expect(cfg.apiKey).toBe("keep-me");
    expect(cfg.visionModel).toBe("llava");
    expect(cfg.enabled).toBe(true);
  });
});

describe("normalizeUrl", () => {
  test("strips trailing slashes only", () => {
    expect(normalizeUrl("http://localhost:11434/")).toBe("http://localhost:11434");
    expect(normalizeUrl("http://localhost:11434///")).toBe("http://localhost:11434");
    expect(normalizeUrl("http://localhost:11434/v1")).toBe("http://localhost:11434/v1");
    expect(normalizeUrl("https://api.example.com")).toBe("https://api.example.com");
  });
});

describe("parseToolCall", () => {
  test("reads a plain JSON call", () => {
    expect(parseToolCall('{"tool":"web_search","args":{"q":"weather"}}')).toEqual({
      tool: "web_search",
      args: { q: "weather" },
    });
  });

  test("reads a fenced JSON call with surrounding prose", () => {
    const reply = 'Sure.\n```json\n{"tool":"open_app","args":{"name":"notepad"}}\n```\nDone.';
    expect(parseToolCall(reply)).toEqual({ tool: "open_app", args: { name: "notepad" } });
  });

  test("missing args becomes an empty object", () => {
    expect(parseToolCall('{"tool":"time"}')).toEqual({ tool: "time", args: {} });
  });

  test("non-object args are ignored, not passed through", () => {
    expect(parseToolCall('{"tool":"time","args":"now"}')).toEqual({ tool: "time", args: {} });
  });

  test("rejects replies with no tool key or no JSON", () => {
    expect(parseToolCall("I can't help with that.")).toBeNull();
    expect(parseToolCall("{not json}")).toBeNull();
    expect(parseToolCall('{"args":{}}')).toBeNull();
  });
});
