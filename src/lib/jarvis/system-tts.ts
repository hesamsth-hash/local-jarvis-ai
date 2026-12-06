// Fast voice — the operating system's own speech engine (Windows SAPI, the
// Web Speech backend elsewhere).
//
// Kokoro is the nicer voice, but its first word waits on a 40 MB model plus a
// WASM synthesis pass per sentence. The system engine is already installed and
// starts in roughly half a second, so it is the default and the fallback
// whenever Kokoro isn't loaded — a reply never goes silent.

import { splitForSpeech } from "./kokoro-tts";

export interface SpeakHandle {
  stop: () => void;
}

export interface SystemVoice {
  id: string;
  label: string;
  lang: string;
}

type VoiceLike = Pick<SpeechSynthesisVoice, "voiceURI" | "name" | "lang">;

export function systemSpeechAvailable(): boolean {
  return typeof window !== "undefined" && "speechSynthesis" in window;
}

// JARVIS-ish machine voices, most preferred first. Windows ships "George"
// (en-GB) and macOS has "Daniel"; either reads closer to the concept than the
// default US narrator.
const PREFERRED_NAME: RegExp[] = [
  /george/i,
  /daniel/i,
  /ryan/i,
  /guy/i,
  /arthur/i,
  /david/i,
  /mark/i,
  /uk english male/i,
];

/**
 * Best available system voice: an explicit pick wins, then the JARVIS-like
 * names above, then any British English, any English, and finally whatever the
 * machine has.
 */
export function pickSystemVoice<T extends VoiceLike>(
  voices: readonly T[],
  preferredId?: string | null,
): T | null {
  if (voices.length === 0) return null;
  const rank = (v: T): number => {
    if (preferredId && v.voiceURI === preferredId) return 0;
    const named = PREFERRED_NAME.findIndex((re) => re.test(v.name));
    if (named >= 0) return 1 + named;
    if (/^en[-_]?gb/i.test(v.lang)) return 20;
    if (/^en/i.test(v.lang)) return 30;
    return 100;
  };
  let best = voices[0]!;
  let bestRank = rank(best);
  for (const voice of voices.slice(1)) {
    const next = rank(voice);
    if (next < bestRank) {
      best = voice;
      bestRank = next;
    }
  }
  return best;
}

function toSystemVoice(voice: SpeechSynthesisVoice): SystemVoice {
  return { id: voice.voiceURI, label: voice.name, lang: voice.lang };
}

/** Chromium fills the voice list asynchronously; resolve with the first one. */
export function loadSystemVoices(timeoutMs = 1500): Promise<SystemVoice[]> {
  if (!systemSpeechAvailable()) return Promise.resolve([]);
  const synth = window.speechSynthesis;
  const read = () => synth.getVoices().map(toSystemVoice);
  const immediate = read();
  if (immediate.length > 0) return Promise.resolve(immediate);
  return new Promise<SystemVoice[]>((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      synth.removeEventListener?.("voiceschanged", finish);
      resolve(read());
    };
    synth.addEventListener?.("voiceschanged", finish);
    window.setTimeout(finish, timeoutMs);
  });
}

let cancelCurrent: (() => void) | null = null;

/** Silence the system engine (the stop button, and every new reply). */
export function stopSystemSpeech() {
  cancelCurrent?.();
  cancelCurrent = null;
  if (systemSpeechAvailable()) window.speechSynthesis.cancel();
}

const sleep = (ms: number) => new Promise<void>((resolve) => window.setTimeout(resolve, ms));

interface SystemSpeakOptions {
  voiceId?: string | null;
  rate?: number;
  volume?: number;
  onStateChange?: (speaking: boolean) => void;
}

/**
 * Speak a reply with the machine's voice. Resolves once the last chunk has
 * finished, so callers can chain on it exactly like the Kokoro engine.
 */
export async function speakSystem(
  text: string,
  { voiceId, rate = 1, volume = 1, onStateChange }: SystemSpeakOptions = {},
): Promise<SpeakHandle | null> {
  if (!systemSpeechAvailable()) return null;
  const synth = window.speechSynthesis;
  stopSystemSpeech();

  // Short chunks: the first one is in the speakers almost immediately.
  const chunks = splitForSpeech(text, 160);
  if (chunks.length === 0) return null;

  // Wait for the platform to fill its voice list before choosing one.
  await loadSystemVoices();
  const picked = pickSystemVoice(synth.getVoices(), voiceId);
  const voice = picked ?? null;

  // Chromium drops a queued utterance that directly follows cancel().
  if (synth.speaking || synth.pending) {
    synth.cancel();
    await sleep(60);
  }

  let cancelled = false;
  const stop = () => {
    if (cancelled) return;
    cancelled = true;
    synth.cancel();
  };
  cancelCurrent = stop;
  onStateChange?.(true);

  const clampedRate = Math.min(2, Math.max(0.5, rate));
  const clampedVolume = Math.min(1, Math.max(0, volume));

  for (const chunk of chunks) {
    if (cancelled) break;
    await new Promise<void>((resolve) => {
      const utterance = new SpeechSynthesisUtterance(chunk);
      if (voice) utterance.voice = voice;
      if (picked?.lang) utterance.lang = picked.lang;
      utterance.rate = clampedRate;
      utterance.volume = clampedVolume;
      let settled = false;
      const finish = () => {
        if (settled) return;
        settled = true;
        resolve();
      };
      utterance.onend = finish;
      utterance.onerror = finish;
      synth.speak(utterance);
      // Some Windows voices never fire onend — never hang the queue on them.
      window.setTimeout(finish, 4000 + chunk.length * 120);
    });
  }

  if (cancelCurrent === stop) cancelCurrent = null;
  onStateChange?.(false);
  return { stop };
}
