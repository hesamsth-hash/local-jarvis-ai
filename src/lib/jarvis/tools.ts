import {
  desktopLaunchApp,
  desktopSystemInfo,
  ensureRootForCommand,
  isAndroid,
} from "./desktop-bridge";
import { consumeFileUndo } from "./fs-tools";

// Tool registry — every JARVIS capability, grouped by category.
// Browser-executable tools are implemented here; OS-level tools get REAL
// implementations through the Tauri desktop bridge when running as the
// installed Windows app, and honest refusals in the browser.

export interface ToolResult {
  ok: boolean;
  data: string; // human-readable result fed back to the user / LLM
  media?: MediaStream; // for screen / webcam capture
  image?: string; // data-URI for desktop screenshots
}

export interface ToolContext {
  /** Run one of the known sub-actions, e.g. youtube.play, youtube.search */
  sub: (action: string, arg?: string) => Promise<ToolResult>;
  /** Capture screen or camera; returns a stream for the MediaViewer */
  capture: (kind: "screen" | "camera") => Promise<ToolResult>;
  notify: (title: string, body?: string) => void;
  connectFolder: () => Promise<boolean>;
  connected: boolean;
  /** True when running as the native desktop app (Tauri bridge online) */
  desktop: boolean;
  /** Local LLM config — used by vision tools (See & Act) */
  llm: import("./llm").LlmConfig;
  /** Interface-issued approval for actions with destructive or system side effects. */
  confirmAction?: (title: string, detail: string) => Promise<boolean>;
  /** True when risky actions are auto-approved (trust mode). */
  trustMode?: boolean;
  /** Called after a dangerous action ran without asking, for the audit trail. */
  onAutoApproved?: (entry: {
    toolId: string;
    title: string;
    detail: string;
    ok: boolean;
    undo?: import("./audit").FileUndo;
  }) => void;
}

export interface ToolCategory {
  id: string;
  label: string;
  icon: string;
}

export const CATEGORIES: ToolCategory[] = [
  { id: "web", label: "Web & Research", icon: "globe" },
  { id: "system", label: "System & Control", icon: "monitor" },
  { id: "files", label: "Files & Code", icon: "folder" },
  { id: "comms", label: "Communication", icon: "send" },
  { id: "utilities", label: "Utilities", icon: "zap" },
];

export type ToolHandler = (
  arg: string,
  ctx: ToolContext,
) => Promise<ToolResult>;

export interface JarvisTool {
  id: string;
  name: string;
  category: string;
  description: string; // shown in UI
  llmDescription: string; // shown to the model
  argHint: string;
  desktopOnly?: boolean;
  /**
   * Destructive / system-touching: the executor pauses before running and
   * asks the user via the confirmation dialog. The question is generated from
   * the tool + args at execution time — never a scripted line the model must
   * repeat.
   */
  dangerous?: boolean;
  handler?: ToolHandler;
}

/**
 * Human-readable description of a dangerous action, built from the actual
 * tool call. Used as the confirmation-dialog body.
 */
export function describeDangerousAction(id: string, arg: string): { title: string; detail: string } {
  const tool = findTool(id);
  const name = tool?.name ?? id;
  const trimmed = arg.trim();
  switch (id) {
    case "file_controller":
      return {
        title: "File operation",
        detail: trimmed
          ? `The model wants to run the file tool with: "${trimmed}". This can rename, move, overwrite or delete files in the connected workspace.`
          : "The model wants to run a file operation in the connected workspace — it can rename, move, overwrite or delete files.",
      };
    case "execute":
    case "shell":
      return {
        title: "Run shell command",
        detail: trimmed
          ? `The model wants to execute: ${trimmed}\n\nShell commands run with the app's permissions (root on Android).`
          : "The model wants to run a shell command on this device.",
      };
    case "computer_control":
      return {
        title: "Control the computer",
        detail: trimmed
          ? `The model wants to control the mouse/keyboard: "${trimmed}". Real clicks and keystrokes will be sent to your apps.`
          : "The model wants to control your mouse and keyboard — real input will be sent to your apps.",
      };
    case "open_app":
      return {
        title: "Open application",
        detail: trimmed
          ? `The model wants to open: "${trimmed}".`
          : "The model wants to launch an application on this device.",
      };
    case "install_tool":
      return {
        title: "Install software",
        detail: trimmed
          ? `The model wants to install: "${trimmed}" (via winget on desktop).`
          : "The model wants to install software on this device.",
      };
    case "developer_agent":
    case "file_processor":
      return {
        title: "Bulk file operation",
        detail: trimmed
          ? `The model wants to run a bulk operation on your files: "${trimmed}".`
          : "The model wants to run a bulk operation on your files.",
      };
    case "see_act":
      return {
        title: "Vision-guided action",
        detail: trimmed
          ? `The model wants to look at the screen and act on "${trimmed}" — real clicks/drags/keystrokes on whatever it finds.`
          : "The model wants to look at the screen and act on it — real clicks, drags and keystrokes.",
      };
    default:
      return {
        title: `Confirm: ${name}`,
        detail: trimmed
          ? `The model wants to run "${name}" with: "${trimmed}".`
          : `The model wants to run "${name}" — this action has system side effects.`,
      };
  }
}

// ---------- web helpers ----------

async function fetchJsonpDuck(arg: string): Promise<ToolResult> {
  const q = encodeURIComponent(arg);
  return new Promise((resolve) => {
    const cb = `jd_${Date.now().toString(36)}`;
    const script = document.createElement("script");
    const timer = setTimeout(() => {
      cleanup();
      resolve({ ok: false, data: "Search request timed out." });
    }, 8000);
    function cleanup() {
      clearTimeout(timer);
      delete (window as unknown as Record<string, unknown>)[cb];
      script.remove();
    }
    (window as unknown as Record<string, unknown>)[cb] = (data: unknown) => {
      cleanup();
      const d = data as {
        RelatedTopics?: { Text?: string; FirstURL?: string }[];
        AbstractText?: string;
        Heading?: string;
      };
      const snippets: string[] = [];
      if (d.AbstractText) snippets.push(d.AbstractText);
      for (const t of d.RelatedTopics ?? []) {
        if (t.Text) snippets.push(t.Text);
        if (snippets.length >= 5) break;
      }
      resolve({
        ok: true,
        data: snippets.length
          ? `Results for "${arg}":\n${snippets.map((s) => `• ${s}`).join("\n")}`
          : `No instant results for "${arg}" (DuckDuckGo API returned nothing).`,
      });
    };
    script.src = `https://api.duckduckgo.com/?q=${q}&format=json&no_html=1&callback=${cb}`;
    script.onerror = () => {
      cleanup();
      resolve({ ok: false, data: "Search failed (network blocked?)." });
    };
    document.head.appendChild(script);
  });
}

// ---------- tool definitions ----------

export const TOOLS: JarvisTool[] = [
  // ============ WEB & RESEARCH ============
  {
    id: "web_search",
    name: "Web Search",
    category: "web",
    description: "Searches the web and summarizes results.",
    llmDescription:
      "search the web for a topic and get summarized snippets",
    argHint: "search query",
    handler: (arg) => fetchJsonpDuck(arg),
  },
  {
    id: "weather",
    name: "Weather Report",
    category: "web",
    description: "Live weather via the free open-meteo API (no key).",
    llmDescription: "get current weather for a city name",
    argHint: "city name",
    handler: async (arg) => {
      try {
        const geo = await fetch(
          `https://geocoding-api.open-meteo.com/v1/search?name=${encodeURIComponent(arg)}&count=1`,
        ).then((r) => r.json());
        const g = (
          geo as { results?: { latitude: number; longitude: number; name: string; country?: string }[] }
        ).results?.[0];
        if (!g) return { ok: false, data: `Couldn't find a city called "${arg}".` };
        const wx = await fetch(
          `https://api.open-meteo.com/v1/forecast?latitude=${g.latitude}&longitude=${g.longitude}&current=temperature_2m,relative_humidity_2m,wind_speed_10m,weather_code`,
        ).then((r) => r.json());
        const c = (
          wx as {
            current?: {
              temperature_2m: number;
              relative_humidity_2m: number;
              wind_speed_10m: number;
              weather_code: number;
            };
          }
        ).current;
        if (!c) return { ok: false, data: "Weather data unavailable." };
        const codes: Record<number, string> = {
          0: "clear sky", 1: "mainly clear", 2: "partly cloudy", 3: "overcast",
          45: "fog", 48: "rime fog", 51: "light drizzle", 53: "drizzle",
          55: "heavy drizzle", 61: "light rain", 63: "rain", 65: "heavy rain",
          71: "light snow", 73: "snow", 75: "heavy snow", 80: "rain showers",
          81: "rain showers", 82: "violent showers", 95: "thunderstorm",
          96: "thunderstorm w/ hail", 99: "severe thunderstorm",
        };
        return {
          ok: true,
          data: `${g.name}${g.country ? `, ${g.country}` : ""}: ${Math.round(c.temperature_2m)}°C, ${codes[c.weather_code] ?? "mixed"}, humidity ${c.relative_humidity_2m}%, wind ${Math.round(c.wind_speed_10m)} km/h`,
        };
      } catch {
        return { ok: false, data: "Weather lookup failed." };
      }
    },
  },
  {
    id: "youtube",
    name: "YouTube Control",
    category: "web",
    description: "Search & play YouTube videos in a new tab.",
    llmDescription:
      'control YouTube — actions: search <query>, play <query>, music <query>',
    argHint: "action + query",
    handler: async (arg, ctx) => ctx.sub("youtube", arg),
  },
  {
    id: "browser_automation",
    name: "Browser Control",
    category: "web",
    description: "Opens sites / performs navigations in your browser.",
    llmDescription:
      'automate the browser — open a website URL or search on a site. actions: open <url>, google <query>, maps <query>',
    argHint: "action + target",
    handler: async (arg, ctx) => ctx.sub("browser", arg),
  },

  // ============ SYSTEM & CONTROL ============
  {
    id: "system_monitor",
    name: "System Monitor",
    category: "system",
    description:
      "CPU, RAM, GPU, battery, screen & uptime — full detail in the desktop app.",
    llmDescription:
      "report this device's hardware status (CPU model + load, RAM usage, GPU, battery, screen)",
    argHint: "",
    handler: async () => {
      // Desktop bridge: real OS-level stats
      const info = await desktopSystemInfo();
      if (info) {
        const mins = Math.floor(info.uptime_secs / 60);
        const hours = Math.floor(mins / 60);
        return {
          ok: true,
          data: `${info.hostname} · ${info.os_name} ${info.os_version} · CPU ${info.cpu_brand} (${info.cpu_cores} cores, ${info.cpu_usage_percent.toFixed(0)}% load) · RAM ${info.used_memory_gb.toFixed(1)}/${info.total_memory_gb.toFixed(1)} GB${info.gpus.length ? ` · GPU ${info.gpus.join(", ")}` : ""} · up ${hours}h ${mins % 60}m`,
        };
      }
      // Browser fallback: what a tab can see
      const nav = navigator as Navigator & {
        deviceMemory?: number;
        getBattery?: () => Promise<{ level: number; charging: boolean }>;
      };
      const mem = (performance as Performance & { memory?: { usedJSHeapSize: number; jsHeapSizeLimit: number } })
        .memory;
      const lines: string[] = [];
      lines.push(`CPU cores: ${navigator.hardwareConcurrency ?? "unknown"}`);
      if (nav.deviceMemory) lines.push(`Device memory: ~${nav.deviceMemory} GB`);
      if (mem)
        lines.push(
          `JS heap: ${(mem.usedJSHeapSize / 1048576).toFixed(0)} / ${(mem.jsHeapSizeLimit / 1048576).toFixed(0)} MB`,
        );
      try {
        const gl = document.createElement("canvas").getContext("webgl");
        const dbg = gl?.getExtension("WEBGL_debug_renderer_info");
        if (gl && dbg)
          lines.push(
            `GPU: ${gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL)}`,
          );
      } catch {
        // ignore
      }
      try {
        const b = await nav.getBattery?.();
        if (b)
          lines.push(
            `Battery: ${Math.round(b.level * 100)}% ${b.charging ? "(charging)" : ""}`,
          );
      } catch {
        // ignore
      }
      lines.push(`Screen: ${screen.width}×${screen.height} @ ${window.devicePixelRatio}x`);
      lines.push(`Online: ${navigator.onLine ? "yes" : "no"}`);
      return { ok: true, data: lines.join(" · ") };
    },
  },
  {
    id: "device_health",
    name: "Device Health",
    category: "system",
    description:
      "Battery level/charging and thermal state — real values on Android (root), best-effort in the browser.",
    llmDescription:
      "report battery level, charging state, and thermal health of this device — real values on the Android app (root via dumpsys), browser fallback exposes battery when the device allows it",
    argHint: "",
    handler: async () => {
      const { isDesktop, desktopExecute } = await import("./desktop-bridge");
      if (isDesktop()) {
        const r = await desktopExecute("dumpsys", ["battery"]);
        if (r && !r.startsWith("Execute failed") && !r.startsWith("Couldn't") && !r.startsWith("Running shell")) {
          const grab = (re: RegExp) => re.exec(r)?.[1]?.trim();
          const level = grab(/level:\s*(\d+)/i);
          const status = grab(/status:\s*(\d+)/i);
          const charging =
            /AC powered: true|USB powered: true/i.test(r) || status === "2" || status === "5";
          const temp = grab(/temperature:\s*(\d+)/i);
          let out = level
            ? `Battery ${level}%${charging ? " (charging)" : " (on battery)"}`
            : "Battery readout unavailable";
          if (temp) out += ` · temp ${(parseInt(temp, 10) / 10).toFixed(1)}°C`;
          return { ok: true, data: out };
        }
      }
      // Browser fallback (PWA / desktop webview without dumpsys)
      try {
        const nav = navigator as Navigator & {
          getBattery?: () => Promise<{ level: number; charging: boolean }>;
        };
        const b = await nav.getBattery?.();
        if (b)
          return {
            ok: true,
            data: `Battery ${Math.round(b.level * 100)}%${b.charging ? " (charging)" : " (on battery)"}`,
          };
      } catch {
        // ignore
      }
      return {
        ok: false,
        data: "Battery/thermal info isn't exposed here — the Android app with root granted reads the real values via dumpsys.",
      };
    },
  },
  {
    id: "notifications",
    name: "Notifications",
    category: "comms",
    description:
      "Counts or reads recent device notifications — Android app with root via dumpsys.",
    llmDescription:
      'device notifications — actions: (empty) count active notifications, "read" list the newest ones with their text. Needs the Android app with root granted; elsewhere explains the limits honestly.',
    argHint: "count | read",
    handler: async (arg) => {
      const { isDesktop, desktopExecute } = await import("./desktop-bridge");
      if (!isDesktop())
        return {
          ok: false,
          data: "Reading notifications needs the Android app with root granted (Tools tab → Grant root access).",
        };
      const r = await desktopExecute("dumpsys", ["notification", "--noredact"]);
      if (!r || r.startsWith("Execute failed") || r.startsWith("Couldn't") || r.startsWith("Running shell"))
        return {
          ok: false,
          data: "Couldn't read the notification stream — grant JARVIS root in KernelSU/Magisk, then try again.",
        };
      const titles = [...r.matchAll(/android\.title=(?:null|String\()?([^\n}]*)/g)]
        .map((m) => m[1]!.trim().replace(/"$/, ""))
        .filter((t) => t && t !== "null");
      const records = (r.match(/NotificationRecord/g) ?? []).length;
      if (/^read/i.test(arg.trim())) {
        return {
          ok: true,
          data: titles.length
            ? `Newest notifications:\n${titles.slice(0, 8).map((t) => `• ${t}`).join("\n")}`
            : `~${records} records but no readable titles (apps can hide them).`,
        };
      }
      return {
        ok: true,
        data: `${records} active notification record${records === 1 ? "" : "s"} on this device.`,
      };
    },
  },
  {
    id: "screen_camera",
    name: "Screen & Camera",
    category: "system",
    description: "Captures your screen or webcam (shown in the viewer).",
    llmDescription:
      'capture video — actions: screen (share the screen), camera (webcam)',
    argHint: "screen | camera",
    handler: async (arg, ctx) =>
      ctx.capture(arg.includes("cam") ? "camera" : "screen"),
  },
  {
    id: "open_app",
    name: "Open App",
    category: "system",
    dangerous: true,
    description:
      "Launches real apps via the desktop bridge, or URL schemes in the browser.",
    llmDescription:
      'open an application — actions: app <name> (notepad, calculator, vscode, spotify, steam…), run <anything> (any exe/script/document/folder by name or full path), url <full-url>',
    argHint: "app name or scheme",
    handler: async (arg, ctx) => {
      const msg = await desktopLaunchApp(arg);
      if (msg && !msg.startsWith("Couldn't")) return { ok: true, data: msg };
      // Not in the known-apps list — try the generic executor (any path/name).
      if (ctx.desktop) {
        const { desktopExecute } = await import("./desktop-bridge");
        const parts = arg.match(/(?:[^\s"]+|"[^"]*")+/g)?.map((p) => p.replace(/^"|"$/g, "")) ?? [];
        if (parts.length) {
          const r = await desktopExecute(parts[0]!, parts.slice(1));
          if (r && !r.startsWith("Couldn't")) return { ok: true, data: r };
        }
      }
      return ctx.sub("openapp", arg);
    },
  },
  {
    id: "execute",
    name: "Execute",
    category: "system",
    dangerous: true,
    description:
      "Launches ANY program, script, document or folder — by name or full path.",
    llmDescription:
      'execute/launch anything on the machine that open_app doesn\'t know — args: the program, script, document or folder (name or full path), optionally followed by quoted args. e.g. "C:\\Windows\\System32\\mspaint.exe", "python train.py", "D:\\Games\\game.exe"',
    argHint: "program or path [args...]",
    handler: async (arg) => {
      const { desktopExecute } = await import("./desktop-bridge");
      const parts =
        arg.match(/(?:[^\s"]+|"[^"]*")+/g)?.map((p) => p.replace(/^"|"$/g, "")) ?? [];
      if (!parts.length)
        return { ok: false, data: "Give me a program, script, document or folder to launch." };
      const r = await desktopExecute(parts[0]!, parts.slice(1));
      return r
        ? { ok: true, data: r }
        : { ok: false, data: "Executing arbitrary programs needs the desktop app — in a browser, try URL schemes instead." };
    },
  },
  {
    id: "see_act",
    name: "See & Act",
    category: "system",
    dangerous: true,
    description:
      "Vision-guided control: screenshots the screen, visually finds what you describe, then clicks/drags/draws on it.",
    llmDescription:
      'vision-guided computer use — take a screenshot, visually locate something on screen, then act on it. actions: click <what to find>, doubleclick <target>, rightclick <target>, drag <from what> to <to what>, draw <shape or stroke description>, find <target> (locate and hover without clicking)',
    argHint: "action + target description",
    handler: async (arg, ctx) => {
      const {
        desktopPicture,
        desktopScreenMetrics,
        desktopMouseMove,
        desktopMouseClick,
        desktopMouseDoubleClick,
        desktopMouseDrag,
        desktopMouseDraw,
      } = await import("./desktop-bridge");
      const { visionLocate, visionPath } = await import("./llm");
      const a = arg.trim();
      const m = a.match(/^(click|doubleclick|rightclick|drag|draw|find)\b([\s\S]*)$/i);
      if (!m)
        return {
          ok: false,
          data: 'Try: click "the send button" · doubleclick "file icon Notes" · drag "slider handle" to "the right end" · draw "a circle around the chart" · find "search box"',
        };
      const action = m[1]!.toLowerCase();
      const rest = m[2]!.trim().replace(/^[:\-]?\s*/, "");
      if (!ctx.desktop) {
        return {
          ok: false,
          data: "See & Act drives the real pointer — it needs the desktop app, or the Android app with root granted (KernelSU/Magisk). In a browser, Screen & Camera can show the screen but not act on it.",
        };
      }
      const shot = await desktopPicture();
      if (!shot)
        return { ok: false, data: "Couldn't capture the desktop for vision." };
      // The vision model reads the screenshot; the mouse commands run in the
      // OS coordinate space. Ask the bridge for that space and scale exactly.
      const metrics = await desktopScreenMetrics();
      const mouseW = metrics?.width ?? shot.width;
      const mouseH = metrics?.height ?? shot.height;
      const sx = shot.width / mouseW;
      const sy = shot.height / mouseH;
      const toLogical = (p: { x: number; y: number }) => ({
        x: Math.round(p.x / sx),
        y: Math.round(p.y / sy),
      });
      if (action === "draw") {
        const path = await visionPath(
          ctx.llm,
          shot.data_uri,
          shot.width,
          shot.height,
          rest || "draw the requested stroke",
        );
        if (path.error || !path.points)
          return { ok: false, data: path.error ?? "Couldn't plan a path." };
        const pts = path.points.map(toLogical);
        const r = await desktopMouseDraw(pts);
        return r
          ? { ok: true, data: `Drew the stroke (${pts.length} points) — done.` }
          : { ok: false, data: "Drawing failed." };
      }
      // All other actions need at least one located target.
      const locate = async (desc: string) => {
        const res = await visionLocate(
          ctx.llm,
          shot.data_uri,
          shot.width,
          shot.height,
          desc,
        );
        if (res.error || !res.target) throw new Error(res.error ?? "locate failed");
        return res.target;
      };
      try {
        if (action === "drag") {
          const dm = rest.match(/^(.*?)\s+(?:to|→|->)\s+(.+)$/i);
          if (!dm)
            return { ok: false, data: 'Drag needs two targets: drag "<from what>" to "<to what>".' };
          const from = await locate(dm[1]!.trim().replace(/^"|"$/g, ""));
          const to = await locate(dm[2]!.trim().replace(/^"|"$/g, ""));
          const r = await desktopMouseDrag(
            toLogical(from).x, toLogical(from).y,
            toLogical(to).x, toLogical(to).y,
          );
          return r
            ? { ok: true, data: `Dragged "${from.description}" → "${to.description}".` }
            : { ok: false, data: "Drag failed." };
        }
        const target = await locate(rest.replace(/^"|"$/g, ""));
        const pt = toLogical(target);
        await desktopMouseMove(pt.x, pt.y);
        if (action === "find") {
          return { ok: true, data: `Found "${target.description}" at (${target.x}, ${target.y}) — hovering there now.` };
        }
        if (action === "click") {
          const r = await desktopMouseClick("left");
          return r ? { ok: true, data: `Clicked "${target.description}".` } : { ok: false, data: "Click failed." };
        }
        if (action === "doubleclick") {
          const r = await desktopMouseDoubleClick();
          return r ? { ok: true, data: `Double-clicked "${target.description}".` } : { ok: false, data: "Double-click failed." };
        }
        const r = await desktopMouseClick("right");
        return r ? { ok: true, data: `Right-clicked "${target.description}".` } : { ok: false, data: "Right-click failed." };
      } catch (e) {
        return { ok: false, data: e instanceof Error ? e.message : "Vision locate failed." };
      }
    },
  },
  {
    id: "computer_settings",
    name: "Computer Settings",
    category: "system",
    description:
      "Volume & media playback via real media keys on desktop; brightness/wifi/power guidance.",
    llmDescription:
      'adjust system settings — actions: volume <up|down|mute>, media <play|next|prev>, brightness <up|down>, wifi, power',
    argHint: "volume|media|brightness|wifi|power",
    handler: async (arg, ctx) => {
      const a = arg.toLowerCase();
      if (ctx.desktop) {
        const { desktopKeyPress } = await import("./desktop-bridge");
        if (a.includes("vol")) {
          const key = a.includes("mute")
            ? "volumemute"
            : a.includes("down")
              ? "volumedown"
              : "volumeup";
          const r = await desktopKeyPress(key);
          if (r) return { ok: true, data: r };
        }
        if (/media|play|music/.test(a)) {
          const key = a.includes("next")
            ? "medianext"
            : a.includes("prev")
              ? "mediaprev"
              : "mediaplaypause";
          const r = await desktopKeyPress(key);
          if (r) return { ok: true, data: r };
        }
      }
      if (a.includes("vol")) {
        return {
          ok: true,
          data: "Browsers can't change system volume — install the desktop app for real volume control, or use your keyboard media keys.",
        };
      }
      if (/media|play|music/.test(a)) {
        return {
          ok: true,
          data: "Browsers can't send media keys — install the desktop app for real play/pause/skip control.",
        };
      }
      if (a.includes("bright")) {
        return {
          ok: true,
          data: "Brightness is controlled by your display/OS power system — use your keyboard brightness keys or the system settings panel (a web/desktop app can't change it directly).",
        };
      }
      if (a.includes("wifi") || a.includes("wi-fi")) {
        return {
          ok: true,
          data: "WiFi is OS-level. Open the network panel from your system tray / menu bar.",
        };
      }
      return {
        ok: true,
        data: "Power settings live in the OS control panel; a web page can't change them.",
      };
    },
  },
  {
    id: "computer_control",
    name: "Computer Control",
    category: "system",
    dangerous: true,
    description:
      "Move/click the mouse, scroll, press keys, type — real control in the desktop app.",
    llmDescription:
      'control keyboard and mouse — actions: move <x> <y> | moveby <dx> <dy> | click [left|right|middle] | scroll <amount> | key <name|char> (enter, tab, escape, f5, volumeup…) | type <text>',
    argHint: "action + args",
    handler: async (arg) => {
      const { desktopMouseMove, desktopMouseClick, desktopMouseScroll, desktopKeyPress, desktopTypeText } =
        await import("./desktop-bridge");
      const a = arg.trim();
      const m = a.match(/^(move|moveby|click|scroll|key|type)\b\s*(.*)$/i);
      if (!m) return { ok: false, data: 'Try: move 500 300 · moveby -100 0 · click right · scroll 3 · key enter · type "hello there"' };
      const [, cmd, rest] = m;
      if (/^move$/i.test(cmd)) {
        const [x, y] = rest.split(/[ ,]+/).map(Number);
        if (Number.isNaN(x) || Number.isNaN(y)) return { ok: false, data: "move needs x y coordinates" };
        const r = await desktopMouseMove(x, y);
        return r ? { ok: true, data: r } : { ok: false, data: "Mouse control needs the desktop app (browser tabs can't move the cursor)." };
      }
      if (/^moveby$/i.test(cmd)) {
        const [dx, dy] = rest.split(/[ ,]+/).map(Number);
        if (Number.isNaN(dx) || Number.isNaN(dy)) return { ok: false, data: "moveby needs dx dy offsets" };
        const r = await desktopMouseMove(dx, dy, true);
        return r ? { ok: true, data: r } : { ok: false, data: "Mouse control needs the desktop app." };
      }
      if (/^click$/i.test(cmd)) {
        const btn = rest.toLowerCase();
        const r = await desktopMouseClick(btn === "right" || btn === "middle" ? btn : "left");
        return r ? { ok: true, data: r } : { ok: false, data: "Mouse control needs the desktop app." };
      }
      if (/^scroll$/i.test(cmd)) {
        const n = Number(rest);
        if (Number.isNaN(n)) return { ok: false, data: "scroll needs an amount (positive = up, negative = down)" };
        const r = await desktopMouseScroll(n * 120);
        return r ? { ok: true, data: r } : { ok: false, data: "Scroll control needs the desktop app." };
      }
      if (/^key$/i.test(cmd)) {
        if (!rest) return { ok: false, data: "key needs a name: enter, tab, escape, f5, volumeup, or a single character" };
        const r = await desktopKeyPress(rest);
        return r ? { ok: true, data: r } : { ok: false, data: "Keyboard control needs the desktop app." };
      }
      // type
      const r = await desktopTypeText(rest);
      return r ? { ok: true, data: r } : { ok: false, data: "Text injection needs the desktop app." };
    },
  },
  {
    id: "desktop_control",
    name: "Desktop Control",
    category: "system",
    description:
      "Takes a screenshot of your actual desktop and shows it in the viewer.",
    llmDescription:
      'see the desktop — actions: picture (screenshot of the real desktop, shown in the viewer)',
    argHint: "picture",
    handler: async (arg) => {
      const { desktopPicture } = await import("./desktop-bridge");
      if (!/picture|screenshot|see|shot/i.test(arg) && arg.trim() !== "") {
        return { ok: false, data: 'Try "picture" to capture the desktop.' };
      }
      const shot = await desktopPicture();
      if (!shot) {
        return { ok: false, data: "Desktop capture needs the desktop app — in a browser, use the Screen tool instead." };
      }
      return {
        ok: true,
        data: `Desktop captured (${shot.width}×${shot.height}) — displayed in the viewer.`,
        image: shot.data_uri,
      };
    },
  },

  // ============ FILES & CODE ============
  {
    id: "file_controller",
    name: "File Controller",
    category: "files",
    description: "List, read, write, rename, move and delete local files.",
    llmDescription:
      'local file operations on the connected workspace — actions: list [path], read <path>, write <path> with <text>, mkdir <path>, rename <a> to <b>, move <a> to <dir>, delete <path>, search <term>, undo, zip <sources> into <name>.zip, unzip <archive> [into <folder>], hash <path>, duplicates [*.<ext>] [delete [confirm]]',
    argHint: "action + args",
    handler: async (arg, ctx) => ctx.sub("fs", arg),
  },
  {
    id: "file_processor",
    name: "File Processor",
    category: "files",
    description: "Reads a local file and summarizes its content.",
    llmDescription: "read a local file and summarize what it contains",
    argHint: "file path",
    handler: async (arg, ctx) => ctx.sub("fs", `read ${arg}`),
  },
  {
    id: "code_helper",
    name: "Code Helper",
    category: "files",
    description:
      "Reads a code file and asks the local LLM to review / explain it.",
    llmDescription:
      "review or explain code — reads a code file from the workspace and analyzes it",
    argHint: "file path",
    handler: async (arg, ctx) => ctx.sub("code", arg),
  },
  {
    id: "developer_agent",
    name: "Developer Agent",
    category: "files",
    description:
      "Multi-step dev helper: scans the workspace, then reviews with the LLM.",
    llmDescription:
      "run developer tasks on the workspace — scans project files and reports structure / issues",
    argHint: "task description",
    handler: async (arg, ctx) => ctx.sub("dev", arg),
  },

  // ============ COMMUNICATION ============
  {
    id: "send_message",
    name: "Send Message",
    category: "comms",
    description: "Opens a pre-filled email (mailto) — no account access.",
    llmDescription:
      'send a message — actions: email <address> about <text>, whatsapp <text> (opens share), sms <text>',
    argHint: "action + text",
    handler: async (arg, ctx) => ctx.sub("send", arg),
  },
  {
    id: "reminder",
    name: "Reminder",
    category: "comms",
    description: "Schedules OS notifications (works while the tab is open).",
    llmDescription:
      'set a reminder — args: "<minutes> <message>", e.g. "20 stand up" or "in 5 drink water"',
    argHint: "minutes + message",
    handler: async (arg, ctx) => ctx.sub("remind", arg),
  },

  // ============ UTILITIES ============
  {
    id: "flight_finder",
    name: "Flight Finder",
    category: "utilities",
    description: "Opens flight search for your route (Google Flights).",
    llmDescription:
      'search flights — args: "<from> to <to>", e.g. "Berlin to Tokyo"',
    argHint: "from to to",
    handler: async (arg, ctx) => ctx.sub("flights", arg),
  },
  {
    id: "game_updater",
    name: "Game Updater",
    category: "utilities",
    description:
      "Opens Steam / Epic download pages; deep library scanning needs the desktop bridge.",
    llmDescription:
      'game updates — actions: steam (open Steam), epic (open Epic Games); note real library scanning needs a native bridge',
    argHint: "steam|epic",
    handler: async (arg, ctx) => ctx.sub("games", arg),
  },
  {
    id: "background_monitor",
    name: "Background Monitor",
    category: "utilities",
    description:
      "Watches a topic and reports new results while the console is open.",
    llmDescription: 'watch a topic in the background — args: "<topic>"',
    argHint: "topic",
    handler: async (arg, ctx) => ctx.sub("monitor", arg),
  },
  {
    id: "proactive_checkins",
    name: "Proactive Check-ins",
    category: "utilities",
    description: "Time & context-aware nudges while the console is open.",
    llmDescription:
      'schedule proactive check-ins — args: "<minutes> <nudge text>"',
    argHint: "minutes + text",
    handler: async (arg, ctx) => ctx.sub("checkin", arg),
  },

  // ============ MEMORY ============
  {
    id: "remember",
    name: "Remember",
    category: "utilities",
    description: "Saves a fact to JARVIS's persistent local memory (survives restarts).",
    llmDescription:
      'save a durable fact about the user to persistent memory — args: the fact as a short sentence, e.g. "User\'s laptop is a Legion 5" or "User prefers short answers". Use this whenever the user shares lasting personal info.',
    argHint: "fact to remember",
    handler: async (arg) => {
      const { remember } = await import("./memory");
      return remember(arg, "fact");
    },
  },
  {
    id: "list_memory",
    name: "Memory",
    category: "utilities",
    description: "Shows everything JARVIS remembers (stored only on this device).",
    llmDescription:
      'show what is in memory — actions: all (list everything), search <term>, or forget <term|all>',
    argHint: "all | search <term> | forget <term>",
    handler: async (arg) => {
      const { recall, memorySummary, forget } = await import("./memory");
      const a = arg.trim();
      if (/^forget\b/i.test(a)) {
        return forget(a.replace(/^forget\s*/i, ""));
      }
      if (/^(search|find)\b/i.test(a)) {
        const hits = recall(a.replace(/^(search|find)\s*/i, ""));
        return {
          ok: true,
          data: hits.length
            ? `Found in memory:\n${hits.map((h) => `• ${h.text}`).join("\n")}`
            : "Nothing in memory matches that.",
        };
        }
      return { ok: true, data: memorySummary() };
    },
  },

  {
    id: "bulk_rename",
    name: "Bulk Rename",
    category: "files",
    description:
      "Renames every matching file in the workspace in one go (e.g. all .jpg → trip-1, trip-2…).",
    llmDescription:
      'bulk rename workspace files — args: pattern and new base, e.g. "*.jpg to trip-" renames every jpg to trip-1.jpg, trip-2.jpg…; never overwrites existing files',
    argHint: '"*.jpg to trip-"',
    handler: async (arg, ctx) => ctx.sub("bulkrename", arg),
  },
  {
    id: "transcript_export",
    name: "Transcript Export",
    category: "utilities",
    description: "Saves this conversation as a Markdown file download.",
    llmDescription:
      'export/save the current conversation transcript as a Markdown file — args: "" ',
    argHint: "",
    handler: async (_arg, ctx) => ctx.sub("export", ""),
  },
  {
    id: "focus_mode",
    name: "Focus Mode",
    category: "utilities",
    description: "HUD focus timer with a notification when the session ends.",
    llmDescription:
      'start a focus/pomodoro timer — args: minutes (default 25), e.g. "25". I\'ll notify when it completes.',
    argHint: "minutes",
    handler: async (arg, ctx) => ctx.sub("focus", arg),
  },

  // ============ SELF-EXTENSION (meta tools) ============
  {
    id: "make_tool",
    name: "Make Tool",
    category: "utilities",
    description:
      "Lets JARVIS write and install a brand-new tool at runtime when none of the existing tools fit.",
    llmDescription:
      'CREATE A NEW TOOL when no existing tool can do the job — writes sandboxed JS that runs with jv.fetchJson(url, init?), jv.fetchText, jv.open(url), jv.notify(title, body), jv.desktop, jv.desktopCommand(cmd, payload). args JSON: {"name":"...", "description":"...", "argHint":"...", "code":"return jv.fetchJson(...).then(...)"}. The code is the BODY of an async (args, jv) function and must RETURN a string or object with the result. Prefer small, focused tools; the tool is instantly available for future requests.',
    argHint: 'JSON: name, description, argHint, code',
    handler: async (arg, ctx) => {
      const { savePlugin } = await import("./plugins");
      const parsed = tryParsePluginSpec(String(arg));
      if (!parsed)
        return {
          ok: false,
          data:
            'make_tool needs JSON with name, description and code — e.g. {"name":"HN Top","description":"Fetch top Hacker News stories","argHint":"number of stories","code":"const d = await jv.fetchJson(\\\"https://hacker-news.firebaseio.com/v0/topstories.json\\\"); const ids = d.slice(0, Number(args) || 5); const stories = await Promise.all(ids.map(i => jv.fetchJson(\\\"https://hacker-news.firebaseio.com/v0/item/\\\" + i + \\\".json\\\"))); return stories.map(s => s.title + \\\" — \\\" + s.url).join(\\\"\\\\n\\\");"}',
        };
      const r = await savePlugin({ ...parsed, source: "jarvis" });
      if (r.ok) ctx.notify("JARVIS installed a new tool", parsed.name);
      return r;
    },
  },
  {
    id: "list_plugins",
    name: "Installed Tools",
    category: "utilities",
    description: "Lists the custom tools JARVIS (or you) have installed.",
    llmDescription: "list the custom plugins/tools that have been installed at runtime",
    argHint: "",
    handler: async () => {
      const { listPlugins } = await import("./plugins");
      const plugins = await listPlugins();
      if (!plugins.length)
        return { ok: true, data: "No custom tools installed yet. Use make_tool to create one." };
      return {
        ok: true,
        data: plugins
          .map((p) => `• ${p.name} (${p.id}) — ${p.description}`)
          .join("\n"),
      };
    },
  },
  {
    id: "remove_tool",
    name: "Remove Tool",
    category: "utilities",
    description: "Uninstalls a custom tool that was added at runtime.",
    llmDescription:
      'uninstall a previously created plugin — args: the plugin id (e.g. "hn-top")',
    argHint: "plugin id",
    handler: async (arg) => {
      const { removePlugin, listPlugins } = await import("./plugins");
      const id = arg.trim().replace(/^plugin\./, "");
      const all = await listPlugins();
      if (!all.some((p) => p.id === id))
        return {
          ok: false,
          data: `No plugin called "${id}". Installed: ${all.map((p) => p.id).join(", ") || "none"}.`,
        };
      await removePlugin(id);
      return { ok: true, data: `Tool "${id}" removed.` };
    },
  },
  {
    id: "install_tool",
    name: "Install Software",
    category: "system",
    dangerous: true,
    description:
      "Installs a real Windows program via winget (desktop app) — JARVIS sets it up itself.",
    llmDescription:
      'install a real program on Windows via the winget package manager so a new capability becomes available — args: package name or id, e.g. "7zip.7zip", "Python.Python.3.12", "GIMP.GIMP". Only offer this when the user agrees to install software. Desktop app only.',
    argHint: "winget package id",
    handler: async (arg) => {
      const pkg = arg.trim();
      if (!pkg)
        return { ok: false, data: "Give me a winget package id or name, e.g. \"7zip.7zip\"." };
      const { isDesktop, desktopExecute } = await import("./desktop-bridge");
      if (!isDesktop()) {
        return {
          ok: false,
          data: "Installing software needs the desktop app (winget is a Windows command).",
        };
      }
      const r = await desktopExecute("winget", [
        "install",
        "--id",
        pkg,
        "--silent",
        "--accept-package-agreements",
        "--accept-source-agreements",
      ]);
      if (r && !r.startsWith("Execute failed") && !r.startsWith("Couldn't")) {
        return {
          ok: true,
          data: `Installing ${pkg} with winget in the background. I'll be able to use it once setup finishes — try again in a minute or two.`,
        };
      }
      return {
        ok: false,
        data:
          (r ?? "") + " — winget may not be available; open a terminal and run: winget install " + pkg,
      };
    },
  },
];

/** Parse a make_tool spec out of the model's args (tolerates fenced JSON). */
function tryParsePluginSpec(
  raw: string,
): { name: string; description: string; argHint?: string; code: string } | null {
  const fenced = raw.match(/```(?:json)?\s*([\s\S]*?)```/);
  const candidate = (fenced ? fenced[1] : raw).trim();
  const start = candidate.indexOf("{");
  const end = candidate.lastIndexOf("}");
  if (start === -1 || end <= start) return null;
  try {
    const obj = JSON.parse(candidate.slice(start, end + 1)) as {
      name?: unknown;
      description?: unknown;
      argHint?: unknown;
      code?: unknown;
    };
    if (typeof obj.name !== "string" || typeof obj.code !== "string") return null;
    return {
      name: obj.name,
      description:
        typeof obj.description === "string" ? obj.description : `Custom tool: ${obj.name}`,
      argHint: typeof obj.argHint === "string" ? obj.argHint : undefined,
      code: obj.code,
    };
  } catch {
    return null;
  }
}

export function toolsForLlm(): ToolSpecLike[] {
  return TOOLS.map((t) => ({
    id: t.id,
    description: t.llmDescription,
    args: t.argHint ? `"${t.argHint}"` : undefined,
  }));
}

export interface ToolSpecLike {
  id: string;
  description: string;
  args?: string;
}

export function findTool(id: string): JarvisTool | undefined {
  return TOOLS.find((t) => t.id === id);
}

/** Execute a tool by id with a free-form arg string. */
export async function executeTool(
  id: string,
  arg: string,
  ctx: ToolContext,
): Promise<ToolResult> {
  const tool = findTool(id);
  if (!tool) {
    return { ok: false, data: `Unknown tool "${id}".` };
  }
  if (!tool.handler) {
    return {
      ok: false,
      data: `"${tool.name}" needs a native desktop bridge — a browser tab can't control the OS at that level.`,
    };
  }
  // Dangerous tools pause here and ask the user. The question text is built
  // from the concrete tool + args (describeDangerousAction), so whatever the
  // model chose is what gets described — nothing scripted, nothing assumed.
  let autoApproved = false;
  let danger: { title: string; detail: string } | null = null;
  if (tool.dangerous) {
    danger = describeDangerousAction(id, arg);
    if (ctx.confirmAction) {
      const allowed = await ctx.confirmAction(danger.title, danger.detail).catch(() => false);
      if (!allowed) {
        return {
          ok: false,
          data: `Cancelled — the user did not approve "${danger.title}". Do not retry the same action; ask the user what they'd like instead.`,
        };
      }
      // Only a call that ran WITHOUT prompting counts as auto-approved.
      autoApproved = ctx.trustMode === true;
    }
  }
  // Android: re-verify root RIGHT before a root-gated action runs. KernelSU
  // grants can be session-only or revoked — probing `su id` here (and popping
  // the grant dialog if it lapsed) is why a command stops failing with
  // "root access not available" while the card still says granted.
  if (tool.dangerous && isAndroid()) {
    const root = await ensureRootForCommand();
    if (!root.ok) {
      return { ok: false, data: root.message ?? "Root access isn't available right now." };
    }
  }
  // Drop any launch handle left over from a non-tool file action before this one runs.
  consumeFileUndo();
  let result: ToolResult;
  try {
    result = await tool.handler(arg, ctx);
  } catch (e) {
    result = {
      ok: false,
      data: e instanceof Error ? e.message : "Tool execution failed.",
    };
  }
  // Drain the undo handle on every call so it can't attach to a later action.
  const undo = consumeFileUndo();
  if (autoApproved && danger) {
    ctx.onAutoApproved?.({
      toolId: id,
      title: danger.title,
      detail: danger.detail,
      ok: result.ok,
      undo: result.ok ? (undo ?? undefined) : undefined,
    });
  }
  return result;
}
