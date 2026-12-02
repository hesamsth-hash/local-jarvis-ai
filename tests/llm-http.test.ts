// HTTP-level brain tests against a local mock server.
//
// These cover the wire contract every provider has to satisfy — paths, the
// /v1 fallback, bearer auth, request bodies and the model catalogue — so an
// OpenRouter-style gateway, a local Ollama server and Pollinations all get
// exercised without a network or an API key.

import { afterAll, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import {
  DEFAULT_LLM_CONFIG,
  PRESETS,
  listModels,
  llmChat,
  testConnection,
  type LlmConfig,
} from "../src/lib/jarvis/llm";

type Mode = "ok" | "unauthorized" | "no-v1";

let mode: Mode = "ok";
const seen: { path: string; auth: string | null; body: Record<string, unknown> | null }[] = [];
let server: ReturnType<typeof Bun.serve>;
let base = "";

function cfg(overrides: Partial<LlmConfig>): LlmConfig {
  return { ...DEFAULT_LLM_CONFIG, ...overrides };
}

beforeAll(() => {
  server = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    async fetch(req) {
      const { pathname } = new URL(req.url);
      const auth = req.headers.get("authorization");
      let body: Record<string, unknown> | null = null;
      if (req.method === "POST") {
        body = (await req.json().catch(() => null)) as Record<string, unknown> | null;
      }
      seen.push({ path: pathname, auth, body });

      if (mode === "unauthorized") {
        return Response.json({ error: { message: "no key" } }, { status: 401 });
      }

      switch (pathname) {
        case "/v1/models":
          if (mode === "no-v1") break;
          return Response.json({ data: [{ id: "mock-model" }, { id: "mock-model-2" }] });
        case "/models":
          return Response.json({ data: [{ id: "alt-model" }] });
        case "/v1/chat/completions":
          if (mode === "no-v1") break;
          return Response.json({ choices: [{ message: { content: "pong from v1" } }] });
        case "/chat/completions":
          return Response.json({ choices: [{ message: { content: "pong from fallback" } }] });
        case "/api/tags":
          return Response.json({ models: [{ name: "llama3.2:latest", size: 2_000_000_000 }] });
        case "/api/chat":
          return Response.json({ message: { content: "ollama pong" } });
        case "/poll/models":
          return Response.json(["openai", { name: "flux", description: "image model" }]);
        case "/poll/openai":
          return Response.json({ choices: [{ message: { content: "pollinations pong" } }] });
        default:
          break;
      }
      return new Response("not found", { status: 404 });
    },
  });
  base = `http://127.0.0.1:${server.port}`;
});

afterAll(() => {
  server.stop(true);
});

beforeEach(() => {
  mode = "ok";
  seen.length = 0;
});

describe("openai-compatible chat (OpenRouter / Groq / LM Studio)", () => {
  test("posts to /v1/chat/completions with bearer auth and the model", async () => {
    const reply = await llmChat(
      cfg({ provider: "openai-compatible", url: base, model: "gpt-test", apiKey: "sk-or-test" }),
      [{ role: "user", content: "ping" }],
    );

    expect(reply).toBe("pong from v1");
    expect(seen[0]!.path).toBe("/v1/chat/completions");
    expect(seen[0]!.auth).toBe("Bearer sk-or-test");
    expect(seen[0]!.body).toMatchObject({
      model: "gpt-test",
      messages: [{ role: "user", content: "ping" }],
      stream: false,
    });
    expect(typeof seen[0]!.body!.temperature).toBe("number");
    expect(typeof seen[0]!.body!.max_tokens).toBe("number");
  });

  test("a base URL already ending in /v1 is not doubled", async () => {
    await llmChat(
      cfg({ provider: "openai-compatible", url: `${base}/v1/`, model: "m", apiKey: "k" }),
      [{ role: "user", content: "hi" }],
    );
    expect(seen.every((r) => !r.path.includes("/v1/v1"))).toBe(true);
    expect(seen[0]!.path).toBe("/v1/chat/completions");
  });

  test("falls back to /chat/completions when the gateway has no /v1 prefix", async () => {
    mode = "no-v1";
    const reply = await llmChat(
      cfg({ provider: "openai-compatible", url: base, model: "m" }),
      [{ role: "user", content: "hi" }],
    );
    expect(reply).toBe("pong from fallback");
    expect(seen.at(-1)!.path).toBe("/chat/completions");
  });

  test("a 401 is surfaced, not retried against the fallback path", async () => {
    mode = "unauthorized";
    await expect(
      llmChat(cfg({ provider: "openai-compatible", url: base, model: "m", apiKey: "bad" }), [
        { role: "user", content: "hi" },
      ]),
    ).rejects.toThrow(/401/);
    expect(seen.length).toBe(1);
  });

  test("no key means no Authorization header", async () => {
    await llmChat(cfg({ provider: "openai-compatible", url: base, model: "m", apiKey: "" }), [
      { role: "user", content: "hi" },
    ]);
    expect(seen[0]!.auth).toBeNull();
  });
});

describe("ollama chat", () => {
  test("uses the native /api/chat shape", async () => {
    const reply = await llmChat(
      cfg({ provider: "ollama", url: base, model: "llama3.2" }),
      [{ role: "user", content: "hi" }],
    );
    expect(reply).toBe("ollama pong");
    expect(seen[0]!.path).toBe("/api/chat");
    expect(seen[0]!.body).toMatchObject({ model: "llama3.2", stream: false });
    expect(typeof (seen[0]!.body!.options as Record<string, unknown>).num_predict).toBe("number");
  });

  test("empty content is an error, not a silent blank reply", async () => {
    const empty = Bun.serve({
      port: 0,
      hostname: "127.0.0.1",
      fetch: () => Response.json({ message: {} }),
    });
    try {
      await expect(
        llmChat(cfg({ provider: "ollama", url: `http://127.0.0.1:${empty.port}`, model: "x" }), [
          { role: "user", content: "hi" },
        ]),
      ).rejects.toThrow(/empty/i);
    } finally {
      empty.stop(true);
    }
  });
});

describe("pollinations (keyless)", () => {
  test("posts to /openai with a default model", async () => {
    const reply = await llmChat(
      cfg({ provider: "pollinations", url: `${base}/poll`, model: "" }),
      [{ role: "user", content: "hi" }],
    );
    expect(reply).toBe("pollinations pong");
    expect(seen[0]!.path).toBe("/poll/openai");
    expect(seen[0]!.body!.model).toBe("openai");
  });
});

describe("model catalogues", () => {
  test("openai-compatible reads data[].id", async () => {
    const models = await listModels(cfg({ provider: "openai-compatible", url: base, apiKey: "k" }));
    expect(models.map((m) => m.id)).toEqual(["mock-model", "mock-model-2"]);
  });

  test("falls back to /models when /v1/models is missing", async () => {
    mode = "no-v1";
    const models = await listModels(cfg({ provider: "openai-compatible", url: base }));
    expect(models.map((m) => m.id)).toEqual(["alt-model"]);
  });

  test("ollama names models and converts sizes to GB", async () => {
    const models = await listModels(cfg({ provider: "ollama", url: base }));
    expect(models).toEqual([{ id: "llama3.2:latest", size: "2.0 GB" }]);
  });

  test("pollinations accepts both bare strings and objects", async () => {
    const models = await listModels(cfg({ provider: "pollinations", url: `${base}/poll` }));
    expect(models.map((m) => m.id)).toEqual(["openai", "flux"]);
  });
});

describe("testConnection", () => {
  test("true when the server answers", async () => {
    expect(await testConnection(cfg({ provider: "openai-compatible", url: base, apiKey: "k" }))).toBe(
      true,
    );
    expect(await testConnection(cfg({ provider: "ollama", url: base }))).toBe(true);
  });

  test("false on a rejected key or a dead port", async () => {
    mode = "unauthorized";
    expect(await testConnection(cfg({ provider: "openai-compatible", url: base, apiKey: "nope" }))).toBe(
      false,
    );
    expect(
      await testConnection(cfg({ provider: "openai-compatible", url: "http://127.0.0.1:9" })),
    ).toBe(false);
  });
});

describe("openrouter wiring", () => {
  test("the preset points at OpenRouter's OpenAI-compatible API", () => {
    const or = PRESETS.find((p) => p.id === "openrouter");
    expect(or).toBeDefined();
    expect(or!.url).toBe("https://openrouter.ai/api/v1");
    expect(or!.provider).toBe("openai-compatible");
    expect(or!.cloud).toBe(true);
    expect(or!.keyless).toBeUndefined();
  });

  test("an OpenRouter-style key is sent only to the configured host", async () => {
    // Same shape OpenRouter uses (/api/v1 + bearer key), pointed at the mock.
    await llmChat(
      cfg({
        provider: "openai-compatible",
        url: `${base}/v1`,
        model: "openai/gpt-oss-120b:free",
        apiKey: "sk-or-v1-test",
      }),
      [{ role: "user", content: "hi" }],
    );
    expect(seen[0]!.path).toBe("/v1/chat/completions");
    expect(seen[0]!.auth).toBe("Bearer sk-or-v1-test");
    expect(seen[0]!.body!.model).toBe("openai/gpt-oss-120b:free");
  });
});
