// Machine load for the console rail.
//
// The native bridge (Tauri / pywebview) reports real CPU and RAM. VRAM has no
// web API at all, so it is only filled when the bridge sends it — the rail
// shows the GPU it found and a dash instead of a made-up number.

import type { DesktopSystemInfo } from "./desktop-bridge";

export interface MachineLoad {
  cpu: number | null;
  ram: number | null;
  vram: number | null;
  totalRamGb: number | null;
  usedRamGb: number | null;
  /** Where the numbers came from, so the UI can label them truthfully. */
  source: "native" | "browser";
}

const clampPct = (n: number) => Math.max(0, Math.min(100, n));

/** Chromium's non-standard heap readout — the only memory a browser exposes. */
function heapPercent(): number | null {
  const mem = (
    performance as unknown as {
      memory?: { usedJSHeapSize: number; jsHeapSizeLimit: number };
    }
  ).memory;
  if (!mem?.jsHeapSizeLimit) return null;
  return clampPct((mem.usedJSHeapSize / mem.jsHeapSizeLimit) * 100);
}

export function machineLoadFrom(info: DesktopSystemInfo | null): MachineLoad {
  if (info) {
    const ram =
      info.total_memory_gb > 0
        ? clampPct((info.used_memory_gb / info.total_memory_gb) * 100)
        : null;
    // Optional fields: older bridges simply don't send them.
    const vramTotal = (info as { vram_total_gb?: number }).vram_total_gb;
    const vramUsed = (info as { vram_used_gb?: number }).vram_used_gb;
    return {
      cpu: clampPct(info.cpu_usage_percent),
      ram,
      vram:
        vramTotal && vramUsed != null
          ? clampPct((vramUsed / vramTotal) * 100)
          : null,
      totalRamGb: info.total_memory_gb || null,
      usedRamGb: info.used_memory_gb || null,
      source: "native",
    };
  }
  return {
    cpu: null,
    ram: heapPercent(),
    vram: null,
    totalRamGb: null,
    usedRamGb: null,
    source: "browser",
  };
}

let gpuCache: string | null | undefined;

/** GPU name straight from the driver, so the rail can name the card. */
export function gpuLabel(info: DesktopSystemInfo | null): string | null {
  const fromBridge = info?.gpus?.find((g) => g.trim().length > 0) ?? null;
  if (fromBridge) return fromBridge;
  if (gpuCache !== undefined) return gpuCache;
  try {
    const gl = document.createElement("canvas").getContext("webgl");
    const dbg = gl?.getExtension("WEBGL_debug_renderer_info");
    const name = dbg
      ? (gl?.getParameter(dbg.UNMASKED_RENDERER_WEBGL) as string | null)
      : null;
    // "ANGLE (AMD, AMD Radeon RX 6800 (0x73BF) Direct3D11 vs_5_0 ps_5_0, D3D11)"
    // is too long for a rail — keep the Radeon/Intel/NVIDIA part.
    gpuCache = name
      ? name
          .replace(/^ANGLE \(.*?,\s*/, "")
          .split(",")[0]!
          .replace(/\(0x[0-9a-f]+\)/i, "")
          .split(/\s+Direct3D/i)[0]!
          .replace(/\s*\((TM|R)\)/gi, "")
          .replace(/\s+/g, " ")
          .trim()
      : null;
  } catch {
    gpuCache = null;
  }
  return gpuCache;
}
