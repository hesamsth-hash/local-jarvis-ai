#!/usr/bin/env bun
/**
 * Live brain check — probes every preset in src/lib/jarvis/llm.ts.
 *
 * Local servers (Ollama, LM Studio, KoboldCpp, llama.cpp) are always probed.
 * Cloud presets are only probed when their key is present in the environment,
 * so nothing here can leak a key or spend credits by accident:
 *
 *   OPENROUTER_API_KEY=sk-or-... bun run llm:check
 *   bun run llm:check openrouter groq     # only these presets
 *   bun run llm:check --json
 *
 * Keys are read from the environment (or .env, which Bun loads) and are never
 * printed — not in the table, not in errors, not in --json.
 */

import {
  DEFAULT_LLM_CONFIG,
  PRESETS,
  keylessConfig,
  listModels,
  testConnection,
  type LlmConfig,
} from "../src/lib/jarvis/llm";

interface Row {
  id: string;
  state: "ok" | "fail" | "skip";
  detail: string;
}

const args = process.argv.slice(2);
const asJson = args.includes("--json");
const only = args.filter((a) => !a.startsWith("--"));

/** OPENROUTER_API_KEY, GROQ_API_KEY, … */
function envKeyFor(id: string): string {
  return `${id.toUpperCase().replace(/-/g, "_")}_API_KEY`;
}

function labelFor(id: string): string {
  return PRESETS.find((p) => p.id === id)?.label ?? id;
}

async function checkPreset(id: string): Promise<Row> {
  const preset = PRESETS.find((p) => p.id === id);
  if (!preset) return { id, state: "fail", detail: "unknown preset" };

  let cfg: LlmConfig | null = null;
  if (preset.keyless) {
    cfg = keylessConfig(preset.id, DEFAULT_LLM_CONFIG);
  } else if (preset.cloud) {
    const key = process.env[envKeyFor(preset.id)]?.trim();
    if (!key) return { id, state: "skip", detail: `set ${envKeyFor(preset.id)} to test` };
    cfg = {
      ...DEFAULT_LLM_CONFIG,
      provider: preset.provider,
      url: preset.url,
      presetId: preset.id,
      model: "",
      apiKey: key,
    };
  } else {
    // local gateways (Ollama, LM Studio, OmniRoute) usually need no key, but
    // one that does (OmniRoute with REQUIRE_API_KEY) is keyed from the env.
    cfg = {
      ...DEFAULT_LLM_CONFIG,
      provider: preset.provider,
      url: preset.url,
      presetId: preset.id,
      model: "",
      apiKey: process.env[envKeyFor(preset.id)]?.trim() ?? "",
    };
  }
  if (!cfg) return { id, state: "fail", detail: "could not build a config" };

  const online = await testConnection(cfg);
  if (!online) {
    return {
      id,
      state: "fail",
      detail: preset.cloud ? "rejected the request (key invalid or host down)" : `${preset.url} not answering`,
    };
  }

  try {
    const models = await listModels(cfg);
    const shown = models.slice(0, 3).map((m) => m.id).join(", ");
    return {
      id,
      state: "ok",
      detail: models.length ? `${models.length} model(s) — ${shown}` : "reachable (no catalogue)",
    };
  } catch {
    return { id, state: "ok", detail: "reachable (catalogue unavailable)" };
  }
}

const ids = (only.length ? only : PRESETS.map((p) => p.id)).filter(
  (id, i, all) => all.indexOf(id) === i,
);

const rows = await Promise.all(ids.map(checkPreset));

if (asJson) {
  process.stdout.write(`${JSON.stringify(rows, null, 2)}\n`);
} else {
  process.stdout.write("JARVIS brain check\n\n");
  for (const row of rows) {
    const mark = row.state === "ok" ? "✓" : row.state === "fail" ? "✗" : "·";
    process.stdout.write(`${mark} ${labelFor(row.id).padEnd(28)} ${row.detail}\n`);
  }
  const ok = rows.filter((r) => r.state === "ok").length;
  const failed = rows.filter((r) => r.state === "fail").length;
  const skipped = rows.filter((r) => r.state === "skip").length;
  process.stdout.write(
    `\n${ok} reachable · ${failed} failing · ${skipped} skipped (no key in the environment)\n`,
  );
}

process.exit(rows.some((r) => r.state === "fail") ? 1 : 0);
