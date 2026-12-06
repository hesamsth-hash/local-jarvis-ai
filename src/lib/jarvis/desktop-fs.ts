// Desktop filesystem backend — the native app reads and writes the real disk.
//
// The browser build can only touch a folder the user hands over through the
// folder picker, and WebView2 has no picker at all, so the desktop app used to
// have no file access. This backend drives Windows through PowerShell instead:
// any path the user can reach, no picker, no sandbox copy. Deletes go into a
// real trash folder (with the original path recorded) so undo still works.
//
// Everything here fails loudly and safely: no PowerShell, a missing file, a
// locked file or a timeout each raise a message the console can show, and a
// delete that did not happen never reports success.

import { desktopCapture, type CaptureOutput } from "./desktop-bridge";
import type { FsBackend } from "./fs-tools";
import type { FsEntryView } from "./types";

// Parenthesised: these are spliced into larger expressions
// (`Join-Path ${TRASH_DIR} 'name'`), and an unparenthesised command there reads
// as extra positional arguments to the outer Join-Path.
const TRASH_DIR = "(Join-Path $env:LOCALAPPDATA 'jarvis\\trash')";
const TRASH_META = "(Join-Path $env:LOCALAPPDATA 'jarvis\\trash-meta')";

const PS_EXE = "powershell";
/** No spaces in the path, so the whole command line stays unquoted. */
const PS_EXE_FALLBACK =
  "%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe";

const NATIVE_DOWN =
  "The native shell didn't answer — JARVIS is running in a browser, or the desktop bridge is unavailable.";

const NO_POWERSHELL =
  "PowerShell isn't available on this PC, so JARVIS can't touch the disk. Repair Windows PowerShell (it ships with Windows) and reopen JARVIS.";

/**
 * cmd.exe caps a command line at 8191 characters and -EncodedCommand expands
 * the script to base64 of UTF-16 (~2.7x), so payloads carried inline stay well
 * under 3000 characters of script.
 */
const INLINE_WRITE_MAX = 2400;
const WRITE_CHUNK = 2400;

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

function tempExpr(): string {
  const name = `jarvis-${Date.now().toString(36)}-${Math.random()
    .toString(36)
    .slice(2, 8)}.b64`;
  return `(Join-Path $env:TEMP ${psQuote(name)})`;
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return btoa(binary);
}

function utf16Base64(text: string): string {
  const bytes = new Uint8Array(text.length * 2);
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i);
    bytes[i * 2] = code & 0xff;
    bytes[i * 2 + 1] = code >>> 8;
  }
  return bytesToBase64(bytes);
}

const PS_PRELUDE =
  "[Console]::OutputEncoding=[Text.Encoding]::UTF8; " +
  "$ProgressPreference='SilentlyContinue'; " +
  "$ErrorActionPreference='Stop'; $ConfirmPreference='None'; ";

/**
 * Build the shell line. The script travels base64-encoded (-EncodedCommand) so
 * cmd.exe never parses it: a path containing `%`, `&` or a quote can't be
 * expanded or split before PowerShell sees it, and the line has no quotes of
 * its own for the Rust side to re-quote.
 */
function commandLine(exe: string, script: string): string {
  return `${exe} -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand ${utf16Base64(
    PS_PRELUDE + script,
  )}`;
}

function looksLikeMissingShell(r: CaptureOutput): boolean {
  const text = `${r.stderr}\n${r.stdout}`;
  return /9009|'powershell' is not recognized|not recognized as an internal or external command/i.test(
    text,
  );
}

/**
 * PowerShell writes its error stream back as CLIXML when it is redirected, so
 * a failure arrives as `#< CLIXML …<S S="Error">real message</S>` rather than
 * the message. Pull the readable part out.
 */
function cleanShellText(text: string): string {
  if (!text.includes("#< CLIXML")) return text;
  const parts = [...text.matchAll(/<S S="Error">([\s\S]*?)<\/S>/g)].map(
    (m) => m[1] ?? "",
  );
  return (parts.length ? parts.join("") : text)
    .replace(/_x([0-9A-Fa-f]{4})_/g, (_, hex: string) =>
      String.fromCharCode(parseInt(hex, 16)),
    )
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&amp;/g, "&");
}

function explainFailure(r: CaptureOutput): string {
  const detail = cleanShellText(r.stderr || r.stdout).trim();
  if (/timed out after/i.test(detail)) {
    return "Windows didn't finish that file command in time, so it was stopped. Nothing else was touched.";
  }
  if (/couldn't start the shell/i.test(detail)) return NO_POWERSHELL;
  if (!detail) return `The file command failed (exit code ${r.code}).`;
  const first =
    detail
      .split(/\r?\n/)
      .map((line) => line.trim())
      .find((line) => line.length > 0) ?? detail;
  return first.slice(0, 400);
}

/** Set once the shell is known to be missing, so every later call fails fast. */
let shellDown: string | null = null;

async function ps(script: string, timeoutMs = 20000): Promise<string> {
  if (shellDown) throw new Error(shellDown);
  let r = await desktopCapture(commandLine(PS_EXE, script), timeoutMs);
  if (!r) throw new Error(NATIVE_DOWN);
  if (!r.ok && looksLikeMissingShell(r)) {
    // PATH lost PowerShell (locked-down machine): try the absolute path once.
    const alt = await desktopCapture(
      commandLine(PS_EXE_FALLBACK, script),
      timeoutMs,
    );
    if (alt?.ok) {
      r = alt;
    } else {
      shellDown = NO_POWERSHELL;
      throw new Error(NO_POWERSHELL);
    }
  }
  if (!r.ok) throw new Error(explainFailure(r));
  return r.stdout;
}

export function desktopFsSupported(): boolean {
  if (typeof window === "undefined") return false;
  if (!(window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
    return false;
  }
  // The whole backend is PowerShell, so it is Windows-only by construction.
  return /windows/i.test(navigator.userAgent ?? "");
}

/** Why the desktop filesystem is unavailable, when it isn't. */
export function desktopFsIssue(): string | null {
  return shellDown;
}

let readyProbe: Promise<boolean> | null = null;

/**
 * Ask Windows once whether PowerShell can actually run before the console
 * claims the disk. Without this the app would swap in this backend and show an
 * empty folder with no explanation.
 */
export function desktopFsReady(): Promise<boolean> {
  if (!desktopFsSupported()) return Promise.resolve(false);
  if (readyProbe) return readyProbe;
  readyProbe = (async () => {
    const probe = "$null=[Console]::OutputEncoding; 'JARVIS_PS_OK'";
    const first = await desktopCapture(commandLine(PS_EXE, probe), 8000);
    if (!first) {
      shellDown = NATIVE_DOWN;
      return false;
    }
    if (first.ok && first.stdout.includes("JARVIS_PS_OK")) return true;
    if (looksLikeMissingShell(first)) {
      const alt = await desktopCapture(
        commandLine(PS_EXE_FALLBACK, probe),
        8000,
      );
      if (alt?.ok && alt.stdout.includes("JARVIS_PS_OK")) return true;
      shellDown = NO_POWERSHELL;
      return false;
    }
    shellDown = explainFailure(first);
    return false;
  })();
  return readyProbe;
}

function toBase64(text: string): string {
  return bytesToBase64(new TextEncoder().encode(text));
}

function fromBase64(b64: string): Uint8Array<ArrayBuffer> {
  const binary = atob(b64.replace(/\s+/g, ""));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/**
 * Write bytes to a path. Small files go through a single command; larger ones
 * have their base64 appended to a temp file in %TEMP% first, because a Windows
 * command line is capped at ~8k characters.
 */
async function writeBytes(
  rel: string,
  bytes: Uint8Array<ArrayBuffer>,
): Promise<void> {
  const target = pathExpr(rel);
  const b64 = bytesToBase64(bytes);
  const ensureParent =
    `New-Item -ItemType Directory -Force -Path (Split-Path -Parent ${target}) | Out-Null; `;
  if (b64.length <= INLINE_WRITE_MAX) {
    await ps(
      `${ensureParent}$b=[Convert]::FromBase64String(${psQuote(b64)}); [IO.File]::WriteAllBytes(${target}, $b)`,
    );
    return;
  }
  const tmp = tempExpr();
  await ps(`${ensureParent}[IO.File]::WriteAllText(${tmp}, '')`);
  try {
    for (let i = 0; i < b64.length; i += WRITE_CHUNK) {
      await ps(
        `Add-Content -LiteralPath ${tmp} -Value ${psQuote(
          b64.slice(i, i + WRITE_CHUNK),
        )} -NoNewline`,
      );
    }
    await ps(
      `$b=[Convert]::FromBase64String([IO.File]::ReadAllText(${tmp})); [IO.File]::WriteAllBytes(${target}, $b)`,
    );
  } finally {
    // Never leave a half-written payload behind, even when a chunk failed.
    await ps(
      `Remove-Item -LiteralPath ${tmp} -Force -ErrorAction SilentlyContinue`,
    ).catch(() => undefined);
  }
}

interface PsEntry {
  n: string;
  d: boolean;
  s: number;
  m: string;
}

function markerLine(out: string, marker: string): boolean {
  return out.split(/\r?\n/).some((line) => line.trim() === marker);
}

export const desktopFs: FsBackend = {
  name: () => "This PC",

  async listDir(path) {
    const target = pathExpr(path);
    const out = await ps(
      `$p=${target}; if (-not (Test-Path -LiteralPath $p)) { 'JARVIS_MISSING'; exit }; ` +
        `if (-not (Test-Path -LiteralPath $p -PathType Container)) { 'JARVIS_NOTDIR'; exit }; ` +
        `Get-ChildItem -LiteralPath $p -Force | ForEach-Object { ` +
        `$isDir=[bool]$_.PSIsContainer; $size=[int64]0; if (-not $isDir) { $size=$_.Length }; ` +
        `[pscustomobject]@{ n=$_.Name; d=$isDir; s=$size; m=$_.LastWriteTime.ToString('o') } } | ConvertTo-Json -Compress`,
    );
    if (markerLine(out, "JARVIS_MISSING")) {
      throw new Error(`Cannot open ${path || "the home folder"} — it doesn't exist.`);
    }
    if (markerLine(out, "JARVIS_NOTDIR")) {
      throw new Error(`${path} is a file, not a folder.`);
    }
    const text = out.trim();
    if (!text) return { path, entries: [] };
    let parsed: PsEntry | PsEntry[];
    try {
      parsed = JSON.parse(text) as PsEntry | PsEntry[];
    } catch {
      throw new Error(`Could not read the listing for ${path || "the home folder"}.`);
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
    // [Console]::Out.Write, not the pipeline: PowerShell appends a newline to
    // pipeline output, which would silently add a line to every file it reads.
    return await ps(
      `[Console]::Out.Write([IO.File]::ReadAllText(${pathExpr(path)}, [Text.Encoding]::UTF8)); ` +
        `[Console]::Out.Flush()`,
    );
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

  /**
   * Move into %LOCALAPPDATA%\jarvis\trash so "undo" can put it back. The
   * original full path is recorded next to the backup, because undo cannot
   * recover it from the trash entry alone.
   */
  async deletePathWithUndo(path) {
    const base = path.split(/[\\/]+/).filter(Boolean).pop() ?? "deleted";
    const trashName = `${base}.${Date.now().toString(36)}${Math.random()
      .toString(36)
      .slice(2, 5)}`;
    const out = await ps(
      `$src=${pathExpr(path)}; if (-not (Test-Path -LiteralPath $src)) { 'JARVIS_MISSING'; exit }; ` +
        `$t=${TRASH_DIR}; $m=${TRASH_META}; New-Item -ItemType Directory -Force -Path $t,$m | Out-Null; ` +
        `$full=(Resolve-Path -LiteralPath $src).ProviderPath; ` +
        `Move-Item -LiteralPath $src -Destination (Join-Path $t ${psQuote(trashName)}); ` +
        `[IO.File]::WriteAllText((Join-Path $m ${psQuote(`${trashName}.path`)}), $full); 'JARVIS_OK'`,
    );
    if (markerLine(out, "JARVIS_MISSING")) {
      throw new Error(`Nothing to delete at ${path} — it isn't there.`);
    }
    if (!markerLine(out, "JARVIS_OK")) {
      throw new Error(`Could not move ${path} to the JARVIS trash.`);
    }
    return { message: `Deleted ${path} (backup kept in the JARVIS trash)`, trashName };
  },

  /** Restore ONE named trash entry to the path it was deleted from. */
  async restoreDeleted(trashName, targetPath) {
    if (!trashName || /[\\/]/.test(trashName)) {
      throw new Error("That backup name is not valid.");
    }
    const out = await ps(
      `$src=Join-Path ${TRASH_DIR} ${psQuote(trashName)}; ` +
        `if (-not (Test-Path -LiteralPath $src)) { 'JARVIS_MISSING'; exit }; ` +
        `$dest=${pathExpr(targetPath)}; ` +
        `if (Test-Path -LiteralPath $dest) { 'JARVIS_EXISTS'; exit }; ` +
        `New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dest) | Out-Null; ` +
        `Move-Item -LiteralPath $src -Destination $dest; ` +
        `Remove-Item -LiteralPath (Join-Path ${TRASH_META} ${psQuote(`${trashName}.path`)}) -Force -ErrorAction SilentlyContinue; ` +
        `'JARVIS_OK'`,
    );
    if (markerLine(out, "JARVIS_MISSING")) {
      throw new Error(
        `That backup (${trashName}) is gone — nothing to restore.`,
      );
    }
    if (markerLine(out, "JARVIS_EXISTS")) {
      throw new Error(
        `${targetPath} already exists, so the backup was left in the JARVIS trash.`,
      );
    }
    if (!markerLine(out, "JARVIS_OK")) {
      throw new Error(`Could not restore ${targetPath}.`);
    }
    return `Restored ${targetPath}`;
  },

  async restoreLastDeleted() {
    const out = await ps(
      `$t=${TRASH_DIR}; if (-not (Test-Path -LiteralPath $t)) { 'JARVIS_EMPTY'; exit }; ` +
        `$item=Get-ChildItem -LiteralPath $t -Force | Sort-Object LastWriteTime -Descending | Select-Object -First 1; ` +
        `if (-not $item) { 'JARVIS_EMPTY'; exit }; 'JARVIS_NAME:' + $item.Name`,
    );
    const name =
      out
        .split(/\r?\n/)
        .map((line) => line.trim())
        .find((line) => line.startsWith("JARVIS_NAME:"))
        ?.slice("JARVIS_NAME:".length)
        .trim() ?? "";
    if (!name) return "Trash is empty — nothing to restore.";

    const original = (
      await ps(
        `$p=Join-Path ${TRASH_META} ${psQuote(`${name}.path`)}; ` +
          `if (Test-Path -LiteralPath $p) { [IO.File]::ReadAllText($p) } else { 'JARVIS_NOPATH' }`,
      )
    ).trim();

    if (!original || original === "JARVIS_NOPATH") {
      // Backup from an older build with no recorded path: home folder is the
      // best guess, and the message says so instead of pretending.
      const home = (await ps("$env:USERPROFILE")).trim();
      const guess = name.replace(/\.[a-z0-9]{2,8}$/i, "");
      if (!home) throw new Error("Couldn't find your home folder to restore into.");
      const message = await this.restoreDeleted!(name, `${home}\\${guess}`);
      return `${message} (original folder unknown, so it went to your home folder)`;
    }
    return await this.restoreDeleted!(name, original);
  },

  async exists(path) {
    const out = await ps(
      `if (Test-Path -LiteralPath ${pathExpr(path)}) { 'Y' } else { 'N' }`,
    );
    return out.trim().endsWith("Y");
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
