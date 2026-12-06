import { motion } from "framer-motion";
import { Cpu, HardDrive, MemoryStick } from "lucide-react";
import {
  gpuLabel,
  machineLoadFrom,
} from "@/lib/jarvis/machine-load";
import type { DesktopSystemInfo } from "@/lib/jarvis/desktop-bridge";
import { cn } from "@/lib/utils";

/**
 * Live machine load: three thin rails that fill with the latest reading.
 * CPU and RAM are real when the native bridge is streaming; VRAM stays a dash
 * unless the bridge reports it (browsers cannot read dedicated GPU memory).
 */
export function SystemMeters({ info }: { info: DesktopSystemInfo | null }) {
  const load = machineLoadFrom(info);
  const gpu = gpuLabel(info);

  return (
    <div className="mt-3 space-y-2 border-l border-primary/15 pl-3">
      <Meter
        icon={Cpu}
        label="cpu"
        value={load.cpu}
        detail={load.cpu == null ? "native only" : `${Math.round(load.cpu)}%`}
      />
      <Meter
        icon={MemoryStick}
        label="ram"
        value={load.ram}
        detail={
          load.totalRamGb
            ? `${(load.usedRamGb ?? 0).toFixed(1)} / ${load.totalRamGb.toFixed(0)} GB`
            : load.ram == null
              ? "unavailable"
              : `${Math.round(load.ram)}% heap`
        }
      />
      <Meter
        icon={HardDrive}
        label="vram"
        value={load.vram}
        detail={load.vram == null ? "—" : `${Math.round(load.vram)}%`}
        hint={gpu ?? "GPU memory needs the desktop build"}
      />
    </div>
  );
}

function Meter({
  icon: Icon,
  label,
  value,
  detail,
  hint,
}: {
  icon: React.ComponentType<{ className?: string }>;
  label: string;
  value: number | null;
  detail: string;
  hint?: string;
}) {
  const pct = value == null ? 0 : Math.round(value);
  const tone =
    pct >= 88
      ? "bg-destructive"
      : pct >= 65
        ? "bg-amber-500"
        : "bg-primary";
  return (
    <div className="min-w-0" title={hint}>
      <div className="flex items-baseline justify-between gap-2">
        <p className="flex items-center gap-1.5 font-mono text-[9px] uppercase tracking-[0.2em] text-muted-foreground/70">
          <Icon className="size-3 shrink-0" />
          {label}
        </p>
        <p className="truncate font-mono text-[10px] tabular-nums text-foreground/85">
          {detail}
        </p>
      </div>
      <div className="mt-1 h-1 overflow-hidden rounded-full bg-primary/12">
        <motion.div
          className={cn("h-full rounded-full", tone)}
          initial={false}
          animate={{ width: `${pct}%` }}
          transition={{ type: "spring", stiffness: 90, damping: 20 }}
        />
      </div>
      {hint && (
        <p className="mt-0.5 truncate font-mono text-[9px] text-muted-foreground/50">
          {hint}
        </p>
      )}
    </div>
  );
}
