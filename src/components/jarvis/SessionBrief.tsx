import { AnimatePresence, motion } from "framer-motion";
import { useState } from "react";
import {
  ChevronDown,
  Eye,
  Focus,
  LockKeyhole,
  MemoryStick,
  Mic2,
  Radio,
  ShieldCheck,
  Sparkles,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import type { VoiceState } from "@/lib/jarvis/types";

interface SessionBriefProps {
  voiceState: VoiceState;
  wakeWord: boolean;
  handsFree: boolean;
  workspace: string | null;
  memoryCount: number;
  onCommand: (command: string) => void;
}

const SIGNAL_BARS = [0.3, 0.55, 0.85, 0.45, 0.7, 0.35, 0.6, 0.9, 0.5, 0.75, 0.4, 0.65];

export function SessionBrief({
  voiceState,
  wakeWord,
  handsFree,
  workspace,
  memoryCount,
  onCommand,
}: SessionBriefProps) {
  const signalActive = voiceState === "listening" || voiceState === "speaking";
  const mode = handsFree ? "hands-free" : wakeWord ? "wake word armed" : "push to talk";
  // The tiles and the audio HUD repeat what the console rails already show, so
  // the card stays a single bar unless it is opened.
  const [open, setOpen] = useState(false);

  return (
    <motion.div
      initial={{ opacity: 0, y: 8 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.35, delay: 0.1 }}
      className="hud-panel overflow-hidden rounded-md"
    >
      <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 sm:px-4">
        <motion.button
          type="button"
          onClick={() => setOpen((current) => !current)}
          aria-expanded={open}
          whileTap={{ scale: 0.985 }}
          transition={{ type: "spring", stiffness: 500, damping: 30 }}
          className="group relative flex min-w-0 items-center gap-2.5 rounded-sm px-1 py-1 text-left transition-colors hover:text-primary"
        >
          <span className="hud-chip flex size-7 shrink-0 items-center justify-center rounded-sm">
            <Radio className={cn("size-3.5", signalActive && "animate-pulse")} />
          </span>
          <span className="min-w-0">
            <span className="block font-mono text-[10px] uppercase tracking-[0.28em] text-primary">
              session brief
            </span>
            <span className="block truncate font-mono text-[10px] uppercase tracking-wider text-muted-foreground">
              {voiceState} · {mode}
            </span>
          </span>
          <motion.span
            aria-hidden
            animate={{ rotate: open ? 180 : 0 }}
            transition={{ type: "spring", stiffness: 320, damping: 24 }}
            className="flex size-5 shrink-0 items-center justify-center rounded-sm border border-primary/20 text-muted-foreground transition-colors group-hover:border-primary/50 group-hover:text-primary"
          >
            <ChevronDown className="size-3.5" />
          </motion.span>
          <span className="absolute inset-x-0 bottom-0 h-px origin-left scale-x-0 bg-primary/60 transition-transform duration-300 group-hover:scale-x-100" />
        </motion.button>

        <div className="flex flex-wrap items-center gap-1.5">
          <span className="mr-1 hidden items-center gap-1.5 font-mono text-[10px] uppercase tracking-wider text-emerald-500 sm:flex">
            <span className="size-1.5 rounded-full bg-emerald-500 shadow-[0_0_8px_theme(colors.emerald.500)]" />
            local session
          </span>
          <QuickAction icon={Focus} label="Focus 25m" onClick={() => onCommand("focus 25")} />
          <QuickAction icon={Eye} label="See screen" onClick={() => onCommand("screen")} />
          <QuickAction
            icon={MemoryStick}
            label="Recall memory"
            onClick={() => onCommand("list memory")}
          />
        </div>
      </div>

      <AnimatePresence initial={false}>
        {open && (
          <motion.div
            key="brief-body"
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: "auto", opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={{ duration: 0.3, ease: [0.22, 1, 0.36, 1] }}
            className="overflow-hidden border-t border-primary/15"
          >
            <div className="grid gap-3 p-3 sm:grid-cols-[1.15fr_1fr] sm:p-4">
              <div className="rounded-sm border border-primary/15 bg-primary/[0.035] p-3">
                <div className="flex items-start justify-between gap-3">
                  <div>
                    <p className="flex items-center gap-1.5 text-xs font-medium">
                      <Mic2 className="size-3.5 text-primary" />
                      Reactive audio HUD
                    </p>
                    <p className="mt-1 font-mono text-[10px] uppercase tracking-wider text-muted-foreground">
                      {voiceState} · {mode}
                    </p>
                  </div>
                  <span className="font-mono text-[10px] text-muted-foreground">16kHz</span>
                </div>
                <div
                  className="relative mt-4 flex h-9 items-center justify-between gap-1 overflow-hidden"
                  aria-label="Audio activity waveform"
                >
                  {SIGNAL_BARS.map((height, index) => (
                    <motion.span
                      key={index}
                      className={cn(
                        "block w-[4px] shrink-0 rounded-full",
                        signalActive
                          ? "bg-primary shadow-[0_0_10px_-2px_var(--primary)]"
                          : "bg-primary/45",
                      )}
                      style={{ height: `${Math.max(18, height * 100)}%` }}
                      animate={
                        signalActive
                          ? { scaleY: [0.4, 1, 0.55, 0.9, 0.35], opacity: 1 }
                          : { scaleY: [0.55, 0.82, 0.55], opacity: 0.5 }
                      }
                      transition={{
                        duration: signalActive
                          ? 0.85 + (index % 5) * 0.13
                          : 2.6 + (index % 4) * 0.35,
                        repeat: Infinity,
                        ease: "easeInOut",
                        delay: index * 0.06,
                      }}
                    />
                  ))}
                  {/* sweep — only while there is audio to look at */}
                  {signalActive && (
                    <motion.span
                      aria-hidden
                      className="pointer-events-none absolute inset-y-0 w-10 bg-gradient-to-r from-transparent via-primary/35 to-transparent"
                      initial={{ x: "-25%" }}
                      animate={{ x: "330%" }}
                      transition={{ duration: 1.5, repeat: Infinity, ease: "linear" }}
                    />
                  )}
                </div>
                <div className="mt-2 flex items-center justify-between font-mono text-[9px] uppercase tracking-wider text-muted-foreground">
                  <span className="flex items-center gap-1.5">
                    <motion.span
                      className={cn(
                        "size-1.5 rounded-full",
                        signalActive ? "bg-primary" : "bg-muted-foreground/40",
                      )}
                      animate={signalActive ? { opacity: [1, 0.25, 1] } : { opacity: 0.5 }}
                      transition={{ duration: 1, repeat: Infinity, ease: "easeInOut" }}
                    />
                    {signalActive ? "signal live" : "signal idle"}
                  </span>
                  <span>
                    {signalActive ? (voiceState === "listening" ? "capturing" : "outputting") : "armed"}
                  </span>
                </div>
              </div>

              <div className="grid grid-cols-2 gap-2">
                <StatusTile icon={MemoryStick} label="Context" value={`${memoryCount} memories`} />
                <StatusTile icon={LockKeyhole} label="Safety" value="confirm gates" />
                <StatusTile icon={Eye} label="Vision" value="on request" />
                <StatusTile
                  icon={ShieldCheck}
                  label="Workspace"
                  value={workspace ?? "not connected"}
                />
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2 border-t border-primary/15 px-3 py-2.5 sm:px-4">
              <span className="flex items-center gap-1.5 font-mono text-[10px] uppercase tracking-wider text-muted-foreground">
                <Sparkles className="size-3 text-primary" />
                Continuity, signal, and guardrails are active.
              </span>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </motion.div>
  );
}

function StatusTile({
  icon: Icon,
  label,
  value,
}: {
  icon: React.ComponentType<{ className?: string }>;
  label: string;
  value: string;
}) {
  return (
    <motion.div
      whileHover={{ y: -2, borderColor: "var(--primary)" }}
      transition={{ type: "spring", stiffness: 420, damping: 26 }}
      className="rounded-sm border border-border/70 bg-muted/25 px-2.5 py-2"
    >
      <Icon className="size-3.5 text-primary/80" />
      <p className="mt-1 font-mono text-[9px] uppercase tracking-wider text-muted-foreground">{label}</p>
      <p className="truncate text-[11px] font-medium">{value}</p>
    </motion.div>
  );
}

function QuickAction({
  icon: Icon,
  label,
  onClick,
}: {
  icon: React.ComponentType<{ className?: string }>;
  label: string;
  onClick: () => void;
}) {
  return (
    <Button
      variant="outline"
      size="sm"
      className="h-7 gap-1.5 rounded-sm border-primary/20 px-2.5 font-mono text-[10px] uppercase tracking-wider hover:border-primary/50 hover:bg-primary/10"
      onClick={onClick}
    >
      <Icon className="size-3" />
      {label}
    </Button>
  );
}
