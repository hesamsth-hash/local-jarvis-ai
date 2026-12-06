// Desktop filesystem backend — the native app reads and writes the real disk.
//
// The browser build can only touch a folder the user hands over through the
// folder picker, and WebView2 has no picker at all, so the desktop app used to
// have no file access. This backend drives Windows through PowerShell instead:
// any path the user can reach, no picker, no sandbox copy. Deletes go into a
// real trash folder so undo still works.

import { desktopCapture } from "./desktop-bridge";
import type { FsBackend } from "./fs-tools";
import type { FsEntryView } from "./types";

const TRASH_DIR = "Join-Path $env:LOCALAPPDATA 'jarvis\\trash'";

/** Single-quoted PowerShell string: the only quoting that survives cmd. */
function psQuote(value: string): string {
  return `'${value.replace(/'/g, "''")}'`;
}

/**
 * Path expression. Absolute Windows paths ("C:\Users", "\\server\share") pass
 * through untouched; anything else is resolved against the user's home folder,
 * so the workspace starts somewhere sensible but the whole disk stays open.
 */
function pathExpr(rel: string): string {
  const clean = rel.replace(/^[/\\]+/, "");
  if (/^[A-Za-z]:[\\/]/.test(clean) || clean.startsWith("\\\\")) {
    return psQuote(clean);
  }
  if (!clean) return "$env:USERPROFILE";
  return `(Join-Path $env:USERPROFILE ${psQuote(clean)})`;
}

export function desktopFsSupported(): boolean {
  return (
    typeof window !== "undefined" &&
    !!(window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__
  );
}

/** Wrap a PowerShell snippet in a shell call that cmd.exe will not mangle. */
async function ps(script: string, timeoutMs = 20000): Promise<string> {
  const line = `powershell -NoProfile -ExecutionPolicy Bypass -Command "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $ErrorActionPreference='Stop'; ${script}"`;
  const r = await desktopCapture(line, timeoutMs);
  if (!r) throw new Error("Native shell unavailable — open the desktop app.");
  if (!r.ok) {
    const detail = (r.stderr || r.stdout).trim();
    throw new Error(detail || "The shell command failed.");
  }
  return r.stdout;
}

function toBase64(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let binary = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return btoa(binary);
}

function fromBase64(b64: string): Uint8Array<ArrayBuffer> {
  const binary = atob(b64.replace(/\s+/g, ""));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/**
 * Write bytes to a path. Small files go through a single command; larger ones
 * have their base64 appended to a temp file first, because cmd.exe caps a
 * command line at ~8k characters.
 */
async function writeBytes(rel: string, bytes: Uint8Array<ArrayBuffer>): Promise<void> {
  const target = pathExpr(rel);
  let binary = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  const b64 = btoa(binary);
  const parent = `New-Item -ItemType Directory -Force -Path (Split-Path -Parent ${target}) | Out-Null; `;
  if (b64.length <= 6000) {
    await ps(
      `${parent}$b=[Convert]::FromBase64String(${psQuote(b64)}); [IO.File]::WriteAllBytes(${target}, $b)`,
    );
    return;
  }
  const tmp = `${psQuote(`${rel}.b64tmp`)}`;
  await ps(`${parent}Set-Content -LiteralPath ${tmp} -Value '' -NoNewline`);
  for (let i = 0; i < b64.length; i += 6000) {
    await ps(
      `Add-Content -LiteralPath ${tmp} -Value ${psQuote(b64.slice(i, i + 6000))} -NoNewline`,
    );
  }
  await ps(
    `$b=[Convert]::FromBase64String((Get-Content -LiteralPath ${tmp} -Raw)); [IO.File]::WriteAllBytes(${target}, $b); Remove-Item -LiteralPath ${tmp} -Force`,
  );
}

interface PsEntry {
  n: string;
  d: boolean;
  s: number;
  m: string;
}

export const desktopFs: FsBackend = {
  name: () => "This PC",

  async listDir(path) {
    const target = pathExpr(path);
    const out = await ps(
      `$p=${target}; if (-not (Test-Path -LiteralPath $p)) { 'JARVIS_MISSING'; exit }; ` +
        `Get-ChildItem -LiteralPath $p -Force | ForEach-Object { ` +
        `$isDir=[bool]$_.PSIsContainer; $size=[int64]0; if (-not $isDir) { $size=$_.Length }; ` +
        `[pscustomobject]@{ n=$_.Name; d=$isDir; s=$size; m=$_.LastWriteTime.ToString('o') } } | ConvertTo-Json -Compress`,
    );
    if (out.includes("JARVIS_MISSING")) {
      throw new Error(`Cannot open ${path || "the home folder"} — it doesn't exist.`);
    }
    const text = out.trim();
    if (!text) return { path, entries: [] };
    let parsed: PsEntry | PsEntry[];
    try {
      parsed = JSON.parse(text) as PsEntry | PsEntry[];
    } catch {
      throw new Error("Could not read that folder.");
    }
    const rows = Array.isArray(parsed) ? parsed : [parsed];
    const entries: FsEntryView[] = rows
      .filter((row) => row?.n)
      .map(
        (row): FsEntryView => ({
          name: row.n,
          kind: row.d ? "directory" : "file",
          size: row.d ? null : Number(row.s) || 0,
          modified: row.m ? Date.parse(row.m) : null,
        }),
      )
      .sort((a, b) => {
        if (a.kind !== b.kind) return a.kind === "directory" ? -1 : 1;
        return a.name.localeCompare(b.name);
      });
    return { path, entries };
  },

  async readFile(path) {
    return await ps(`[IO.File]::ReadAllText(${pathExpr(path)}, [Text.Encoding]::UTF8)`);
  },

  async writeFile(path, content) {
    await writeBytes(path, new TextEncoder().encode(content) as Uint8Array<ArrayBuffer>);
    return `Wrote ${content.length} characters to ${path}`;
  },

  async makeDir(path) {
    await ps(`New-Item -ItemType Directory -Force -Path ${pathExpr(path)} | Out-Null`);
    return `Created folder ${path}`;
  },

  async renamePath(from, to) {
    await ps(
      `New-Item -ItemType Directory -Force -Path (Split-Path -Parent ${pathExpr(to)}) | Out-Null; ` +
        `Move-Item -LiteralPath ${pathExpr(from)} -Destination ${pathExpr(to)} -Force`,
    );
    return `Renamed ${from} → ${to}`;
  },

  async movePath(from, toDir) {
    const name = from.split(/[\\/]+/).pop() ?? from;
    const to = `${toDir.replace(/[/\\]+$/, "")}/${name}`;
    await ps(
      `New-Item -ItemType Directory -Force -Path ${pathExpr(toDir)} | Out-Null; ` +
        `Move-Item -LiteralPath ${pathExpr(from)} -Destination ${pathExpr(to)} -Force`,
    );
    return `Moved ${name} to ${toDir}`;
  },

  async deletePath(path) {
    return (await this.deletePathWithUndo!(path)).message;
  },

  /** Move into %LOCALAPPDATA%\jarvis\trash so "undo" can put it back. */
  async deletePathWithUndo(path) {
    const base = path.split(/[\\/]+/).filter(Boolean).pop() ?? "deleted";
    const trashName = `${base}.${Date.now().toString(36)}`;
    await ps(
      `$t=${TRASH_DIR}; New-Item -ItemType Directory -Force -Path $t | Out-Null; ` +
        `Move-Item -LiteralPath ${pathExpr(path)} -Destination (Join-Path $t ${psQuote(trashName)}) -Force`,
    );
    return { message: `Deleted ${path} (backup kept in the JARVIS trash)`, trashName };
  },

  async restoreDeleted(trashName, targetPath) {
    if (!trashName || /[\\/]/.test(trashName)) {
      throw new Error("That backup name is not valid.");
    }
    await ps(
      `$src=Join-Path ${TRASH_DIR} ${psQuote(trashName)}; ` +
        `$dest=${pathExpr(targetPath)}; ` +
        `New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dest) | Out-Null; ` +
        `Move-Item -LiteralPath $src -Destination $dest -Force`,
    );
    return `Restored ${targetPath}`;
  },

  async restoreLastDeleted() {
    const out = await ps(
      `$t=${TRASH_DIR}; if (-not (Test-Path -LiteralPath $t)) { 'JARVIS_EMPTY'; exit }; ` +
        `Get-ChildItem -LiteralPath $t -Force | Sort-Object LastWriteTime -Descending | Select-Object -First 1 -ExpandProperty Name`,
    );
    const latest = out.trim();
    if (!latest || latest === "JARVIS_EMPTY") return "Trash is empty — nothing to restore.";
    await ps(
      `$src=Join-Path ${TRASH_DIR} ${psQuote(latest)}; $dest=Join-Path $env:USERPROFILE ${psQuote(latest.replace(/\.[a-z0-9]+$/i, ""))}; ` +
        `Move-Item -LiteralPath $src -Destination $dest -Force`,
    );
    return `Restored ${latest.replace(/\.[a-z0-9]+$/i, "")}`;
  },

  async exists(path) {
    const out = await ps(
      `if (Test-Path -LiteralPath ${pathExpr(path)}) { 'Y' } else { 'N' }`,
    );
    return out.includes("Y");
  },

  async readFileBytes(path) {
    const b64 = await ps(`[Convert]::ToBase64String([IO.File]::ReadAllBytes(${pathExpr(path)}))`);
    return fromBase64(b64);
  },

  async writeFileBytes(path, bytes) {
    await writeBytes(path, bytes);
    return `Wrote ${bytes.length} bytes to ${path}`;
  },
};
