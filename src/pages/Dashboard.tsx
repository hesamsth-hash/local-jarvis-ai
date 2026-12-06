import { AnimatePresence, motion } from "framer-motion";
import {
  Activity,
  AudioLines,
  BrainCircuit,
  Cpu,
  Brain,
  Download,
  FolderOpen,
  History,
  Menu,
  Puzzle,
  Send,
  ShieldCheck,
  Square,
  Terminal,
  HardDrive,
  Volume2,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useAuth } from "@/hooks/use-auth";
import { useNavigate } from "react-router";import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsContent } from "@/components/ui/tabs";
import { Textarea } from "@/components/ui/textarea";
import { ChatPanel } from "@/components/jarvis/ChatPanel";
import { FileDeck } from "@/components/jarvis/FileDeck";
import { JarvisOrb } from "@/components/jarvis/JarvisOrb";
import { AlertDialog, AlertDialogAction, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from "@/components/ui/alert-dialog";
import { MediaViewer } from "@/components/jarvis/MediaViewer";
import { MemoryPanel } from "@/components/jarvis/MemoryPanel";
import { SessionBrief } from "@/components/jarvis/SessionBrief";
import { SystemMeters } from "@/components/jarvis/SystemMeters";
import { ModelSettings } from "@/components/jarvis/ModelSettings";
import { PluginBay } from "@/components/jarvis/PluginBay";
import { VoiceControls } from "@/components/jarvis/VoiceControls";
import { useJarvis } from "@/components/jarvis/useJarvis";
import { usePwaInstall } from "@/hooks/use-pwa-install";
import {
  desktopSystemInfo,
  isDesktop,
  onDesktopStats,
  startDesktopStats,
  type DesktopSystemInfo,
} from "@/lib/jarvis/desktop-bridge";
import type { VoiceState } from "@/lib/jarvis/types";
import { recall } from "@/lib/jarvis/memory";
import { cn } from "@/lib/utils";

type PanelId = "voice" | "brain" | "tools" | "memory" | "files" | "log";

// One entry per tool panel — these are the buttons in the title bar.
const PANELS: {
  id: PanelId;
  label: string;
  icon: React.ComponentType<{ className?: string }>;
}[] = [
  { id: "voice", label: "Voice", icon: Volume2 },
  { id: "brain", label: "Brain", icon: BrainCircuit },
  { id: "tools", label: "Tools", icon: Puzzle },
  { id: "memory", label: "Memory", icon: Brain },
  { id: "files", label: "Files", icon: FolderOpen },
  { id: "log", label: "Log", icon: History },
];

export default function Dashboard() {
  const jarvis = useJarvis();
  const { user, signOut } = useAuth();
  const navigate = useNavigate();
  const { canInstall, install, standalone } = usePwaInstall();
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const [booting, setBooting] = useState(!isDesktop());
  const [sysInfo, setSysInfo] = useState<DesktopSystemInfo | null>(null);
  // The five tool panels live behind the title-bar buttons now, so only one is
  // ever mounted and the console can close them entirely.
  const [panel, setPanel] = useState<PanelId | null>(null);
  // The six panel buttons live behind one corner button now, in a slide-over.
  const [menuOpen, setMenuOpen] = useState(false);
  const activePanel = PANELS.find((item) => item.id === panel) ?? null;
  // Greeting + tagline are picked ONCE per session — not per render. With the
  // live stats chip re-rendering every 2s, per-render picks would flicker.
  const [greet] = useState(() => greeting());
  const [tagline] = useState(() => pick(TAGLINES));

  // Live CPU/RAM from the native bridge. The stream never started before, so
  // the readouts sat frozen; start it once and fall back to polling when the
  // platform (pywebview) has no stream.
  useEffect(() => {
    if (!isDesktop()) return;
    let streamed = false;
    const off = onDesktopStats((info) => {
      streamed = true;
      setSysInfo(info);
    });
    void startDesktopStats();
    let poll: ReturnType<typeof setInterval> | null = null;
    const kick = setTimeout(() => {
      if (streamed) return;
      void desktopSystemInfo().then((info) => info && setSysInfo(info));
      poll = setInterval(() => {
        void desktopSystemInfo().then((info) => info && setSysInfo(info));
      }, 3000);
    }, 1600);
    return () => {
      off();
      clearTimeout(kick);
      if (poll) clearInterval(poll);
    };
  }, []);

  useEffect(() => {
    const t = setTimeout(() => setBooting(false), 1300);
    return () => clearTimeout(t);
  }, []);

  useEffect(() => {
    // preventScroll: plain focus() yanked the whole console down to the input.
    inputRef.current?.focus({ preventScroll: true });
  }, []);

  // Escape closes the panel drawer, like any native menu.
  useEffect(() => {
    if (!menuOpen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setMenuOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [menuOpen]);

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      jarvis.submit();
    }
  };

  const handleSignOut = async () => {
    await signOut();
    navigate("/");
  };

  return (
    <div className="bg-grid scanlines relative flex min-h-[100dvh] flex-col bg-background text-foreground lg:h-[100dvh] lg:min-h-0 lg:overflow-hidden">
      <div className="aurora" />

      {/* Boot sequence — pure overlay, native builds start instantly */}
      <AnimatePresence>
        {booting && (
          <motion.div
            key="boot"
            exit={{ opacity: 0 }}
            transition={{ duration: 0.4 }}
            className="fixed inset-0 z-[100] flex flex-col items-center justify-center gap-6 bg-background"
          >
            <div className="relative h-24 w-72 overflow-hidden">
              <div className="boot-scan" />
              <p className="glitch-flicker font-display text-3xl font-bold tracking-[0.18em] text-primary text-glow">
                J.A.R.V.I.S
              </p>
            </div>
            <div className="space-y-1 font-mono text-[11px] text-muted-foreground">
              <p>&gt; NEURAL CORE .......... ONLINE</p>
              <p>&gt; VOICE ENGINES ........ STANDBY</p>
              <p>&gt; {isAndroidLabel()}</p>
              <p className="text-primary">
                &gt; {BOOT_LINES[Math.floor(Math.random() * BOOT_LINES.length)]}
              </p>
            </div>
          </motion.div>
        )}
      </AnimatePresence>

      {/* Title strip — the concept keeps one slim bar, not a toolbar. */}
      <header className="relative z-10 shrink-0 border-b border-primary/15 bg-background/60 backdrop-blur">
        <div className="hud-line absolute inset-x-0 bottom-0" />
        <div className="mx-auto flex w-full max-w-7xl flex-wrap items-center justify-between gap-3 px-4 py-2.5 sm:px-6">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="flex size-7 shrink-0 items-center justify-center rounded-sm border border-primary/30 bg-primary/10 text-primary">
              <Cpu className="size-3.5" />
            </span>
            <div className="min-w-0 leading-tight">
              <p className="glitch-flicker font-display text-[11px] font-bold tracking-[0.3em] text-primary text-glow">
                J.A.R.V.I.S
              </p>
              <p className="font-mono text-[9px] uppercase tracking-[0.3em] text-muted-foreground">
                local console
              </p>
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-2">
            {canInstall && !standalone && (
              <Button
                variant="outline"
                size="sm"
                className="h-8 gap-1.5 rounded-md border-primary/30 px-3 font-mono text-xs uppercase tracking-wider text-primary hover:bg-primary/10"
                onClick={() => void install()}
              >
                <Download className="size-3.5" />
                Install
              </Button>
            )}
            {/* Native builds have no cloud account — no account UI at all. */}
            {!isDesktop() && (
              <>
                {user?.name || user?.email ? (
                  <span className="hidden truncate rounded-md border-border bg-muted px-3 py-1 font-mono text-xs text-muted-foreground sm:block">
                    {user?.name ?? user?.email}
                  </span>
                ) : null}
                <Button
                  variant="outline"
                  size="sm"
                  className="h-8 rounded-md border-primary/30 px-3 font-mono text-xs uppercase tracking-wider text-primary hover:bg-primary/10"
                  onClick={handleSignOut}
                >
                  Sign out
                </Button>
              </>
            )}
            <motion.button
              type="button"
              aria-label="Open panels"
              aria-expanded={menuOpen}
              title="Panels"
              onClick={() => setMenuOpen((open) => !open)}
              whileTap={{ scale: 0.92 }}
              transition={{ type: "spring", stiffness: 440, damping: 26 }}
              className={cn(
                "relative ml-1 flex size-9 items-center justify-center rounded-sm border transition-colors",
                menuOpen || panel
                  ? "border-primary/50 bg-primary/15 text-primary"
                  : "border-primary/25 text-muted-foreground hover:border-primary/50 hover:text-primary",
              )}
            >
              <Menu className="size-4" />
              {panel && !menuOpen && (
                <span className="absolute right-1 top-1 size-1.5 rounded-full bg-primary shadow-[0_0_6px_var(--primary)]" />
              )}
            </motion.button>
          </div>
        </div>
      </header>

      {/* Corner button → slide-over with one entry per panel. */}
      <AnimatePresence>
        {menuOpen && (
          <motion.div
            key="panel-menu"
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.18 }}
            className="fixed inset-0 z-40 flex justify-end"
          >
            <button
              type="button"
              aria-label="Close panels"
              onClick={() => setMenuOpen(false)}
              className="absolute inset-0 cursor-default bg-background/70 backdrop-blur-sm"
            />
            <motion.nav
              initial={{ x: "100%" }}
              animate={{ x: 0 }}
              exit={{ x: "100%" }}
              transition={{ type: "spring", stiffness: 300, damping: 32 }}
              className="relative flex h-full w-[min(19rem,86vw)] flex-col border-l border-primary/25 bg-background/95"
              aria-label="Panels"
            >
              <div className="flex items-center justify-between border-b border-primary/15 px-4 py-3">
                <p className="font-mono text-[10px] uppercase tracking-[0.3em] text-primary">
                  panels
                </p>
                <button
                  type="button"
                  aria-label="Close panels"
                  onClick={() => setMenuOpen(false)}
                  className="rounded-sm p-1 text-muted-foreground transition-colors hover:bg-primary/10 hover:text-primary"
                >
                  <X className="size-4" />
                </button>
              </div>
              <ul className="flex-1 space-y-1 overflow-y-auto p-3">
                {PANELS.map(({ id, icon: Icon, label }, index) => {
                  const active = panel === id;
                  return (
                    <motion.li
                      key={id}
                      initial={{ opacity: 0, x: 16 }}
                      animate={{ opacity: 1, x: 0 }}
                      transition={{ delay: 0.04 * index, stiffness: 400, type: "spring" }}
                    >
                      <button
                        type="button"
                        aria-pressed={active}
                        onClick={() => {
                          setPanel((current) => (current === id ? null : id));
                          setMenuOpen(false);
                        }}
                        className={cn(
                          "group flex w-full items-center gap-3 rounded-sm border px-3 py-2.5 text-left transition-colors",
                          active
                            ? "border-primary/50 bg-primary/15 text-primary"
                            : "border-transparent text-foreground/85 hover:border-primary/30 hover:bg-primary/5 hover:text-primary",
                        )}
                      >
                        <span
                          className={cn(
                            "flex size-8 shrink-0 items-center justify-center rounded-sm border",
                            active
                              ? "border-primary/50 bg-primary/15"
                              : "border-primary/20 bg-primary/5 group-hover:border-primary/40",
                          )}
                        >
                          <Icon className="size-4" />
                        </span>
                        <span className="min-w-0 flex-1">
                          <span className="block font-mono text-[11px] uppercase tracking-[0.22em]">
                            {label}
                          </span>
                          <span className="block font-mono text-[9px] uppercase tracking-wider text-muted-foreground">
                            {active ? "open · tap to close" : "tap to open"}
                          </span>
                        </span>
                        <span className="h-px w-6 bg-primary/40 opacity-0 transition-opacity group-hover:opacity-100" />
                      </button>
                    </motion.li>
                  );
                })}
              </ul>
              <p className="border-t border-primary/15 px-4 py-3 font-mono text-[9px] uppercase tracking-[0.2em] text-muted-foreground/60">
                esc closes · one panel at a time
              </p>
            </motion.nav>
          </motion.div>
        )}
      </AnimatePresence>

      <main className="relative z-10 mx-auto flex w-full max-w-7xl flex-1 flex-col px-4 pb-3 pt-3 sm:px-6 lg:min-h-0 lg:overflow-hidden">
        {/* Console stage — the reactor owns the middle; the rails carry readouts
            as bare mono text instead of boxed cards. */}
        <section className="hero-stage relative shrink-0 rounded-sm px-3 py-3 sm:px-6">
          <div className="grid grid-cols-2 items-start gap-6 lg:grid-cols-[minmax(0,168px)_minmax(0,1fr)_minmax(0,168px)] lg:items-center lg:gap-4">
            <ConsoleRail
              label="status"
              className="order-2 lg:order-1"
              rows={[
                { icon: ShieldCheck, key: "privacy", value: "100% local" },
                {
                  icon: HardDrive,
                  key: "workspace",
                  value: jarvis.rootLabel ?? "not connected",
                },
                {
                  icon: Terminal,
                  key: "commands",
                  value: jarvis.commandCount == null ? "—" : String(jarvis.commandCount),
                },
                {
                  icon: BrainCircuit,
                  key: "brain",
                  value:
                    jarvis.llmStatus === "online" && jarvis.llm.enabled
                      ? jarvis.llm.model || "llm online"
                      : "offline",
                },
              ]}
              footer={<SystemMeters info={sysInfo} />}
            />

            <div className="order-1 col-span-2 flex min-w-0 flex-col items-center gap-2 lg:order-2 lg:col-span-1">
              <h1 className="text-center font-mono text-[10px] font-normal uppercase tracking-[0.32em] text-primary/75">
                {greet}, {user?.name?.split(" ")[0] ?? "Sir"}
              </h1>
              <JarvisOrb
                state={jarvis.voiceState}
                enginesReady={
                  jarvis.engines.tts === "ready" || jarvis.engines.stt === "ready"
                }
                load={sysInfo ? sysInfo.cpu_usage_percent : null}
                onToggleListen={jarvis.toggleListening}
                size="hero"
                className="shrink-0"
              />
              <p className="max-w-sm text-center font-mono text-[10px] leading-relaxed text-muted-foreground/70">
                {tagline}
              </p>
            </div>

            <MicRail
              className="order-3"
              state={jarvis.voiceState}
              enginesReady={
                jarvis.engines.tts === "ready" || jarvis.engines.stt === "ready"
              }
              mode={
                jarvis.handsFree
                  ? "hands-free"
                  : jarvis.wakeWord
                    ? "wake word"
                    : "push to talk"
              }
            />
          </div>
        </section>

        <WaveRibbon state={jarvis.voiceState} />

        {/* Working band — everything hands-on lives below the stage. */}
        <div
          className={cn(
            "mt-3 grid items-start gap-4 lg:min-h-0 lg:flex-1",
            panel && "lg:grid-cols-[minmax(0,1fr)_minmax(0,390px)]",
          )}
        >
          <section className="flex min-w-0 flex-col gap-4 lg:min-h-0 lg:overflow-y-auto lg:pr-1">
          <SessionBrief
            voiceState={jarvis.voiceState}
            wakeWord={jarvis.wakeWord}
            handsFree={jarvis.handsFree}
            workspace={jarvis.rootLabel}
            memoryCount={recall("", 100).length}
            onCommand={(command) => void jarvis.process(command, "text")}
          />

          {/* Chat card */}
          <div className="hud-panel flex h-[clamp(190px,23vh,320px)] flex-col overflow-hidden rounded-md lg:h-auto lg:min-h-[200px] lg:flex-1">
            <div className="flex items-center justify-between border-b border-primary/15 px-4 py-2">
              <p className="font-mono text-[10px] uppercase tracking-[0.3em] text-muted-foreground">
                transcript
              </p>
              <span className="flex items-center gap-1.5 font-mono text-[10px] uppercase tracking-wider text-primary/70">
                <span className="relative flex size-1.5">
                  <span className="absolute inline-flex size-full animate-ping rounded-full bg-primary opacity-60" />
                  <span className="relative inline-flex size-1.5 rounded-full bg-primary" />
                </span>
                live feed
              </span>
            </div>
            <ChatPanel messages={jarvis.messages} busy={jarvis.busy} />

            <div className="border-t border-primary/15 p-3 sm:p-4">
              <div className="flex items-end gap-2">
                <Textarea
                  ref={inputRef}
                  value={jarvis.input}
                  onChange={(e) => jarvis.setInput(e.target.value)}
                  onKeyDown={handleKeyDown}
                  placeholder='Type a command — "weather in Berlin", "search fusion energy", "remind me in 20 minutes to stretch"…'
                  className="min-h-11 flex-1 resize-none rounded-md border-primary/25 font-mono text-sm placeholder:text-muted-foreground/60 focus-visible:ring-primary/40"
                  rows={1}
                  disabled={jarvis.busy}
                />
                {jarvis.voiceState === "listening" ? (
                  <Button
                    className="h-11 w-11 shrink-0 rounded-md"
                    onClick={jarvis.toggleListening}
                    aria-label="Stop recording"
                  >
                    <Square className="size-4" />
                  </Button>
                ) : (
                  <Button
                    className="h-11 w-11 shrink-0 rounded-md border-primary/30 text-primary hover:bg-primary/10"
                    variant="outline"
                    onClick={jarvis.toggleListening}
                    aria-label="Start voice input"
                  >
                    <AudioLines className="size-4" />
                  </Button>
                )}
                <Button
                  className="h-11 w-11 shrink-0 rounded-md"
                  onClick={jarvis.submit}
                  disabled={jarvis.busy || !jarvis.input.trim()}
                  aria-label="Send"
                >
                  <Send className="size-4" />
                </Button>
              </div>
            </div>
          </div>
        </section>

        {/* Right column */}
        <aside className="flex min-w-0 flex-col gap-4 lg:min-h-0 lg:overflow-hidden">
          {panel && activePanel && (
          <Tabs
            value={panel}
            onValueChange={(value) => setPanel(value as PanelId)}
            className="hud-panel flex min-h-0 flex-col rounded-md lg:max-h-full lg:flex-1"
          >
            <div className="flex items-center justify-between border-b border-primary/15 px-4 py-2">
              <p className="flex items-center gap-2 font-mono text-[10px] uppercase tracking-[0.3em] text-muted-foreground">
                <activePanel.icon className="size-3.5 text-primary" />
                {activePanel.label}
              </p>
              <button
                type="button"
                aria-label={`Close ${activePanel.label}`}
                onClick={() => setPanel(null)}
                className="rounded-sm p-1 text-muted-foreground transition-colors hover:bg-primary/10 hover:text-primary"
              >
                <X className="size-3.5" />
              </button>
            </div>
            <TabsContent value="voice" className="min-h-0 overflow-y-auto px-0 pb-3 lg:flex-1">
              <VoiceControls
                engines={jarvis.engines}
                voice={jarvis.voice}
                speed={jarvis.speed}
                autoSpeak={jarvis.autoSpeak}
                onVoiceChange={jarvis.setVoice}
                ttsKind={jarvis.ttsKind}
                onTtsKindChange={jarvis.setTtsKind}
                systemVoice={jarvis.systemVoice}
                systemVoices={jarvis.systemVoices}
                onSystemVoiceChange={jarvis.setSystemVoice}
                onSpeedChange={jarvis.setSpeed}
                onAutoSpeakChange={jarvis.setAutoSpeak}
                askBeforeRisky={jarvis.askBeforeRisky}
                onAskBeforeRiskyChange={jarvis.setAskBeforeRisky}
                autoApprovedLog={jarvis.autoApprovedLog}
                autoApprovedCount={jarvis.autoApprovedCount}
                onUndoAutoApproved={(id) => jarvis.undoAutoApproved(id)}
                onDownload={jarvis.loadEngines}
                wakeSupported={jarvis.wakeWordSupported()}
                wakeWord={jarvis.wakeWord}
                handsFree={jarvis.handsFree}
                onWakeWord={jarvis.enableWakeWord}
                onHandsFree={jarvis.enableHandsFree}
                audioOutput={jarvis.audioOutput}
                audioInput={jarvis.audioInput}
                voiceVolume={jarvis.voiceVolume}
                onAudioOutputChange={jarvis.changeAudioOutput}
                onAudioInputChange={jarvis.changeAudioInput}
                onVolumeChange={jarvis.changeVoiceVolume}
                onTestAudio={() =>
                  void jarvis.process("test voice", "text")
                }
              />
            </TabsContent>
            <TabsContent value="brain" className="min-h-0 overflow-y-auto px-0 pb-3 lg:flex-1">
              <ModelSettings
                config={jarvis.llm}
                status={jarvis.llmStatus}
                models={jarvis.models}
                onChange={jarvis.setLlm}
                onTest={() => void jarvis.handleTestLlm()}
              />
            </TabsContent>
            <TabsContent value="tools" className="min-h-0 max-h-[520px] overflow-y-auto px-0 pb-3 lg:max-h-none lg:flex-1">
              <AutostartToggle />
              <PluginBay
                disabledTools={jarvis.disabledTools}
                onToggleTool={jarvis.toggleTool}
                plugins={jarvis.plugins}
                onRemovePlugin={jarvis.uninstallPlugin}
              />
            </TabsContent>
            <TabsContent value="memory" className="min-h-0 max-h-[420px] overflow-y-auto px-0 pb-3 lg:max-h-none lg:flex-1">
              <MemoryPanel />
            </TabsContent>
            <TabsContent value="log" className="min-h-0 overflow-y-auto px-0 pb-3 lg:flex-1">
              <ScrollArea className="h-[clamp(230px,26vh,330px)]">
                <div className="space-y-1 p-2">
                  {(jarvis.history ?? []).length === 0 && (
                    <p className="p-4 text-center font-mono text-xs text-muted-foreground">
                      No commands executed yet.
                    </p>
                  )}
                  <AnimatePresence initial={false}>
                    {(jarvis.history ?? []).map((h) => (
                      <motion.div
                        key={h._id}
                        initial={{ opacity: 0, y: 4 }}
                        animate={{ opacity: 1, y: 0 }}
                        className="flex items-start gap-2.5 rounded-sm px-2.5 py-2 transition-colors hover:bg-primary/5"
                      >
                        <span
                          className={cn(
                            "mt-1.5 size-1.5 shrink-0 rounded-full",
                            h.ok
                              ? "bg-emerald-500 shadow-[0_0_6px_theme(colors.emerald.500)]"
                              : "bg-destructive shadow-[0_0_6px_theme(colors.red.500)]",
                          )}
                        />
                        <div className="min-w-0 flex-1">
                          <p className="truncate font-mono text-xs">{h.input}</p>
                          <p className="truncate font-mono text-[10px] text-muted-foreground">
                            {h.intent ?? "—"} · {h.inputMode} ·{" "}
                            {new Date(h.createdAt).toLocaleTimeString()}
                          </p>
                        </div>
                      </motion.div>
                    ))}
                  </AnimatePresence>
                </div>
              </ScrollArea>
            </TabsContent>
            <TabsContent value="files" className="min-h-0 overflow-y-auto px-0 pb-3 lg:flex-1">
              <FileDeck
                connected={jarvis.connected}
                rootLabel={jarvis.rootLabel}
                path={jarvis.fsPath}
                entries={jarvis.fsEntries}
                loading={jarvis.fsLoading}
                needsReconnect={
                  jarvis.connected && jarvis.savedPermission !== "granted"
                }
                workspaces={jarvis.workspaces}
                onConnect={() => void jarvis.connectFolder()}
                onReconnect={() => void jarvis.resumeAccess()}
                onDisconnect={() => void jarvis.disconnectFolder()}
                onRefresh={() => void jarvis.refreshFs(jarvis.fsPath)}
                onOpen={jarvis.openEntry}
                onSwitchWorkspace={(name) => void jarvis.switchWorkspace(name)}
              />
            </TabsContent>
          </Tabs>
          )}

        </aside>
        </div>
      </main>

      {/* Media viewer overlay */}
      <MediaViewer
        stream={jarvis.media?.stream ?? null}
        kind={jarvis.media?.kind ?? null}
        label={jarvis.media?.kind === "screen" ? "Screen share" : "Webcam"}
        onClose={jarvis.closeMedia}
      />

      {/* Confirmation gate — real dialog for LLM-chosen dangerous actions.
          The title/detail are generated from the exact tool + args the model
          picked, so the user always sees what will actually happen. */}
      <AlertDialog
        open={jarvis.confirmState?.open ?? false}
        onOpenChange={(open) => {
          if (!open) jarvis.settleConfirm(false);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{jarvis.confirmState?.title ?? "Confirm"}</AlertDialogTitle>
            <AlertDialogDescription>
              {jarvis.confirmState?.detail ?? ""}
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel onClick={() => jarvis.settleConfirm(false)}>
              Cancel
            </AlertDialogCancel>
            <AlertDialogAction onClick={() => jarvis.settleConfirm(true)}>
              Continue
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
  </AlertDialog>
    </div>
  );
}

// Windows auto-start — strictly opt-in, default OFF. Browser/PWA and Android never show it.
function AutostartToggle() {
  const [enabled, setEnabled] = useState(false);
  const [available] = useState(() => isDesktop() && !/android/i.test(navigator.userAgent));

  useEffect(() => {
    if (!available) return;
    void (async () => {
      try {
        const mod = await import("@tauri-apps/plugin-autostart");
        setEnabled(await mod.isEnabled());
      } catch {
        // desktop webview without the plugin — hide silently
      }
    })();
  }, [available]);

  if (!available) return null;
  return (
    <div className="flex items-center justify-between gap-3 border-b border-primary/15 px-4 py-3">
      <div>
        <p className="text-xs font-medium">Start with Windows</p>
        <p className="font-mono text-[10px] text-muted-foreground">
          Launch JARVIS automatically at sign-in (off by default).
        </p>
      </div>
      <Button
        variant="outline"
        size="sm"
        className="h-7 shrink-0 rounded-md border-primary/30 px-3 font-mono text-[10px] uppercase tracking-wider text-primary hover:bg-primary/10"
        onClick={() => {
          void (async () => {
            try {
              const mod = await import("@tauri-apps/plugin-autostart");
              if (enabled) await mod.disable();
              else await mod.enable();
              setEnabled(!enabled);
            } catch {
              // ignore
            }
          })();
        }}
      >
        {enabled ? "On" : "Off"}
      </Button>
    </div>
  );
}

// Concept-style signal ribbon: the thin waveform strip that closes the console,
// reading the live voice state rather than a fake meter.
// Three incommensurate terms, so the waveform reads as a signal instead of a
// repeated motif now that there are 192 bars across the strip.
const RIBBON_BARS = Array.from(
  { length: 192 },
  (_, i) =>
    0.12 +
    Math.abs(
      Math.sin(i * 0.62) * 0.42 + Math.sin(i * 0.19) * 0.32 + Math.sin(i * 0.071) * 0.26,
    ),
);

// Density tiers — 48 bars on phones, 96 from md, all 192 from xl. The bars flex
// to share the strip, so no width ever pushes them past the clip edge.
function ribbonTier(index: number) {
  if (index % 4 === 0) return "";
  if (index % 4 === 2) return "hidden md:block";
  return "hidden xl:block";
}

function WaveRibbon({ state }: { state: string }) {
  const active = state === "listening" || state === "speaking";
  return (
    <div className="wave-ribbon mt-3 flex shrink-0 items-center gap-3 overflow-hidden px-1 py-2">
      <span className="relative z-10 shrink-0 pl-1 font-mono text-[9px] uppercase tracking-[0.3em] text-primary">
        {state}
      </span>
      <div
        className="relative z-10 flex h-9 min-w-0 flex-1 items-center gap-[2px]"
        aria-hidden
      >
        {RIBBON_BARS.map((height, index) => (
          <span
            key={index}
            className={cn(
              "wave-bar block min-w-0 flex-1 rounded-full bg-primary/70",
              ribbonTier(index),
              !active && "opacity-25",
            )}
            style={{
              height: `${Math.round(12 + height * 88)}%`,
              animationDelay: `${(index % 14) * 0.05}s`,
              animationPlayState: active ? "running" : "paused",
            }}
          />
        ))}
      </div>
      <span className="relative z-10 hidden shrink-0 pr-1 font-mono text-[9px] uppercase tracking-[0.24em] text-muted-foreground/70 sm:block">
        16kHz · on-device
      </span>
    </div>
  );
}

/** Left readout rail — bare mono rows with a hairline rule, no card frames. */
function ConsoleRail({
  label,
  rows,
  footer,
  className,
}: {
  label: string;
  rows: {
    icon: React.ComponentType<{ className?: string }>;
    key: string;
    value: string;
  }[];
  footer?: React.ReactNode;
  className?: string;
}) {
  return (
    <div className={cn("console-rail min-w-0", className)}>
      <div className="flex items-center gap-2">
        <span className="size-1.5 shrink-0 bg-primary shadow-[0_0_8px_var(--primary)]" />
        <span className="font-mono text-[9px] uppercase tracking-[0.34em] text-primary">
          {label}
        </span>
      </div>
      <ul className="mt-3 space-y-2.5 border-l border-primary/15 pl-3">
        {rows.map(({ icon: Icon, key, value }) => (
          <li key={key} className="min-w-0">
            <p className="flex items-center gap-1.5 font-mono text-[9px] uppercase tracking-[0.2em] text-muted-foreground/70">
              <Icon className="size-3 shrink-0" />
              {key}
            </p>
            <p className="truncate font-mono text-[11px] text-foreground/85">{value}</p>
          </li>
        ))}
      </ul>
      {footer}
    </div>
  );
}

const MIC_STEPS = 14;

/** Right readout rail — the mic level column, mirrored from the concept art. */
function MicRail({
  state,
  enginesReady,
  mode,
  className,
}: {
  state: VoiceState;
  enginesReady: boolean;
  mode: string;
  className?: string;
}) {
  const level =
    state === "listening" ? 0.86 : state === "speaking" ? 0.64 : state === "thinking" ? 0.46 : 0.18;
  const filled = Math.round(level * MIC_STEPS);
  return (
    <div className={cn("console-rail flex min-w-0 flex-col items-end text-right", className)}>
      <div className="flex w-full items-center justify-end gap-2">
        <AudioLines
          className={cn("size-3 shrink-0", state === "listening" ? "text-primary" : "text-primary/60")}
        />
        <span className="font-mono text-[9px] uppercase tracking-[0.34em] text-primary">mic</span>
      </div>
      <div className="mt-3 flex w-full items-start justify-end">
        <div className="flex h-24 flex-col justify-end gap-[3px]" aria-hidden>
          {Array.from({ length: MIC_STEPS }, (_, i) => (
            <span
              key={i}
              className={cn(
                "h-[3px] w-14 rounded-full transition-colors duration-500",
                MIC_STEPS - i <= filled ? "bg-primary/80" : "bg-primary/15",
              )}
            />
          ))}
        </div>
      </div>
      <ul className="mt-3 w-full space-y-2.5 border-r border-primary/15 pr-3">
        <RailRow label="state" value={state} />
        <RailRow label="engines" value={enginesReady ? "ready" : "loading"} />
        <RailRow label="mode" value={mode} />
        <RailRow label="input" value="16kHz mono" />
      </ul>
    </div>
  );
}

function RailRow({ label, value }: { label: string; value: string }) {
  return (
    <li className="min-w-0">
      <p className="font-mono text-[9px] uppercase tracking-[0.2em] text-muted-foreground/70">
        {label}
      </p>
      <p className="truncate font-mono text-[11px] text-foreground/85">{value}</p>
    </li>
  );
}

function isAndroidLabel() {
  return typeof navigator !== "undefined" && /android/i.test(navigator.userAgent)
    ? "ROOT BRIDGE · ARMED"
    : "OS LINK · STANDBY";
}

// Small system-flavored boot lines — never suit/armor references.
const BOOT_LINES = [
  "Diagnostics complete — no anomalies.",
  "All subsystems responding normally.",
  "Local core synchronized. Standing by.",
  "Interfaces calibrated. Awaiting input.",
  "Systems nominal. Good to have you back.",
  "Cache verified. Voice and hearing online.",
];

// Rotating greeting openers (time-aware pick, randomized per visit).
const GREETINGS: Record<string, string[]> = {
  morning: ["Good morning", "Morning", "Rise and shine", "Top of the morning"],
  afternoon: ["Good afternoon", "Afternoon", "Welcome back", "Good to see you"],
  evening: ["Good evening", "Evening", "Working late", "Good to have you back"],
  night: ["Burning the midnight oil", "Late shift", "Still up", "The night watch begins"],
};

// Rotating subtitle lines under the greeting.
const TAGLINES = [
  "Voice, brain, and tools — all running on this device.",
  "Keyless brain online. Your data stays put.",
  "Listening, thinking, acting — locally.",
  "No cloud in the loop unless you ask for one.",
  "Every tool on this panel runs on-device.",
  "Speech, hearing, memory — none of it leaves this machine.",
  "Your files, your model, your rules.",
  "Offline-first: pull the plug and I keep working.",
  "Kokoro speaks, Whisper listens — right on this chip.",
  "A local core with real hands: files, input, screen.",
];

function pick<T>(arr: T[]): T {
  return arr[Math.floor(Math.random() * arr.length)]!;
}

function greeting() {
  const h = new Date().getHours();
  const key = h < 5 ? "night" : h < 12 ? "morning" : h < 18 ? "afternoon" : h < 22 ? "evening" : "night";
  return pick(GREETINGS[key]!);
}
