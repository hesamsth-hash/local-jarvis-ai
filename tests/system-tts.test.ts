// The fast engine picks whichever installed voice sounds closest to JARVIS.
// No audio is played here — only the choice is pinned down.

import { describe, expect, test } from "bun:test";
import { pickSystemVoice } from "../src/lib/jarvis/system-tts";

const voice = (name: string, lang: string) => ({
  voiceURI: name.toLowerCase(),
  name,
  lang,
});

describe("pickSystemVoice", () => {
  test("no installed voices means no voice", () => {
    expect(pickSystemVoice([])).toBeNull();
  });

  test("an explicit pick wins over the ranking", () => {
    const voices = [voice("Microsoft George", "en-GB"), voice("Microsoft Zira", "en-US")];
    expect(pickSystemVoice(voices, "microsoft zira")!.name).toBe("Microsoft Zira");
  });

  test("prefers a JARVIS-like voice over the system default", () => {
    const voices = [voice("Microsoft David", "en-US"), voice("Microsoft George", "en-GB")];
    expect(pickSystemVoice(voices)!.name).toBe("Microsoft George");
  });

  test("falls back to any English voice, then to whatever exists", () => {
    expect(pickSystemVoice([voice("Anna", "de-DE"), voice("Hazel", "en-US")])!.name).toBe(
      "Hazel",
    );
    expect(pickSystemVoice([voice("Anna", "de-DE")])!.name).toBe("Anna");
  });
});
