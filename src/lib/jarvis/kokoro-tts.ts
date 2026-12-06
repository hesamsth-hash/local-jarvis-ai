// Kokoro TTS engine — 82M-param text-to-speech running 100% locally via WASM.
// The library and model are lazy-loaded on demand (first "Download engines"
// click or first command), keeping the app's first paint fast.
//
// Latency: synthesising a whole reply before playing it meant seconds of
// silence (every sentence's audio waiting on the last one). The reply is now
// synthesised sentence by sentence: the first chunk starts playing as soon as
// it is ready, and the next one is generated while the current one is audible.

import type { LoadedProgress } from "./types";
import { routeElementTo } from "./audio-devices";

const MODEL_ID = "onnx-community/Kokoro-82M-v1.0-ONNX";

type KokoroInstance = Awaited<
  ReturnType<typeof import("kokoro-js").KokoroTTS.from_pretrained>
>;

// Minimal structural type — kokoro-js bundles its own copy of transformers,
// so we avoid cross-package nominal type mismatches.
interface RawAudioLike {
  toBlob(): Blob;
}

export interface VoiceOption {
  id: string;
  label: string;
}

export const VOICES: VoiceOption[] = [
  // George: calm, refined British male — the closest match to JARVIS's
  // Iron-Man voice, and the default.
  { id: "bm_george", label: "George · UK male ★ JARVIS" },
  { id: "am_michael", label: "Michael · US male" },
  { id: "am_fenrir", label: "Fenrir · US male" },
  { id: "am_puck", label: "Puck · US male" },
  { id: "af_heart", label: "Heart · US female" },
  { id: "af_bella", label: "Bella · US female" },
  { id: "bf_emma", label: "Emma · UK female" },
];

export interface SpeakHandle {
  stop: () => void;
}

const MAX_CHUNK = 220;

/**
 * Split a reply into speakable sentences, merging short ones so the first
 * chunk is substantial enough to sound natural. A sentence longer than the
 * limit is kept whole rather than cut mid-word.
 */
export function splitForSpeech(text: string, max = MAX_CHUNK): string[] {
  const flat = text.replace(/\s+/g, " ").trim();
  if (!flat) return [];
  const parts = flat.match(/[^.!?…]+[.!?…]+["')\]]?|[^.!?…]+$/g) ?? [flat];
  const chunks: string[] = [];
  let buffer = "";
  for (const raw of parts) {
    const part = raw.trim();
    if (!part) continue;
    const joined = buffer ? `${buffer} ${part}` : part;
    if (joined.length <= max) {
      buffer = joined;
    } else {
      if (buffer) chunks.push(buffer);
      buffer = part;
    }
  }
  if (buffer) chunks.push(buffer);
  return chunks.length > 0 ? chunks : [flat];
}

class TtsEngine {
  private tts: KokoroInstance | null = null;
  private loading: Promise<KokoroInstance> | null = null;
  private currentAudio: HTMLAudioElement | null = null;
  private currentUrl: string | null = null;
  /** Bumped by every speak()/stop() so a superseded pipeline can bail out. */
  private generation = 0;
  onStateChange: ((speaking: boolean) => void) | null = null;
  /** Last playback error, surfaced in the UI (blank = healthy). */
  lastError: string | null = null;

  get ready() {
    return this.tts !== null;
  }

  load(
    onProgress?: (p: LoadedProgress) => void,
    onDone?: () => void,
    onError?: (e: string) => void,
  ): Promise<KokoroInstance> {
    if (this.tts) return Promise.resolve(this.tts);
    if (this.loading) return this.loading;
    this.loading = import("kokoro-js")
      .then(({ KokoroTTS }) =>
        KokoroTTS.from_pretrained(MODEL_ID, {
          dtype: "q8",
          device: "wasm",
          progress_callback: (p: {
            status?: string;
            file?: string;
            progress?: number;
          }) => {
            if (p.status === "progress" && p.file) {
              onProgress?.({ file: p.file, progress: p.progress ?? 0 });
            }
          },
        }),
      )
      .then((t) => {
        this.tts = t;
        onDone?.();
        return t;
      })
      .catch((e: unknown) => {
        this.loading = null;
        onError?.(e instanceof Error ? e.message : "Failed to load TTS model");
        throw e;
      });
    return this.loading;
  }

  /** Silence whatever is playing and release its object URL. */
  private halt() {
    if (this.currentAudio) {
      const el = this.currentAudio;
      el.onended = null;
      el.onpause = null;
      el.pause();
      this.currentAudio = null;
    }
    if (this.currentUrl) {
      URL.revokeObjectURL(this.currentUrl);
      this.currentUrl = null;
    }
    this.onStateChange?.(false);
  }

  /**
   * Synthesise one short phrase and throw it away. The first real sentence
   * otherwise pays the whole WASM graph setup; doing it at boot makes the
   * first spoken reply as quick as the rest.
   */
  async warm(voice: string, speed: number): Promise<void> {
    if (!this.tts) return;
    try {
      await this.tts.generate("Systems nominal.", {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        voice: voice as any,
        speed,
      });
    } catch {
      // warming is an optimisation — a failure must never surface
    }
  }

  async speak(
    text: string,
    voice: string,
    speed: number,
    outputDeviceId?: string | null,
    volume?: number,
  ): Promise<SpeakHandle | null> {
    if (!this.tts) return null;
    const tts = this.tts;
    const clipped = text.length > 900 ? `${text.slice(0, 900)}…` : text;
    const chunks = splitForSpeech(clipped);
    if (chunks.length === 0) return null;

    const generation = ++this.generation;
    this.halt();
    const alive = () => generation === this.generation;

    const synthesize = async (chunk: string): Promise<Blob> => {
      const audio = (await tts.generate(chunk, {
        // eslint-disable-next-line @typescript-eslint/no-explicit-any
        voice: voice as any,
        speed,
      })) as unknown as RawAudioLike;
      return audio.toBlob();
    };

    try {
      // Kick off the first sentence immediately; later ones are generated
      // while the previous one is playing.
      let next: Promise<Blob> | null = synthesize(chunks[0]!);

      for (let i = 0; i < chunks.length; i++) {
        if (!alive() || !next) break;
        const blob = await next;
        next = null;
        if (!alive()) break;

        const url = URL.createObjectURL(blob);
        this.currentUrl = url;
        const el = new Audio(url);
        routeElementTo(el, outputDeviceId, volume);
        this.currentAudio = el;
        this.onStateChange?.(true);

        // Start synthesising the following sentence while this one plays.
        if (i + 1 < chunks.length) next = synthesize(chunks[i + 1]!);

        try {
          await el.play();
          this.lastError = null;
        } catch (playErr) {
          // Chromium refuses .play() without a user gesture — say so instead of
          // dying silently, and let a plain retry (user click) succeed.
          this.onStateChange?.(false);
          this.lastError =
            playErr instanceof Error && /gesture|activation/i.test(playErr.message)
              ? "Autoplay was blocked — click anywhere, then tap Test voice again."
              : `Playback failed: ${playErr instanceof Error ? playErr.message : "unknown"}`;
          console.error("TTS play failed:", playErr);
          this.halt();
          return null;
        }

        await new Promise<void>((resolve) => {
          el.onended = () => resolve();
          // stop() pauses the element: unblock the loop so it can exit.
          el.onpause = () => {
            if (!alive()) resolve();
          };
        });

        el.onended = null;
        el.onpause = null;
        if (this.currentAudio === el) this.currentAudio = null;
        if (this.currentUrl === url) {
          URL.revokeObjectURL(url);
          this.currentUrl = null;
        }
      }

      if (alive() && !this.currentAudio) this.onStateChange?.(false);

      return {
        stop: () => {
          // A newer speak() already owns the engine — don't cut it short.
          if (generation !== this.generation) return;
          this.generation++;
          this.halt();
        },
      };
    } catch (e) {
      console.error("TTS speak failed:", e);
      this.onStateChange?.(false);
      this.lastError = e instanceof Error ? e.message : "Speech generation failed";
      if (generation === this.generation) this.halt();
      return null;
    }
  }

  stop() {
    this.generation++;
    this.halt();
  }
}

export const ttsEngine = new TtsEngine();
