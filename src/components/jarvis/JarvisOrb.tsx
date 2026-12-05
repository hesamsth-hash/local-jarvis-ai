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
  /** "hero" renders the console's main sphere much larger, for the centred layout. */
  size?: "default" | "hero";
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
  size = "default",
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
      <div
        className={cn(
          "orb-stage relative",
          size === "hero"
            ? // viewport-height driven so stage + ribbon + band always fit one screen
              "size-[clamp(9rem,32vh,20rem)]"
            : "size-44 sm:size-52",
        )}
      >
        {/* ambient glow follows voice state */}
        <motion.div
          className="absolute -inset-6 rounded-full blur-2xl"
          style={{
            background: listening
              ? "radial-gradient(circle, oklch(0.82 0.16 var(--accent-h) / 0.45) 0%, transparent 70%)"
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
        <CommandHud state={state} load={load} showStatus={size !== "hero"} />

        {/* reactive core — the reactor's inner light. It breathes with the
            voice state and burns hotter as the live CPU load rises, so the
            orb reads as a powered core rather than a drawn sphere. */}
        <motion.div
          aria-hidden
          className="pointer-events-none absolute inset-0 rounded-full"
          style={{
            background:
              "radial-gradient(circle at 50% 46%, oklch(0.99 0.04 var(--accent-h) / 0.72) 0%, oklch(0.82 0.18 var(--accent-h) / 0.38) 22%, oklch(0.58 0.16 var(--accent-h) / 0.14) 44%, transparent 64%)",
            filter: "blur(7px)",
            mixBlendMode: "screen",
          }}
          animate={{
            opacity: listening
              ? [0.8, 1, 0.8]
              : thinking
                ? [0.55, 0.9, 0.55]
                : speaking
                  ? [0.6, 1, 0.6]
                  : [0.48, 0.62, 0.48],
            scale: listening ? [0.94, 1.04, 0.94] : thinking ? [0.97, 1.02, 0.97] : [0.98, 1.01, 0.98],
          }}
          transition={{
            duration: listening ? 1.1 : thinking ? 0.7 : speaking ? 0.8 : 4.2,
            repeat: Infinity,
            ease: "easeInOut",
          }}
        />

        {/* hot pinpoint at the exact centre — scales with real CPU load */}
        <motion.div
          aria-hidden
          className="pointer-events-none absolute left-1/2 top-1/2 rounded-full"
          style={{
            width: 34,
            height: 34,
            marginLeft: -17,
            marginTop: -17,
            background:
              "radial-gradient(circle, #ffffff 0%, oklch(0.95 0.07 var(--accent-h)) 42%, transparent 72%)",
            filter: "blur(4px)",
            mixBlendMode: "screen",
          }}
          animate={{
            opacity: listening ? [0.75, 1, 0.75] : 0.65 + Math.min(0.3, (load ?? 0) / 300),
            scale: listening ? [0.9, 1.15, 0.9] : 1 + Math.min(0.25, (load ?? 0) / 400),
          }}
          transition={{
            duration: listening ? 1.1 : 1.6,
            repeat: listening ? Infinity : 0,
            ease: "easeInOut",
          }}
        />

        {/* the reactor itself */}
        <canvas ref={canvasRef} className="absolute inset-0 size-full" aria-hidden />

        {/* sphere shading on top of the render: dark underside + light crown
            give it volume instead of reading as a flat disc */}
        <div
          aria-hidden
          className="pointer-events-none absolute inset-0 rounded-full"
          style={{
            boxShadow:
              "inset 0 -26px 40px oklch(0.04 0.02 var(--accent-h) / 0.65), inset 0 14px 30px oklch(0.97 0.06 var(--accent-h) / 0.14)",
          }}
        />

        {/* concept pass — a glass sphere needs a specular and a rim light, not
            just a dark bottom. Both are static (no extra animation frames) so
            the orb costs the same as it did before. */}
        <div
          aria-hidden
          className="pointer-events-none absolute inset-0 rounded-full"
          style={{
            boxShadow:
              "inset 0 -3px 5px oklch(0.92 0.13 var(--accent-h) / 0.55), inset 0 -16px 30px oklch(0.72 0.14 var(--accent-h) / 0.22)",
            mixBlendMode: "screen",
          }}
        />
        {/* body darkening at the limb — a sphere's edges fall away from the
            light, which is what makes it read as a ball and not a decal */}
        <div
          aria-hidden
          className="pointer-events-none absolute inset-0 rounded-full"
          style={{
            background:
              "radial-gradient(circle at 48% 44%, transparent 52%, oklch(0.05 0.02 var(--accent-h) / 0.5) 86%, oklch(0.03 0.02 var(--accent-h) / 0.72) 100%)",
          }}
        />
        <div
          aria-hidden
          className="pointer-events-none absolute rounded-full"
          style={{
            left: "34%",
            top: "29%",
            width: "14%",
            height: "7%",
            transform: "rotate(-24deg)",
            background:
              "radial-gradient(ellipse at 45% 45%, oklch(0.99 0.02 var(--accent-h) / 0.85) 0%, oklch(0.97 0.04 var(--accent-h) / 0.38) 42%, transparent 70%)",
            filter: "blur(1.5px)",
            mixBlendMode: "screen",
          }}
        />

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
                  listening && "bg-primary/15 text-primary",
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
            listening ? "text-primary text-glow" : "text-primary text-glow",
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
