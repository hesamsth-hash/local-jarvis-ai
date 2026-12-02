// Audit trail for actions trust mode auto-approved.
//
// Trust mode is the default: risky tool calls run without a confirmation
// dialog. Nothing else records that, so this keeps a short, persisted list of
// what ran without asking — plus the handle needed to undo a file move or
// delete.

export interface FileUndo {
  kind: "delete" | "rename";
  /** original path (delete) or source path (rename) */
  from: string;
  /** destination path (rename) */
  to?: string;
  /** entry name inside .jarvis-trash (delete) */
  trashName?: string;
}

export interface AuditEntry {
  id: string;
  at: number;
  toolId: string;
  /** short action title, e.g. "File operation" */
  title: string;
  /** the concrete call, e.g. what the model asked to do */
  detail: string;
  ok: boolean;
  /** present when the action can be reversed */
  undo?: FileUndo;
  /** set once the user reversed it */
  undoneAt?: number;
}

const KEY = "jarvis-auto-approved";
export const AUDIT_LIMIT = 50;

export function loadAuditLog(): AuditEntry[] {
  try {
    if (typeof localStorage === "undefined") return [];
    const raw = localStorage.getItem(KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as AuditEntry[]).slice(0, AUDIT_LIMIT) : [];
  } catch {
    return [];
  }
}

export function saveAuditLog(entries: AuditEntry[]): void {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem(KEY, JSON.stringify(entries.slice(0, AUDIT_LIMIT)));
  } catch {
    // best-effort — a full or blocked store must never break tool execution
  }
}
