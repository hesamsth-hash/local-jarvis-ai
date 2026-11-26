# JARVIS — Offline CLI

A terminal-first workflow for the same assistant. No browser, no build step to
launch, and **no cloud calls**: every model endpoint must be loopback
(`localhost` / `127.0.0.1`) unless you explicitly pass `--allow-cloud`.

```bash
bun run jarvis                    # chat in the terminal
bun run jarvis ask "what's the date?"
bun run jarvis doctor             # what this machine can do offline
bun run jarvis pull               # update: git pull --ff-only + install + build
```

## Chat

Works completely offline with a model server on your machine:

```bash
ollama serve                                  # http://127.0.0.1:11434
ollama pull qwen2.5                           # any model you like
bun run jarvis apis set ollama --model qwen2.5
bun run jarvis                                # → offline REPL
```

LM Studio / llama.cpp / KoboldCpp work too — they speak the OpenAI-compatible
API:

```bash
bun run jarvis apis set lmstudio --url http://127.0.0.1:1234 --model qwen2.5-7b-instruct
bun run jarvis apis set llamacpp --url http://127.0.0.1:8080 --provider openai
```

In-session commands: `/apis`, `/use <id>`, `/model <name>`, `/remember <fact>`,
`/memory`, `/forget`, `/offline`, `/help`, `/exit`.

Time, date and greetings are answered without any model, so the CLI is useful
even before a server is running.

## APIs (endpoints, keys, models)

`bun run jarvis apis` prints every endpoint, the active one, the model and a
**masked** key. Keys are stored with owner-only permissions in
`.jarvis/apis.json` (gitignored) and are never echoed in full.

```bash
bun run jarvis apis set <id> --url <loopback-url> [--model <name>] [--key <k>]
bun run jarvis apis use <id>
bun run jarvis apis reset [id]
```

A key is optional and only sent when set — useful for local gateways
(self-hosted vLLM, LiteLLM, FreeLLMAPI) that want a bearer token.

## Pull (`update the app`)

```bash
bun run jarvis pull              # fast-forward only, then install + build
bun run jarvis pull --check      # show incoming commits, change nothing
bun run jarvis pull --no-build   # code + deps only
```

It refuses to run over uncommitted changes rather than risk your work, never
forces a diverged branch, and leaves `.jarvis/` (your local APIs, keys and
memory) untouched.

## Isolation

This folder imports nothing from `src/`. Delete `cli/` and the web app, PWA,
Android build and both Windows builds are exactly as they were.
