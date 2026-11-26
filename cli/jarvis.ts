#!/usr/bin/env bun
/**
 * JARVIS — offline CLI.
 *
 * A terminal-first workflow for the same assistant: talk to a model running
 * on THIS machine, manage which local API endpoints it may use, and pull the
 * latest code — all without a browser, and without a single cloud call.
 *
 * Isolation guarantee (same rule as desktop-python/): this folder never
 * imports anything from src/. The web app, PWA, Android and desktop builds
 * are untouched if you delete cli/.
 *
 * Usage:
 *   bun run jarvis                     # offline chat (REPL)
 *   bun run jarvis ask "what's the date?"
 *   bun run jarvis apis                # list endpoints
 *   bun run jarvis apis set lmstudio --url http://127.0.0.1:1234 --model qwen2.5
 *   bun run jarvis apis reset
 *   bun run jarvis doctor              # is this machine ready offline?
 *   bun run jarvis pull                # git pull + install + build
 *
 * Offline by design: every endpoint must be loopback (localhost / 127.0.0.1)
 * unless you explicitly pass --allow-cloud.
 */

import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
  chmodSync,
  renameSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline/promises";
import process from "node:process";

const ROOT = resolve(import.meta.dir, "..");
const HOME = process.env["JARVIS_HOME"]
  ? resolve(process.env["JARVIS_HOME"])
  : join(ROOT, ".jarvis");
const APIS_FILE = join(HOME, "apis.json");
const MEMORY_FILE = join(HOME, "memory.json");

const GENERATE_TIMEOUT_MS = 120_000;
const PROBE_TIMEOUT_MS = 2_500;

// ---------------------------------------------------------------- types

type Provider = "ollama" | "openai";

interface ApiEntry {
  id: string;
  label: string;
  provider: Provider;
  /** Base URL, e.g. http://127.0.0.1:11434 (ollama) or :1234 (OpenAI-style). */
  url: string;
  model: string;
  /** Bearer key — only for gateways that want one. Never printed unmasked. */
  key: string;
}

interface ApiFile {
  apis: ApiEntry[];
  /** Which entry chat/ask use by default. */
  active: string;
}

interface ChatMessage {
  role: "system" | "user" | "assistant";
  content: string;
}

interface ProbeResult {
  ok: boolean;
  models: string[];
  error?: string;
}

// ---------------------------------------------------------------- defaults

const DEFAULT_APIS: ApiEntry[] = [
  {
    id: "ollama",
    label: "Ollama (local)",
    provider: "ollama",
    url: "http://127.0.0.1:11434",
    model: "",
    key: "",
  },
  {
    id: "lmstudio",
    label: "LM Studio (local)",
    provider: "openai",
    url: "http://127.0.0.1:1234",
    model: "",
    key: "",
  },
  {
    id: "llamacpp",
    label: "llama.cpp server (local)",
    provider: "openai",
    url: "http://127.0.0.1:8080",
    model: "",
    key: "",
  },
];

const SYSTEM_PROMPT = `You are JARVIS, running fully offline on the user's own machine through a local model server.
You have NO internet access in this terminal session — never claim you searched the web or fetched anything.
Be concise and useful (2-4 sentences unless asked for more). Prefer plain text; the terminal has no UI.`;

// ---------------------------------------------------------------- helpers

function out(line = "") {
  process.stdout.write(`${line}\n`);
}

function warn(line: string) {
  process.stderr.write(`${line}\n`);
}

function fail(message: string, code = 1): never {
  warn(`jarvis: ${message}`);
  process.exit(code);
}

function ensureHome() {
  if (!existsSync(HOME)) mkdirSync(HOME, { recursive: true, mode: 0o700 });
}

function maskKey(key: string): string {
  const k = key.trim();
  if (!k) return "—";
  if (k.length <= 8) return `${k.slice(0, 2)}…`;
  return `${k.slice(0, 4)}…${k.slice(-2)}`;
}

/** True only for addresses that cannot leave the machine. */
export function isLoopback(url: string): boolean {
  try {
    const host = new URL(url).hostname.replace(/^\[|\]$/g, "").toLowerCase();
    return (
      host === "localhost" ||
      host === "127.0.0.1" ||
      host === "::1" ||
      host.endsWith(".localhost")
    );
  } catch {
    return false;
  }
}

function normalizeUrl(url: string): string {
  return url.trim().replace(/\/+$/, "");
}

// ---------------------------------------------------------------- storage

function loadApis(): ApiFile {
  ensureHome();
  if (!existsSync(APIS_FILE)) {
    const seeded: ApiFile = { apis: DEFAULT_APIS, active: DEFAULT_APIS[0]!.id };
    saveApis(seeded);
    return seeded;
  }
  try {
    const parsed = JSON.parse(readFileSync(APIS_FILE, "utf8")) as Partial<ApiFile>;
    const apis = Array.isArray(parsed.apis) ? parsed.apis : [];
    if (apis.length === 0) return { apis: DEFAULT_APIS, active: DEFAULT_APIS[0]!.id };
    const active =
      typeof parsed.active === "string" && apis.some((a) => a.id === parsed.active)
        ? parsed.active
        : apis[0]!.id;
    return { apis, active };
  } catch (e) {
    fail(
      `${APIS_FILE} is not valid JSON (${e instanceof Error ? e.message : "parse error"}). Fix it or run 'jarvis apis reset'.`,
    );
  }
}

/** Write via temp file + rename so a crash can never truncate the real file. */
function writeAtomic(path: string, data: string) {
  ensureHome();
  const tmp = `${path}.${process.pid}.tmp`;
  writeFileSync(tmp, data, { mode: 0o600 });
  try {
    chmodSync(tmp, 0o600); // keys live here — owner-only
  } catch {
    // non-POSIX filesystem: ignore
  }
  renameSync(tmp, path);
}

function saveApis(file: ApiFile) {
  writeAtomic(APIS_FILE, `${JSON.stringify(file, null, 2)}\n`);
}

function loadMemory(): string[] {
  if (!existsSync(MEMORY_FILE)) return [];
  try {
    const parsed = JSON.parse(readFileSync(MEMORY_FILE, "utf8")) as { facts?: string[] };
    return Array.isArray(parsed.facts) ? parsed.facts : [];
  } catch {
    return [];
  }
}

function saveMemory(facts: string[]) {
  writeAtomic(MEMORY_FILE, `${JSON.stringify({ facts }, null, 2)}\n`);
}

/** Run async work over a list with bounded concurrency, keeping input order. */
async function mapLimit<T, R>(
  items: T[],
  limit: number,
  fn: (item: T) => Promise<R>,
): Promise<R[]> {
  const results = new Array<R>(items.length);
  let next = 0;
  const worker = async () => {
    for (;;) {
      const i = next++;
      if (i >= items.length) return;
      results[i] = await fn(items[i]!);
    }
  };
  await Promise.all(Array.from({ length: Math.min(limit, items.length) }, worker));
  return results;
}

// ---------------------------------------------------------------- http

async function httpJson(
  url: string,
  init: RequestInit = {},
  timeoutMs = PROBE_TIMEOUT_MS,
): Promise<unknown> {
  const res = await fetch(url, { ...init, signal: AbortSignal.timeout(timeoutMs) });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as unknown;
}

function authHeaders(api: ApiEntry): Record<string, string> {
  return api.key.trim() ? { Authorization: `Bearer ${api.key.trim()}` } : {};
}

/** Reach the endpoint and read its model catalog. */
export async function probe(api: ApiEntry): Promise<ProbeResult> {
  const base = normalizeUrl(api.url);
  try {
    if (api.provider === "ollama") {
      const data = (await httpJson(`${base}/api/tags`, { headers: authHeaders(api) })) as {
        models?: { name?: string }[];
      };
      const models = (data.models ?? [])
        .map((m) => m.name ?? "")
        .filter((n): n is string => n.length > 0);
      return { ok: true, models };
    }
    const candidates = [`${base}/v1/models`, `${base}/models`];
    let lastError = "unreachable";
    for (const url of candidates) {
      try {
        const data = (await httpJson(url, { headers: authHeaders(api) })) as {
          data?: { id?: string }[];
          models?: { id?: string; name?: string }[];
        };
        const rows = data.data ?? data.models ?? [];
        const models = rows
          .map((m) => m.id ?? m.name ?? "")
          .filter((n): n is string => n.length > 0);
        return { ok: true, models };
      } catch (e) {
        lastError = e instanceof Error ? e.message : "unreachable";
      }
    }
    return { ok: false, models: [], error: lastError };
  } catch (e) {
    return { ok: false, models: [], error: e instanceof Error ? e.message : "unreachable" };
  }
}

/** One non-streaming completion against a local model server. */
export async function complete(api: ApiEntry, messages: ChatMessage[]): Promise<string> {
  const base = normalizeUrl(api.url);
  if (!api.model.trim()) throw new Error("no model selected (run: jarvis apis set <id> --model <name>)");
  if (api.provider === "ollama") {
    const data = (await httpJson(
      `${base}/api/chat`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json", ...authHeaders(api) },
        body: JSON.stringify({
          model: api.model,
          messages,
          stream: false,
          options: { temperature: 0.4, num_predict: 500 },
        }),
      },
      GENERATE_TIMEOUT_MS,
    )) as { message?: { content?: string } };
    const text = data.message?.content?.trim();
    if (!text) throw new Error("the model returned an empty reply");
    return text;
  }
  const body = JSON.stringify({
    model: api.model,
    messages,
    temperature: 0.4,
    max_tokens: 500,
    stream: false,
  });
  const headers = { "Content-Type": "application/json", ...authHeaders(api) };
  let data: unknown;
  try {
    data = await httpJson(
      `${base}/v1/chat/completions`,
      { method: "POST", headers, body },
      GENERATE_TIMEOUT_MS,
    );
  } catch (e) {
    if (!(e instanceof Error && /HTTP 40[04]/.test(e.message))) throw e;
    data = await httpJson(
      `${base}/chat/completions`,
      { method: "POST", headers, body },
      GENERATE_TIMEOUT_MS,
    );
  }
  const text = (data as { choices?: { message?: { content?: string } }[] }).choices?.[0]?.message
    ?.content?.trim();
  if (!text) throw new Error("the model returned an empty reply");
  return text;
}

// ---------------------------------------------------------------- chat

function pickApi(file: ApiFile, id?: string): ApiEntry {
  const wanted = id ?? file.active;
  const api = file.apis.find((a) => a.id === wanted);
  if (!api) {
    fail(
      `no API called '${wanted}'. Known: ${file.apis.map((a) => a.id).join(", ")} — or run 'jarvis apis'.`,
    );
  }
  return api;
}

function systemPrompt(memory: string[]): string {
  if (memory.length === 0) return SYSTEM_PROMPT;
  return `${SYSTEM_PROMPT}\n\nKnown facts about the user (from local memory):\n${memory
    .map((f) => `- ${f}`)
    .join("\n")}`;
}

/** Answers that need no model at all — the floor of "works offline". */
function offlineIntent(text: string): string | null {
  const t = text.trim().toLowerCase();
  if (/^(time|what time|clock)\b/.test(t) && t.length < 30) {
    return `It is ${new Date().toLocaleTimeString()}.`;
  }
  if (/^(date|day|today|what day)\b/.test(t) && t.length < 30) {
    return `Today is ${new Date().toLocaleDateString(undefined, {
      weekday: "long",
      year: "numeric",
      month: "long",
      day: "numeric",
    })}.`;
  }
  if (/^(hi|hello|hey)\b/.test(t) && t.length < 20) {
    return "At your service. This CLI runs fully offline — no cloud calls.";
  }
  return null;
}

async function* readlineLines(
  rl: ReturnType<typeof createInterface>,
): AsyncGenerator<string> {
  for await (const line of rl) yield line;
}

function printSlashHelp() {
  out("Commands:");
  out("  /apis           list local API endpoints and the active model");
  out("  /use <id>       switch the active API");
  out("  /model <name>   set the model for the active API");
  out("  /remember <x>   save a durable fact to local memory");
  out("  /memory         show saved facts");
  out("  /forget         clear saved facts");
  out("  /offline        show the offline guarantee for the active API");
  out("  /help           this list");
  out("  /exit           quit (Ctrl+D works too)");
}

function describeApi(api: ApiEntry): string {
  const state = isLoopback(api.url) ? "offline-safe" : "NETWORK";
  return `${api.id.padEnd(10)} ${api.provider.padEnd(6)} ${api.url.padEnd(30)} model=${api.model || "(unset)"} key=${maskKey(api.key)} ${state}`;
}

async function chatSession(allowCloud: boolean) {
  const file = loadApis();
  const api = pickApi(file);
  if (!isLoopback(api.url) && !allowCloud) {
    fail(
      `'${api.id}' points at ${api.url}, which is not loopback — that breaks the offline guarantee. Pass --allow-cloud to allow it, or pick a local default with 'jarvis apis set ollama'.`,
    );
  }

  const probeResult = await probe(api);
  if (!probeResult.ok) {
    warn(
      `jarvis: no model server answering at ${api.url} (${probeResult.error ?? "unreachable"}).`,
    );
    warn("        Offline intents still work (time, date). Start a local server:");
    warn("          ollama serve            →  http://127.0.0.1:11434");
    warn("          LM Studio local server  →  http://127.0.0.1:1234");
    warn("        Then: jarvis apis set <id> --model <name>");
  } else if (!api.model && probeResult.models.length > 0) {
    warn(
      `jarvis: no model chosen for '${api.id}' — available: ${probeResult.models.slice(0, 8).join(", ")}`,
    );
  }

  const memory = loadMemory();
  const history: ChatMessage[] = [{ role: "system", content: systemPrompt(memory) }];
  const rl = createInterface({ input: process.stdin, output: process.stdout });

  out(`JARVIS offline CLI — ${api.id} @ ${api.url}${api.model ? ` · ${api.model}` : ""}`);
  out("Type /help for commands, /exit to quit. Nothing leaves this machine.\n");

  // Lines come from an explicit iterator rather than rl.question(): with piped
  // input (`echo "time" | jarvis`) question() stops answering as soon as stdin
  // hits EOF, which silently dropped every command after the first.
  const lines = readlineLines(rl);
  let quit = false;
  while (!quit) {
    process.stdout.write("› ");
    const next = await lines.next();
    if (next.done) break;
    const line = next.value.trim();
    if (!line) continue;

    // ---- slash commands (never touch the model) ----
    if (line.startsWith("/")) {
      const [cmd, ...rest] = line.slice(1).split(/\s+/);
      const arg = rest.join(" ").trim();
      switch (cmd) {
        case "exit":
        case "quit":
          quit = true;
          continue;
        case "help":
          printSlashHelp();
          continue;
        case "apis": {
          const fresh = loadApis();
          for (const a of fresh.apis) {
            out(`${a.id === fresh.active ? "*" : " "} ${describeApi(a)}`);
          }
          continue;
        }
        case "use": {
          const next = loadApis();
          if (!next.apis.some((a) => a.id === arg)) {
            out(`unknown API '${arg}' — try /apis`);
            continue;
          }
          next.active = arg;
          saveApis(next);
          out(`active API → ${arg} (restart the CLI to chat with it)`);
          continue;
        }
        case "model": {
          if (!arg) {
            out(`model for ${api.id}: ${api.model || "(unset)"}`);
            continue;
          }
          const next = loadApis();
          const target = next.apis.find((a) => a.id === next.active);
          if (target) target.model = arg;
          saveApis(next);
          api.model = arg;
          out(`model for ${api.id} → ${arg}`);
          continue;
        }
        case "remember": {
          if (!arg) {
            out("usage: /remember <fact>");
            continue;
          }
          memory.push(arg);
          saveMemory(memory);
          history[0] = { role: "system", content: systemPrompt(memory) };
          out("Noted, locally.");
          continue;
        }
        case "memory":
          out(memory.length ? memory.map((f) => `- ${f}`).join("\n") : "(nothing remembered yet)");
          continue;
        case "forget":
          saveMemory([]);
          memory.length = 0;
          history[0] = { role: "system", content: systemPrompt(memory) };
          out("Local memory cleared.");
          continue;
        case "offline":
          out(
            `${api.id}: ${isLoopback(api.url) ? "loopback only — no internet needed" : `${api.url} is remote (--allow-cloud given)`}`,
          );
          out("Only this CLI is described; the web app has its own brain settings.");
          continue;
        default:
          out(`unknown command /${cmd} — try /help`);
          continue;
      }
    }

    // ---- offline intents first, so something always answers ----
    const quick = offlineIntent(line);
    if (quick) {
      out(`JARVIS: ${quick}\n`);
      history.push({ role: "user", content: line }, { role: "assistant", content: quick });
      continue;
    }

    if (!probeResult.ok) {
      out(
        "JARVIS: I have no local model to think with — start Ollama or LM Studio, then set a model with 'jarvis apis set <id> --model <name>'.\n",
      );
      continue;
    }

    history.push({ role: "user", content: line });
    try {
      const reply = await complete(api, history.slice(-21));
      history.push({ role: "assistant", content: reply });
      out(`JARVIS: ${reply}\n`);
    } catch (e) {
      history.pop();
      out(`JARVIS: the model didn't answer (${e instanceof Error ? e.message : "error"}).\n`);
    }
  }

  rl.close();
  return 0;
}

async function askOnce(text: string, allowCloud: boolean) {
  const file = loadApis();
  const api = pickApi(file);
  if (!isLoopback(api.url) && !allowCloud) {
    fail(
      `'${api.id}' points at ${api.url} — not loopback, so this would leave the machine. Pass --allow-cloud if that's intended.`,
    );
  }
  const quick = offlineIntent(text);
  if (quick) {
    out(quick);
    return 0;
  }
  const probeResult = await probe(api);
  if (!probeResult.ok) {
    fail(
      `no local model answering at ${api.url} (${probeResult.error ?? "unreachable"}). Start Ollama/LM Studio and set a model with 'jarvis apis set <id> --model <name>'.`,
    );
  }
  const memory = loadMemory();
  try {
    out(await complete(api, [
      { role: "system", content: systemPrompt(memory) },
      { role: "user", content: text },
    ]));
  } catch (e) {
    fail(`the model didn't answer (${e instanceof Error ? e.message : "error"}).`);
  }
  return 0;
}

// ---------------------------------------------------------------- apis command

async function apisCommand(rest: string[], allowCloud: boolean) {
  const sub = rest[0] ?? "list";

  if (sub === "list") {
    const file = loadApis();
    out(`config: ${APIS_FILE}`);
    for (const a of file.apis) {
      out(`${a.id === file.active ? "*" : " "} ${describeApi(a)}`);
    }
    const remote = file.apis.filter((a) => !isLoopback(a.url));
    if (remote.length > 0) {
      out(`\n! ${remote.length} endpoint(s) are remote — those calls leave this machine.`);
    }
    return 0;
  }

  if (sub === "set") {
    const id = rest[1];
    if (!id) fail("usage: jarvis apis set <id> [--url URL] [--key KEY] [--model NAME] [--provider ollama|openai]");
    const flag = (name: string): string | undefined => {
      const i = rest.indexOf(`--${name}`);
      return i >= 0 ? rest[i + 1] : undefined;
    };
    const file = loadApis();
    const existing = file.apis.find((a) => a.id === id);
    const url = flag("url") ?? existing?.url;
    if (!url) fail("a new API needs --url (e.g. http://127.0.0.1:1234)");
    if (!isLoopback(url) && !allowCloud) {
      fail(`${url} is not loopback — offline-only by default. Add --allow-cloud to allow it.`);
    }
    const providerRaw = flag("provider") ?? existing?.provider ?? "openai";
    if (providerRaw !== "ollama" && providerRaw !== "openai") {
      fail("--provider must be 'ollama' or 'openai'");
    }
    const entry: ApiEntry = {
      id,
      label: existing?.label ?? id,
      provider: providerRaw,
      url: normalizeUrl(url),
      model: flag("model") ?? existing?.model ?? "",
      key: flag("key") ?? existing?.key ?? "",
    };
    if (existing) Object.assign(existing, entry);
    else file.apis.push(entry);
    saveApis(file);
    out(`saved ${id} → ${entry.url}${entry.model ? ` · ${entry.model}` : ""} (key ${maskKey(entry.key)})`);

    const result = await probe(entry);
    if (result.ok) {
      out(`reachable — ${result.models.length} model(s)${entry.model ? "" : `: ${result.models.slice(0, 8).join(", ") || "none advertised"}`}`);
    } else {
      out(`not reachable right now (${result.error ?? "unreachable"}) — saved anyway.`);
    }
    return 0;
  }

  if (sub === "use") {
    const id = rest[1];
    if (!id) fail("usage: jarvis apis use <id>");
    const file = loadApis();
    if (!file.apis.some((a) => a.id === id)) fail(`unknown API '${id}'`);
    file.active = id;
    saveApis(file);
    out(`active API → ${id}`);
    return 0;
  }

  if (sub === "reset") {
    const id = rest[1];
    const file = loadApis();
    if (id) {
      const idx = file.apis.findIndex((a) => a.id === id);
      if (idx < 0) fail(`unknown API '${id}'`);
      const seeded = DEFAULT_APIS.find((a) => a.id === id);
      if (seeded) file.apis[idx] = { ...seeded };
      else file.apis.splice(idx, 1);
    } else {
      file.apis = DEFAULT_APIS.map((a) => ({ ...a }));
    }
    if (!file.apis.some((a) => a.id === file.active)) file.active = file.apis[0]?.id ?? "ollama";
    saveApis(file);
    out(id ? `reset ${id}` : "reset all APIs to the local defaults");
    return 0;
  }

  fail(`unknown subcommand '${sub}' — try: list, set, use, reset`);
}

// ---------------------------------------------------------------- doctor

async function doctor(allowCloud: boolean) {
  let problems = 0;
  const check = (label: string, ok: boolean, detail = "") => {
    if (!ok) problems += 1;
    out(`${ok ? "✓" : "✗"} ${label}${detail ? ` — ${detail}` : ""}`);
  };

  out("JARVIS offline doctor\n");

  const bunVersion = process.versions.bun ?? "";
  check("bun", Boolean(bunVersion), bunVersion ? `v${bunVersion}` : "not running under bun");

  const git = spawnSync("git", ["rev-parse", "--is-inside-work-tree"], { cwd: ROOT, encoding: "utf8" });
  check("git repo", git.status === 0, git.status === 0 ? ROOT : "not a git checkout");

  const py = spawnSync("python3", ["--version"], { encoding: "utf8" });
  check(
    "python3 (optional: sidecar / PyInstaller shell)",
    py.status === 0,
    py.status === 0 ? (py.stdout || py.stderr).trim() : "not on PATH",
  );

  check(
    "web UI built (dist/)",
    existsSync(join(ROOT, "dist", "index.html")),
    existsSync(join(ROOT, "dist", "index.html")) ? "present" : "run 'bun run build' or 'jarvis pull'",
  );

  const file = loadApis();
  out("\nlocal model servers:");
  // Probe concurrently: three dead ports used to cost three full timeouts.
  const results = await mapLimit(file.apis, 4, probe);
  for (const [i, api] of file.apis.entries()) {
    const result = results[i]!;
    const scope = isLoopback(api.url) ? "loopback" : "REMOTE";
    const detail = result.ok
      ? `${result.models.length} model(s)${api.model ? ` · using ${api.model}` : " · no model chosen"}`
      : (result.error ?? "unreachable");
    out(`${result.ok ? "✓" : "·"} ${api.id.padEnd(10)} ${scope.padEnd(7)} ${api.url} — ${detail}`);
  }

  const remote = file.apis.filter((a) => !isLoopback(a.url));
  if (remote.length > 0 && !allowCloud) {
    out(`\n! ${remote.length} API endpoint(s) point off-machine — the CLI refuses them without --allow-cloud.`);
  }

  out(
    `\nmode: ${remote.length === 0 ? "100% offline (all endpoints loopback)" : "mixed — some endpoints are remote"}`,
  );
  if (problems > 0) {
    out(`\n${problems} check(s) failed — see above.`);
    return 1;
  }
  out("\nEverything needed for offline chat is in place.");
  return 0;
}

// ---------------------------------------------------------------- pull

function sh(cmd: string[], inherit = false) {
  const result = spawnSync(cmd[0]!, cmd.slice(1), {
    cwd: ROOT,
    stdio: inherit ? "inherit" : "pipe",
    encoding: "utf8",
  });
  return {
    ok: result.status === 0,
    stdout: (result.stdout ?? "").trim(),
    stderr: (result.stderr ?? "").trim(),
  };
}

async function pull(rest: string[]) {
  const skipInstall = rest.includes("--no-install");
  const skipBuild = rest.includes("--no-build");
  const dryRun = rest.includes("--check");

  if (!sh(["git", "rev-parse", "--is-inside-work-tree"]).ok) {
    fail(`not a git checkout: ${ROOT}`);
  }

  const branch = sh(["git", "rev-parse", "--abbrev-ref", "HEAD"]).stdout || "(detached)";
  const dirty = sh(["git", "status", "--porcelain"]).stdout;
  if (dirty && !dryRun) {
    fail(
      "uncommitted changes present — refusing to pull over them. Commit/stash first:\n" +
        dirty
          .split("\n")
          .slice(0, 10)
          .map((l) => `  ${l}`)
          .join("\n"),
    );
  }

  out(`branch ${branch} · fetching…`);
  const fetched = sh(["git", "fetch", "--prune"]);
  if (!fetched.ok) fail(`git fetch failed: ${fetched.stderr || fetched.stdout}`);

  const behind = Number(sh(["git", "rev-list", "--count", "HEAD..@{u}"]).stdout || "0");
  if (!Number.isFinite(behind) || behind === 0) {
    out("already up to date.");
    return 0;
  }

  const incoming = sh(["git", "log", "--oneline", `HEAD..@{u}`]).stdout;
  out(`\n${behind} new commit(s):\n${incoming}`);

  if (dryRun) {
    out("\n(--check) nothing applied.");
    return 0;
  }

  out("\npulling (fast-forward only)…");
  if (!sh(["git", "pull", "--ff-only"], true).ok) {
    fail("git pull failed — resolve manually (branch diverged?). Nothing was forced.");
  }

  const head = sh(["git", "log", "--oneline", "-1"]).stdout;
  out(`\nnow at ${head}`);

  if (!skipInstall) {
    out("\ninstalling dependencies (lockfile unchanged)…");
    if (!sh(["bun", "install", "--frozen-lockfile"], true).ok) {
      fail("bun install failed — the app was updated but its dependencies are not installed.");
    }
  }

  if (!skipBuild) {
    out("\nbuilding the web UI…");
    if (!sh(["bun", "run", "build"], true).ok) {
      fail("build failed — see the output above.");
    }
    out("\nbuilt. Local APIs in .jarvis/apis.json were left untouched.");
  }

  out("\npull complete.");
  return 0;
}

// ---------------------------------------------------------------- dispatch

function usage() {
  out(`JARVIS — offline CLI

  bun run jarvis                        chat in the terminal (fully offline)
  bun run jarvis ask "<question>"       one-shot answer
  bun run jarvis apis [list]            list local API endpoints + active model
  bun run jarvis apis set <id> --url <url> [--model <name>] [--key <k>] [--provider ollama|openai]
  bun run jarvis apis use <id>          switch the active endpoint
  bun run jarvis apis reset [id]        back to the loopback defaults
  bun run jarvis doctor                 check what this machine can do offline
  bun run jarvis pull [--check] [--no-install] [--no-build]
                                        git pull --ff-only, install, build

Offline by design: endpoints must be loopback unless you pass --allow-cloud.
Config: ${APIS_FILE}  ·  memory: ${MEMORY_FILE}  ·  root: ${ROOT}`);
}

async function main(argv: string[]): Promise<number> {
  const allowCloud = argv.includes("--allow-cloud");
  const args = argv.filter((a) => a !== "--allow-cloud");
  const command = args[0] ?? "chat";
  const rest = args.slice(1);

  switch (command) {
    case "chat":
      return chatSession(allowCloud);
    case "ask": {
      const text = rest.join(" ").trim();
      if (!text) fail('usage: jarvis ask "<question>"');
      return askOnce(text, allowCloud);
    }
    case "apis":
      return apisCommand(rest, allowCloud);
    case "doctor":
      return doctor(allowCloud);
    case "pull":
      return pull(rest);
    case "help":
    case "--help":
    case "-h":
      usage();
      return 0;
    case "version":
    case "--version":
      out("jarvis cli 1.0.0");
      return 0;
    default:
      usage();
      fail(`unknown command '${command}'`, 2);
  }
}

if (import.meta.main) {
  main(process.argv.slice(2))
    .then((code) => process.exit(code))
    .catch((e: unknown) => fail(e instanceof Error ? e.message : String(e)));
}
