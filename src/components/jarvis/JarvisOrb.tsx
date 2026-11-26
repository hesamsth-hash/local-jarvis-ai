import { useEffect, useRef } from "react";
import { motion } from "framer-motion";
import { Mic, MicOff } from "lucide-react";
import type { VoiceState } from "@/lib/jarvis/types";
import { CommandHud } from "@/components/jarvis/CommandHud";
import { createReactor, type ReactorHandle } from "@/components/jarvis/reactor-core";
import { cn } from "@/lib/utils";

interface JarvisOrbProps {
  state: VoiceState;
  enginesReady: boolean;
  /** Live desktop CPU load 0–100, streamed by the native bridge (optional). */
  load?: number | null;
  onToggleListen?: () => void;
  className?: string;
}

const STATE_LABEL: Record<VoiceState, string> = {
  offline: "Standby",
  listening: "Listening",
  thinking: "Processing",
  speaking: "Speaking",
};

const STATE_HINT: Record<VoiceState, string> = {
  offline: "Click the core or type below",
  listening: "Speak now — I'm all ears",
  thinking: "Running local tools…",
  speaking: "Voice output in progress",
};

/** Read the current accent hue so the reactor matches the theme. */
function readAccentHue(el: HTMLElement | null): number {
  if (!el) return 195;
  const raw = getComputedStyle(el).getPropertyValue("--accent-h").trim();
  const n = Number.parseFloat(raw);
  return Number.isFinite(n) ? n : 195;
}

/**
 * The reactor core — the Mark-LVII holographic globe: a translucent sphere above
 * a projector platform, latitude/meridian lines with real depth cueing, two
 * gyroscope rings and an orbit ring carrying tracers. Drawn in software on a 2-D
 * canvas, so it needs no GPU path and no extra dependency, and its spin rate and
 * inner light follow the voice state (hot red only while the mic is live).
 */
export function JarvisOrb({
  state,
  enginesReady,
  load = null,
  onToggleListen,
  className,
}: JarvisOrbProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const reactorRef = useRef<ReactorHandle | null>(null);
  const wrapRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const reactor = createReactor(canvas, state);
    reactorRef.current = reactor;
    reactor.setHue(readAccentHue(wrapRef.current));
    return () => {
      reactor.dispose();
      if (reactorRef.current === reactor) reactorRef.current = null;
    };
    // mount once; state/hue flow through the effects below
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    reactorRef.current?.setState(state);
  }, [state]);

  useEffect(() => {
    // the accent picker can retint at runtime — read the CSS variable only when
    // the theme actually changes, not on every render (getComputedStyle forces
    // a style recalc)
    const sync = () => reactorRef.current?.setHue(readAccentHue(wrapRef.current));
    sync();
    const observer = new MutationObserver(sync);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class", "style", "data-theme"],
    });
    return () => observer.disconnect();
  }, []);

  const listening = state === "listening";
  const speaking = state === "speaking";
  const thinking = state === "thinking";

  return (
    <div
      ref={wrapRef}
      className={cn("orb-state-hue flex flex-col items-center gap-4", className)}
      data-voice={state}
    >
      <div className="orb-stage relative size-44 sm:size-52">
        {/* ambient glow follows voice state */}
        <motion.div
          className="absolute -inset-6 rounded-full blur-2xl"
          style={{
            background: listening
              ? "radial-gradient(circle, oklch(0.64 0.21 12 / 0.5) 0%, transparent 70%)"
              : "radial-gradient(circle, oklch(0.72 0.14 var(--accent-h) / 0.34) 0%, transparent 70%)",
          }}
          animate={{
            opacity: listening ? [0.45, 0.8, 0.45] : thinking ? [0.25, 0.45, 0.25] : 0.28,
            scale: listening ? [0.92, 1.08, 0.92] : thinking ? [0.98, 1.04, 0.98] : 1,
          }}
          transition={{
            duration: listening ? 1.1 : thinking ? 0.8 : 3.6,
            repeat: Infinity,
            ease: "easeInOut",
          }}
        />

        {/* Mark-LVII command HUD ring */}
        <CommandHud state={state} load={load} />

        {/* the reactor itself */}
        <canvas ref={canvasRef} className="absolute inset-0 size-full" aria-hidden />

        {/* interactive overlay: click target + mic/speaking indicator */}
        <button
          type="button"
          aria-label="Toggle voice listening"
          onClick={onToggleListen}
          className="absolute inset-6 flex items-center justify-center rounded-full outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <motion.div
            className="relative flex size-full items-center justify-center"
            animate={{
              scale: thinking
                ? [1, 1.03, 1]
                : listening
                  ? [1, 1.05, 1]
                  : speaking
                    ? [1, 0.98, 1]
                    : 1,
            }}
            transition={{
              duration: thinking ? 0.55 : listening ? 0.9 : 1.4,
              repeat: thinking || listening || speaking ? Infinity : 0,
              ease: "easeInOut",
            }}
          >
            {speaking ? (
              <div className="relative flex items-center justify-center gap-1.5">
                {[0, 1, 2, 3, 4].map((i) => (
                  <span
                    key={i}
                    className="eq-bar block w-1.5 rounded-full bg-white/90"
                    style={{
                      height: 10 + (i % 3) * 10,
                      animationDelay: `${i * 0.12}s`,
                    }}
                  />
                ))}
              </div>
            ) : (
              <span
                className={cn(
                  "relative flex size-10 items-center justify-center rounded-full bg-white/5 text-white/85 backdrop-blur-[2px] transition-colors",
                  listening && "bg-red-500/15 text-red-50",
                )}
              >
                {listening ? <Mic className="size-5" /> : <MicOff className="size-5 opacity-80" />}
              </span>
            )}
          </motion.div>
        </button>
      </div>

      <div className="flex flex-col items-center gap-1">
        <span
          className={cn(
            "font-mono text-[11px] uppercase tracking-[0.3em]",
            listening ? "text-red-400" : "text-primary text-glow",
          )}
        >
          {STATE_LABEL[state]}
          {listening && " · mic live"}
        </span>
        <span className="text-xs text-muted-foreground/80">
          {enginesReady ? STATE_HINT[state] : "Loading local engines…"}
        </span>
      </div>
    </div>
  );
}
