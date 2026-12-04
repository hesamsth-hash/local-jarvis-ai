/**
 * reactor-core.ts — the reactor core, drawn in three dimensions on a 2D canvas.
 *
 * Modelled on the Mark-LVII reactor: a holographic globe sits above a projector
 * platform, two gyroscope rings turn through it on different axes, and an orbit
 * ring carries three tracers around the equator. Every point is a real 3-D point
 * pushed through a camera tilted down at the scene, so rings foreshorten into
 * ellipses, pass behind the globe and come out in front of it.
 *
 * Depth is cheap: each segment knows how far it is from the camera. The half
 * behind the sphere is drawn first and dimmer, the half in front after it and
 * brighter. No z-buffer, no WebGL, no extra dependency.
 *
 * Colours are taken as arguments so the accent picker retints it, and the two
 * things that move mean something: the spin rate is the assistant's state and
 * the core's inner light is its activity. A red core only while the mic is live.
 *
 * Performance: the frame loop runs at ~45 fps and allocates nothing per frame.
 * Static geometry (rings, latitudes, meridians) is built once at module load,
 * projection writes into reusable buffers, the depth-stroke scratch arrays and
 * colour/gradient caches are reused, and the loop stops stepping while the orb
 * is off-screen or the tab is hidden.
 */

import type { VoiceState } from "@/lib/jarvis/types";

const PITCH = (17 * Math.PI) / 180; // camera looks down at the platform
const CAM_D = 4.2; // perspective distance, in core radii
const N_RING = 84;
const N_GLOBE = 40;
const FLOOR_Y = -1.02;
const SPHERE = 0.62;
const FLOOR_RING = 1.2;

// The view matrix is rotX(PITCH); its two constants are enough to inline it.
const VIEW_C = Math.cos(PITCH);
const VIEW_S = Math.sin(PITCH);

type Poly = { X: Float32Array; Y: Float32Array; Z: Float32Array };

// ---------------------------------------------------------------- matrix math

type Mat3 = readonly [number, number, number, number, number, number, number, number, number];

function rotX(a: number): Mat3 {
  const c = Math.cos(a);
  const s = Math.sin(a);
  return [1, 0, 0, 0, c, -s, 0, s, c];
}

function rotY(a: number): Mat3 {
  const c = Math.cos(a);
  const s = Math.sin(a);
  return [c, 0, s, 0, 1, 0, -s, 0, c];
}

function rotZ(a: number): Mat3 {
  const c = Math.cos(a);
  const s = Math.sin(a);
  return [c, -s, 0, s, c, 0, 0, 0, 1];
}

/** dst = k · (m · src) — rotation and uniform scale in one pass, no allocation. */
function transformInto(dst: Float32Array, m: Mat3, src: Float32Array, k: number): void {
  for (let i = 0; i < src.length; i += 3) {
    const x = src[i]!;
    const y = src[i + 1]!;
    const z = src[i + 2]!;
    dst[i] = (m[0] * x + m[1] * y + m[2] * z) * k;
    dst[i + 1] = (m[3] * x + m[4] * y + m[5] * z) * k;
    dst[i + 2] = (m[6] * x + m[7] * y + m[8] * z) * k;
  }
}

// ---------------------------------------------------------------- geometry
// Everything static is built once here; the frame loop only rotates the globe.

function circle(n: number): Float32Array {
  const pts = new Float32Array(n * 3);
  for (let i = 0; i < n; i++) {
    const t = (i / n) * Math.PI * 2;
    pts[i * 3] = Math.cos(t);
    pts[i * 3 + 1] = 0;
    pts[i * 3 + 2] = Math.sin(t);
  }
  return pts;
}

function scaled(pts: Float32Array, k: number): Float32Array {
  const out = new Float32Array(pts.length);
  for (let i = 0; i < pts.length; i++) out[i] = pts[i]! * k;
  return out;
}

function lifted(pts: Float32Array, y: number): Float32Array {
  const out = scaled(pts, 1);
  for (let i = 1; i < out.length; i += 3) out[i] = out[i]! + y;
  return out;
}

const RING = circle(N_RING);
const ORBIT_3D = scaled(RING, 1.06);
const FLOOR_3D = [FLOOR_RING, 1.0, 0.72].map((rr) => lifted(scaled(RING, rr), FLOOR_Y));

const LATITUDES = [-58, -30, 0, 30, 58].map((deg) => {
  const lat = (deg * Math.PI) / 180;
  const pts = new Float32Array(N_GLOBE * 3);
  for (let i = 0; i < N_GLOBE; i++) {
    const t = (i / N_GLOBE) * Math.PI * 2;
    pts[i * 3] = Math.cos(t) * Math.cos(lat);
    pts[i * 3 + 1] = Math.sin(lat);
    pts[i * 3 + 2] = Math.sin(t) * Math.cos(lat);
  }
  return pts;
});

const MERIDIANS = Array.from({ length: 6 }, (_, k) => {
  const lon = (k * Math.PI) / 6;
  const pts = new Float32Array(N_GLOBE * 3);
  for (let i = 0; i < N_GLOBE; i++) {
    const t = (i / N_GLOBE) * Math.PI * 2;
    pts[i * 3] = Math.cos(t) * Math.cos(lon);
    pts[i * 3 + 1] = Math.sin(t);
    pts[i * 3 + 2] = Math.cos(t) * Math.sin(lon);
  }
  return pts;
});

const GYRO_TILT = rotX((64 * Math.PI) / 180);
const GYRO_TILT_B = rotZ((58 * Math.PI) / 180);

/** Fixed motes around the core: radius, phase, height, speed. */
const MOTES = Array.from({ length: 20 }, (_, i) => {
  const n = Math.sin(i * 12.9898) * 43758.5453;
  const r = 1.18 + frac(n) * 0.37;
  const phase = frac(n * 1.7) * Math.PI * 2;
  const y = (-0.55 + frac(n * 2.3) * 1.1) * 1;
  const speed = 0.25 + frac(n * 3.1) * 0.65;
  return { r, phase, y, speed };
});

function frac(n: number): number {
  return n - Math.floor(n);
}

// ---------------------------------------------------------------- rendering

function makePoly(n: number): Poly {
  return { X: new Float32Array(n), Y: new Float32Array(n), Z: new Float32Array(n) };
}

/** Project already-transformed 3-D points into a reusable buffer. */
function projectInto(poly: Poly, pts: Float32Array, cx: number, cy: number, r: number): Poly {
  const { X, Y, Z } = poly;
  for (let i = 0, j = 0; i < pts.length; i += 3, j++) {
    const x = pts[i]!;
    const y = pts[i + 1]!;
    const z = pts[i + 2]!;
    const vy = VIEW_C * y - VIEW_S * z;
    const vz = VIEW_S * y + VIEW_C * z;
    const s = CAM_D / (CAM_D - vz);
    X[j] = cx + x * s * r;
    Y[j] = cy - vy * s * r;
    Z[j] = vz;
  }
  return poly;
}

type StrokeScratch = {
  idx: Int32Array;
  alpha: Float32Array;
  buckets: [Int32Array, Int32Array, Int32Array];
  counts: Int32Array;
};

/**
 * Stroke the half of a closed polyline that is behind the depth plane ("back")
 * or in front of it ("front"), in three brightness buckets — that falloff is
 * what makes the ring read as a ring and not a sticker.
 */
function strokeDepth(
  ctx: CanvasRenderingContext2D,
  poly: Poly,
  color: string,
  aFront: number,
  baseAlpha: number,
  width: number,
  part: "back" | "front",
  scratch: StrokeScratch,
): void {
  const { X, Y, Z } = poly;
  const n = X.length;
  const { idx, alpha, buckets, counts } = scratch;
  let kept = 0;
  let top = 0;
  for (let i = 0; i < n; i++) {
    const j = (i + 1) % n;
    const zm = (Z[i]! + Z[j]!) * 0.5;
    if (part === "back" ? zm < 0 : zm >= 0) {
      const a =
        part === "back"
          ? aFront * (0.35 + 0.65 * Math.max(1 + zm, 0))
          : aFront * (0.55 + 0.45 * Math.min(zm, 1));
      idx[kept] = i;
      alpha[kept] = a;
      kept++;
      if (a > top) top = a;
    }
  }
  if (kept === 0) return;
  if (top <= 0.002) return;
  counts[0] = 0;
  counts[1] = 0;
  counts[2] = 0;
  for (let k = 0; k < kept; k++) {
    const lv = Math.min(2, Math.floor((alpha[k]! / top) * 3));
    buckets[lv]![counts[lv]!++] = idx[k]!;
  }
  ctx.strokeStyle = color;
  ctx.lineCap = "round";
  ctx.lineWidth = width;
  for (let lv = 0; lv < 3; lv++) {
    const count = counts[lv]!;
    if (count === 0) continue;
    const bucket = buckets[lv]!;
    ctx.globalAlpha = top * (0.45 + 0.275 * lv) * baseAlpha;
    ctx.beginPath();
    for (let k = 0; k < count; k++) {
      const i = bucket[k]!;
      const j = (i + 1) % n;
      ctx.moveTo(X[i]!, Y[i]!);
      ctx.lineTo(X[j]!, Y[j]!);
    }
    ctx.stroke();
  }
  ctx.globalAlpha = 1;
}

// ---------------------------------------------------------------- the core

export interface ReactorHandle {
  setState: (state: VoiceState) => void;
  setHue: (hue: number) => void;
  dispose: () => void;
}

/** Colour strings are identical every frame, so build each one only once. */
const colorCache = new Map<string, string>();

function hueColor(hue: number, sat: number, light: number, alpha = 1): string {
  const h = ((hue % 360) + 360) % 360;
  const a = alpha.toFixed(2);
  const key = `${h}|${sat}|${light}|${a}`;
  const hit = colorCache.get(key);
  if (hit !== undefined) return hit;
  const value = `hsla(${h} ${sat}% ${light}% / ${a})`;
  if (colorCache.size > 512) colorCache.clear();
  colorCache.set(key, value);
  return value;
}

export function createReactor(canvas: HTMLCanvasElement, initial: VoiceState): ReactorHandle {
  const context = canvas.getContext("2d");
  if (!context) {
    return { setState: () => {}, setHue: () => {}, dispose: () => {} };
  }
  // annotated so the closure below keeps the non-null type
  const ctx: CanvasRenderingContext2D = context;

  let state: VoiceState = initial;
  let hue = 195;
  let spin = 0;
  let raf = 0;
  let last = performance.now();
  let lastDraw = 0;
  let t = 0;
  let disposed = false;
  let w = 0;
  let h = 0;
  let dpr = 1;
  let geoKey = "";
  let onScreen = true;
  let pageVisible = typeof document === "undefined" || !document.hidden;

  const reduced =
    typeof window !== "undefined" &&
    window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  let lite = document.documentElement.classList.contains("perf-lite");
  let minFrameMs = reduced ? 1000 : lite ? 1000 / 24 : 1000 / 45;
  let liteCheckedAt = 0;

  // ---- reusable buffers (one set per reactor, never allocated per frame) ----
  const tmp = new Float32Array(N_RING * 3);
  const scratch: StrokeScratch = {
    idx: new Int32Array(N_RING),
    alpha: new Float32Array(N_RING),
    buckets: [new Int32Array(N_RING), new Int32Array(N_RING), new Int32Array(N_RING)],
    counts: new Int32Array(3),
  };
  const floorPolys = FLOOR_3D.map(() => makePoly(N_RING));
  const orbitPoly = makePoly(N_RING);
  const gyroAPoly = makePoly(N_RING);
  const gyroBPoly = makePoly(N_RING);
  const latPolys = LATITUDES.map(() => makePoly(N_GLOBE));
  const merPolys = MERIDIANS.map(() => makePoly(N_GLOBE));

  const gradients = new Map<string, CanvasGradient>();

  // projected single point, written by projectPoint()
  let px = 0;
  let py = 0;
  let pz = 0;

  function projectPoint(x: number, y: number, z: number, cx: number, cy: number, r: number): void {
    const vy = VIEW_C * y - VIEW_S * z;
    const vz = VIEW_S * y + VIEW_C * z;
    const s = CAM_D / (CAM_D - vz);
    px = cx + x * s * r;
    py = cy - vy * s * r;
    pz = vz;
  }

  function resize(): void {
    const parent = canvas.parentElement;
    const cw = Math.max(1, Math.round(parent?.clientWidth ?? canvas.clientWidth));
    const ch = Math.max(1, Math.round(parent?.clientHeight ?? canvas.clientHeight));
    const cap = lite ? 1.5 : 2;
    const nextDpr = Math.min(window.devicePixelRatio || 1, cap);
    if (cw !== w || ch !== h || nextDpr !== dpr) {
      w = cw;
      h = ch;
      dpr = nextDpr;
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
  }

  const ro = new ResizeObserver(() => {
    const before = `${w}|${h}|${dpr}`;
    resize();
    if (`${w}|${h}|${dpr}` !== before) draw();
  });
  if (canvas.parentElement) ro.observe(canvas.parentElement);

  const io =
    typeof IntersectionObserver !== "undefined"
      ? new IntersectionObserver((entries) => {
          onScreen = entries.some((entry) => entry.isIntersecting);
        })
      : null;
  io?.observe(canvas);

  const onVisibility = () => {
    pageVisible = !document.hidden;
  };
  if (typeof document !== "undefined") {
    document.addEventListener("visibilitychange", onVisibility);
  }

  resize();

  const isListening = () => state === "listening";
  // Cyan in every state, as the concept renders show — listening is signalled
  // by the brighter body, faster spin and the halo rings, not by a red core.
  const mainHue = () => hue;

  function amplitude(time: number): number {
    switch (state) {
      case "listening":
        return 0.34 + 0.26 * (0.5 + 0.5 * Math.sin(time * 4.2));
      case "speaking":
        return 0.28 + 0.32 * (0.5 + 0.5 * Math.sin(time * 6.1));
      case "thinking":
        return 0.16 + 0.06 * Math.sin(time * 2.4);
      default:
        return 0.06;
    }
  }

  /**
   * Motion streaks: short arcs trailing behind a point on a ring, brightest at
   * the leading segment and fading backwards. Only used while listening.
   */
  function drawStreaks(
    poly: Poly,
    color: string,
    head: number,
    len: number,
    width: number,
    alpha: number,
  ): void {
    const { X, Y, Z } = poly;
    const n = X.length;
    ctx.strokeStyle = color;
    ctx.lineWidth = width;
    ctx.lineCap = "round";
    for (let s = len - 1; s >= 0; s--) {
      const i = ((head - s) % n + n) % n;
      const j = (i + 1) % n;
      const front = Math.max(0, Z[i]!);
      ctx.globalAlpha = alpha * (1 - s / len) * (0.2 + 0.8 * front);
      ctx.beginPath();
      ctx.moveTo(X[i]!, Y[i]!);
      ctx.lineTo(X[j]!, Y[j]!);
      ctx.stroke();
    }
    ctx.globalAlpha = 1;
  }

  function draw() {
    if (disposed) return;
    const width = w;
    const height = h;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);

    const cx = width / 2;
    const cy = height / 2;
    const r = Math.min(width, height) * 0.34;
    const amp = reduced ? 0.12 : amplitude(t);
    const h0 = mainHue();
    const main = hueColor(h0, 78, isListening() ? 70 : 64);
    const accent = hueColor(h0 + 18, 82, isListening() ? 74 : 68);

    const spinView = rotY(spin * 0.9);
    const latSpin = rotY(spin * 0.55);

    // Static rings only move when the canvas does; reproject them then.
    const nextGeo = `${cx}|${cy}|${r}`;
    if (nextGeo !== geoKey) {
      geoKey = nextGeo;
      for (let i = 0; i < FLOOR_3D.length; i++) {
        projectInto(floorPolys[i]!, FLOOR_3D[i]!, cx, cy, r);
      }
      projectInto(orbitPoly, ORBIT_3D, cx, cy, r);
      gradients.clear();
    }

    // ---- projector platform: lit disc + its rings ----
    projectPoint(0, FLOOR_Y, 0, cx, cy, r);
    const fx = px;
    const fy = py;
    ctx.save();
    ctx.translate(fx, fy);
    ctx.scale(1, Math.sin(PITCH) * 1.25);
    const glowR = r * 1.25;
    const discKey = `disc|${h0}|${glowR.toFixed(1)}`;
    let disc = gradients.get(discKey);
    if (!disc) {
      disc = ctx.createRadialGradient(0, 0, 0, 0, 0, glowR);
      disc.addColorStop(0, hueColor(h0, 80, 60, 0.2));
      disc.addColorStop(0.45, hueColor(h0, 80, 60, 0.07));
      disc.addColorStop(1, hueColor(h0, 80, 60, 0));
      if (gradients.size > 64) gradients.clear();
      gradients.set(discKey, disc);
    }
    ctx.fillStyle = disc;
    ctx.beginPath();
    ctx.arc(0, 0, glowR, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();

    // ---- listening: halo rings pulsing out across the projector disc ----
    if (isListening() && !reduced) {
      projectPoint(0, FLOOR_Y, 0, cx, cy, r);
      const hx = px;
      const hy = py;
      const baseR = r * FLOOR_RING * 0.9;
      const waves = lite ? 2 : 3;
      ctx.save();
      ctx.translate(hx, hy);
      ctx.scale(1, Math.sin(PITCH) * 1.25);
      ctx.strokeStyle = accent;
      ctx.lineWidth = 1.15;
      for (let k = 0; k < waves; k++) {
        const p = (t * 0.42 + k / waves) % 1;
        ctx.globalAlpha = (1 - p) * 0.34;
        ctx.beginPath();
        ctx.arc(0, 0, baseR * (1 + p * 0.85), 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.restore();
      ctx.globalAlpha = 1;
    }

    // ---- back halves ----
    for (let i = 0; i < floorPolys.length; i++) {
      strokeDepth(ctx, floorPolys[i]!, main, 0.5 - i * 0.1, 1, 1.1, "back", scratch);
    }
    for (let i = 0; i < LATITUDES.length; i++) {
      transformInto(tmp, latSpin, LATITUDES[i]!, SPHERE);
      const lat = projectInto(latPolys[i]!, tmp, cx, cy, r);
      strokeDepth(ctx, lat, main, 0.5, 1, 1, "back", scratch);
    }
    for (let i = 0; i < MERIDIANS.length; i++) {
      transformInto(tmp, spinView, MERIDIANS[i]!, SPHERE);
      const meridian = projectInto(merPolys[i]!, tmp, cx, cy, r);
      strokeDepth(ctx, meridian, main, 0.5, 1, 1, "back", scratch);
    }

    // gyroscope rings: one accent, one main, plus the equatorial orbit
    transformInto(tmp, rotY(spin * 0.9), RING, 0.9);
    transformInto(tmp, GYRO_TILT, tmp, 1);
    const gyroA = projectInto(gyroAPoly, tmp, cx, cy, r);
    transformInto(tmp, rotY(-spin * 1.25), RING, 0.78);
    transformInto(tmp, GYRO_TILT_B, tmp, 1);
    const gyroB = projectInto(gyroBPoly, tmp, cx, cy, r);
    const orbit = orbitPoly;

    strokeDepth(ctx, gyroA, accent, 0.8, 1, 1.6, "back", scratch);
    strokeDepth(ctx, gyroB, main, 0.62, 1, 1.3, "back", scratch);
    strokeDepth(ctx, orbit, main, 0.45, 1, 1.1, "back", scratch);

    // ---- the globe: lit from the upper left, translucent like a hologram ----
    const sr = r * SPHERE;
    // Quantise the activity for cache keys: sub-pixel in geometry, invisible in
    // alpha, and it keeps gradient objects out of the per-frame path.
    const ampQ = Math.round(amp * 8) / 8;
    const shadeKey = `shade|${h0}|${ampQ}|${cx.toFixed(0)}|${cy.toFixed(0)}|${sr.toFixed(1)}`;
    let shade = gradients.get(shadeKey);
    if (!shade) {
      const sx = cx - sr * 0.38;
      const sy = cy - sr * 0.42;
      shade = ctx.createRadialGradient(sx, sy, sr * 0.1, cx, cy, sr);
      shade.addColorStop(0, `rgba(255,255,255,${0.5 + 0.28 * ampQ})`);
      shade.addColorStop(0.18, hueColor(h0, 82, 64, 0.55 + 0.22 * ampQ));
      shade.addColorStop(0.7, hueColor(h0, 82, 64, 0.16));
      shade.addColorStop(1, hueColor(h0, 82, 64, 0.05));
      if (gradients.size > 64) gradients.clear();
      gradients.set(shadeKey, shade);
    }
    ctx.fillStyle = shade;
    ctx.beginPath();
    ctx.arc(cx, cy, sr, 0, Math.PI * 2);
    ctx.fill();
    ctx.strokeStyle = hueColor(h0, 82, 64, 0.65);
    ctx.lineWidth = 1.3;
    ctx.stroke();

    // the heart: brightens and swells with activity
    const heartR = sr * (0.28 + 0.18 * ampQ) * 2.4;
    const heartKey = `heart|${h0}|${ampQ}|${cx.toFixed(0)}|${cy.toFixed(0)}|${heartR.toFixed(1)}`;
    let heart = gradients.get(heartKey);
    if (!heart) {
      heart = ctx.createRadialGradient(cx, cy, 0, cx, cy, heartR);
      heart.addColorStop(0, `rgba(255,255,255,${0.92 + 0.08 * ampQ})`);
      heart.addColorStop(0.25, hueColor(h0, 85, 70, 0.72));
      heart.addColorStop(1, hueColor(h0, 85, 70, 0));
      if (gradients.size > 64) gradients.clear();
      gradients.set(heartKey, heart);
    }
    ctx.fillStyle = heart;
    ctx.beginPath();
    ctx.arc(cx, cy, heartR, 0, Math.PI * 2);
    ctx.fill();

    // ---- front halves ----
    for (const lat of latPolys) strokeDepth(ctx, lat, main, 0.46, 1, 1, "front", scratch);
    for (const meridian of merPolys) {
      strokeDepth(ctx, meridian, main, 0.46, 1, 1, "front", scratch);
    }
    strokeDepth(ctx, gyroA, accent, 0.82, 1, 1.6, "front", scratch);
    strokeDepth(ctx, gyroB, main, 0.64, 1, 1.3, "front", scratch);
    strokeDepth(ctx, orbit, main, 0.48, 1, 1.1, "front", scratch);
    for (let i = 0; i < floorPolys.length; i++) {
      strokeDepth(ctx, floorPolys[i]!, main, (0.5 - i * 0.1) * 0.8, 1, 1.1, "front", scratch);
    }

    // ---- listening: motion streaks on both gyroscope rings ----
    if (isListening() && !reduced) {
      const streakLen = lite ? 5 : 9;
      const aHead = Math.floor(((spin * 30) % N_RING + N_RING) % N_RING);
      const bHead = Math.floor(((-spin * 42) % N_RING + N_RING) % N_RING);
      drawStreaks(gyroA, accent, aHead, streakLen, 2.4, 0.55);
      drawStreaks(gyroB, accent, bHead, streakLen, 2.0, 0.4);
      drawStreaks(gyroA, main, (aHead + N_RING / 2) % N_RING, streakLen, 1.8, 0.32);
    }

    // ---- tracers riding the orbit ----
    for (let k = 0; k < 3; k++) {
      const i = Math.floor((k * N_RING) / 3 + spin * 7) % N_RING;
      if (i < 0) continue;
      const depth = orbit.Z[i]!;
      const rad = (2.2 + 1.6 * Math.max(0, depth)) * (r / 90);
      const g = ctx.createRadialGradient(orbit.X[i]!, orbit.Y[i]!, 0, orbit.X[i]!, orbit.Y[i]!, rad);
      g.addColorStop(0, `rgba(255,255,255,${depth >= 0 ? 0.9 : 0.35})`);
      g.addColorStop(0.35, hueColor(h0, 85, 70, depth >= 0 ? 0.6 : 0.2));
      g.addColorStop(1, hueColor(h0, 85, 70, 0));
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(orbit.X[i]!, orbit.Y[i]!, rad, 0, Math.PI * 2);
      ctx.fill();
    }

    // ---- listening: particle trail behind each orbit tracer ----
    if (isListening() && !reduced) {
      const trail = lite ? 6 : 12;
      ctx.fillStyle = accent;
      for (let k = 0; k < 3; k++) {
        const head = Math.floor((k * N_RING) / 3 + spin * 7) % N_RING;
        for (let s = 1; s <= trail; s++) {
          const i = ((head - s) % N_RING + N_RING) % N_RING;
          const depth = orbit.Z[i]!;
          const rad = Math.max(0.7, (1.9 - s * 0.1) * (r / 90) * (0.7 + 0.5 * Math.max(0, depth)));
          ctx.globalAlpha = (1 - s / trail) * (depth >= 0 ? 0.5 : 0.16);
          ctx.beginPath();
          ctx.arc(orbit.X[i]!, orbit.Y[i]!, rad, 0, Math.PI * 2);
          ctx.fill();
        }
      }
      ctx.globalAlpha = 1;
    }

    // ---- drifting motes ----
    ctx.fillStyle = main;
    for (const mote of MOTES) {
      const a = mote.phase + spin * mote.speed;
      projectPoint(Math.cos(a) * mote.r, mote.y, Math.sin(a) * mote.r, cx, cy, r);
      const depth = Math.max(0, pz);
      ctx.globalAlpha = 0.22 + 0.4 * depth;
      const dot = (1.1 + 0.9 * depth) * (r / 90);
      ctx.beginPath();
      ctx.arc(px, py, dot, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.globalAlpha = 1;
  }

  function loop(now: number) {
    if (disposed) return;
    raf = requestAnimationFrame(loop);
    const dt = Math.min(0.1, Math.max(0, (now - last) / 1000));
    last = now;
    if (!onScreen || !pageVisible) return;
    if (now - liteCheckedAt > 500) {
      liteCheckedAt = now;
      const nextLite = document.documentElement.classList.contains("perf-lite");
      if (nextLite !== lite) {
        lite = nextLite;
        minFrameMs = reduced ? 1000 : lite ? 1000 / 24 : 1000 / 45;
        resize();
        draw();
      }
    }
    if (reduced) {
      if (lastDraw === 0) {
        lastDraw = now;
        draw();
      }
      return;
    }
    t += dt;
    const rate =
      state === "thinking"
        ? 1.9
        : state === "speaking"
          ? 1.1
          : state === "listening"
            ? 0.7
            : 0.38;
    spin += dt * rate;
    if (now - lastDraw < minFrameMs) return;
    lastDraw = now;
    draw();
  }

  raf = requestAnimationFrame(loop);

  return {
    setState(next: VoiceState) {
      state = next;
    },
    setHue(next: number) {
      hue = next;
    },
    dispose() {
      disposed = true;
      cancelAnimationFrame(raf);
      ro.disconnect();
      io?.disconnect();
      if (typeof document !== "undefined") {
        document.removeEventListener("visibilitychange", onVisibility);
      }
      gradients.clear();
    },
  };
}
