import { useState } from "react";
import { createRoot } from "react-dom/client";
import { JarvisOrb } from "@/components/jarvis/JarvisOrb";
import type { VoiceState } from "@/lib/jarvis/types";
import "./index.css";

const STATES: VoiceState[] = ["offline", "listening", "thinking", "speaking"];

function Harness() {
  const [state, setState] = useState<VoiceState>("offline");
  const [load, setLoad] = useState<number | null>(42);

  return (
    <div className="min-h-screen bg-background p-8 text-foreground">
      <div className="flex flex-wrap gap-2">
        {STATES.map((s) => (
          <button
            key={s}
            type="button"
            onClick={() => setState(s)}
            className="rounded-md border border-primary/30 px-3 py-1 font-mono text-xs uppercase tracking-widest"
          >
            {s}
          </button>
        ))}
        <button
          type="button"
          onClick={() => setLoad((l) => (l == null ? 42 : null))}
          className="rounded-md border border-primary/30 px-3 py-1 font-mono text-xs uppercase tracking-widest"
        >
          load {load == null ? "off" : "on"}
        </button>
      </div>
      <div className="mt-10 flex justify-center">
        <JarvisOrb
          state={state}
          enginesReady
          load={load}
          onToggleListen={() => setState((s) => (s === "listening" ? "offline" : "listening"))}
        />
      </div>
    </div>
  );
}

document.documentElement.classList.add("dark");
createRoot(document.getElementById("root")!).render(<Harness />);
