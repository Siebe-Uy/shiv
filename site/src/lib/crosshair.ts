export interface Rgb {
  r: number;
  g: number;
  b: number;
}

export interface CrosshairConfig {
  color: Rgb;
  outlineColor: Rgb;
  gap: number;
  pipGapStatic: boolean;
  width: number;
  height: number;
  pipOpacity: number;
  pipOutlineBorder: number;
  pipOutlineGap: number;
  pipOutlineOpacity: number;
  dotSize: number;
  dotOpacity: number;
  dotOutlineBorder: number;
  dotOutlineGap: number;
  dotOutlineOpacity: number;
  disableHeroSpecificCrosshairs: boolean;
}

export interface CrosshairPreset {
  id: string;
  name: string;
  config: CrosshairConfig;
}

export interface CrosshairRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface CrosshairLayout {
  pips: CrosshairRect[];
  pipOutlines: CrosshairRect[];
  pipOutlineBorder: number;
  dotSize: number;
  dotOutlineSize: number;
  dotOutlineBorder: number;
}

const PIP_BASE_OFFSET = 4;

export const SHIV_DEFAULT_CROSSHAIR: CrosshairConfig = {
  color: { r: 0, g: 255, b: 0 },
  outlineColor: { r: 0, g: 0, b: 0 },
  gap: 5,
  pipGapStatic: true,
  width: 2,
  height: 10,
  pipOpacity: 1,
  pipOutlineBorder: 1,
  pipOutlineGap: 0,
  pipOutlineOpacity: 1,
  dotSize: 8,
  dotOpacity: 0,
  dotOutlineBorder: 2,
  dotOutlineGap: 0,
  dotOutlineOpacity: 0,
  disableHeroSpecificCrosshairs: false,
};

export const DEADLOCK_DEFAULT_CROSSHAIR: CrosshairConfig = {
  color: { r: 255, g: 255, b: 255 },
  outlineColor: { r: 0, g: 0, b: 0 },
  gap: 4,
  pipGapStatic: false,
  width: 2,
  height: 16,
  pipOpacity: 0.5,
  pipOutlineBorder: 1,
  pipOutlineGap: 1,
  pipOutlineOpacity: 0.7,
  dotSize: 4,
  dotOpacity: 0.7,
  dotOutlineBorder: 2,
  dotOutlineGap: 2,
  dotOutlineOpacity: 0.7,
  disableHeroSpecificCrosshairs: false,
};

export const CROSSHAIR_PRESETS: CrosshairPreset[] = [
  {
    id: 'shiv-default',
    name: 'Shiv Default',
    config: SHIV_DEFAULT_CROSSHAIR,
  },
  {
    id: 'deadlock-default',
    name: 'Deadlock Default',
    config: DEADLOCK_DEFAULT_CROSSHAIR,
  },
  {
    id: 'precision-cyan',
    name: 'Precision Cyan',
    config: {
      ...SHIV_DEFAULT_CROSSHAIR,
      color: { r: 0, g: 255, b: 255 },
      gap: 2,
      width: 2,
      height: 8,
      pipOutlineBorder: 1,
      dotSize: 2,
      dotOpacity: 0.9,
      dotOutlineBorder: 1,
      dotOutlineOpacity: 0.85,
    },
  },
  {
    id: 'pro-dot',
    name: 'Crisp Dot',
    config: {
      ...SHIV_DEFAULT_CROSSHAIR,
      color: { r: 255, g: 255, b: 0 },
      width: 0,
      height: 0,
      pipOpacity: 0,
      pipOutlineOpacity: 0,
      dotSize: 6,
      dotOpacity: 1,
      dotOutlineBorder: 2,
      dotOutlineGap: 0,
      dotOutlineOpacity: 1,
    },
  },
];

export const QUICK_COLORS: { label: string; rgb: Rgb }[] = [
  { label: 'White', rgb: { r: 255, g: 255, b: 255 } },
  { label: 'Green', rgb: { r: 0, g: 255, b: 0 } },
  { label: 'Cyan', rgb: { r: 0, g: 255, b: 255 } },
  { label: 'Yellow', rgb: { r: 255, g: 255, b: 0 } },
  { label: 'Red', rgb: { r: 255, g: 0, b: 0 } },
  { label: 'Magenta', rgb: { r: 255, g: 0, b: 255 } },
];

export const QUICK_OUTLINE_COLORS: { label: string; rgb: Rgb }[] = [
  { label: 'Black', rgb: { r: 0, g: 0, b: 0 } },
  { label: 'White', rgb: { r: 255, g: 255, b: 255 } },
  { label: 'Green', rgb: { r: 0, g: 255, b: 0 } },
  { label: 'Cyan', rgb: { r: 0, g: 255, b: 255 } },
  { label: 'Yellow', rgb: { r: 255, g: 255, b: 0 } },
  { label: 'Red', rgb: { r: 255, g: 0, b: 0 } },
];

export function cloneCrosshair(c: CrosshairConfig): CrosshairConfig {
  return {
    ...c,
    color: { ...c.color },
    outlineColor: { ...c.outlineColor },
  };
}

export function rgbToHex({ r, g, b }: Rgb): string {
  const hex = (n: number) => Math.max(0, Math.min(255, Math.round(n))).toString(16).padStart(2, '0');
  return `#${hex(r)}${hex(g)}${hex(b)}`;
}

export function hexToRgb(hex: string): Rgb | null {
  const match = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!match) return null;
  const n = parseInt(match[1], 16);
  return { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255 };
}

export function rgbToCss({ r, g, b }: Rgb, alpha = 1): string {
  return `rgba(${r}, ${g}, ${b}, ${Math.max(0, Math.min(1, alpha))})`;
}

export function sameRgb(a: Rgb, b: Rgb): boolean {
  return a.r === b.r && a.g === b.g && a.b === b.b;
}

function roundHalfUp(v: number): number {
  return Math.floor(v + 0.5);
}

/**
 * Computes whole-pixel reticle geometry matching Deadlock's Panorama HUD
 * (mirrors `crates/shiv-core/src/crosshair/geometry.rs`).
 */
export function computeCrosshairLayout(c: CrosshairConfig, scale = 1): CrosshairLayout {
  const pipWidth = Math.trunc(c.width);
  const pipHeight = Math.trunc(c.height);
  const pipGap = Math.trunc(c.gap);
  const pipOutlineGap = Math.trunc(c.pipOutlineGap);
  const pipOutlineBorder = Math.trunc(c.pipOutlineBorder);
  const dotSize = Math.trunc(c.dotSize);
  const dotOutlineGap = Math.trunc(c.dotOutlineGap);
  const dotOutlineBorder = Math.trunc(c.dotOutlineBorder);

  const dev = (v: number) => roundHalfUp(v * scale);
  const edge = (centre: number, size: number) => roundHalfUp(centre * scale - size * 0.5);

  const d = PIP_BASE_OFFSET + pipGap;
  const specs: [number, number, number, number][] = [
    [0, -d, pipWidth, pipHeight],
    [0, d, pipWidth, pipHeight],
    [-d, 0, pipHeight, pipWidth],
    [d, 0, pipHeight, pipWidth],
  ];

  const makeBox = ([cx, cy, w, h]: [number, number, number, number], grow: number): CrosshairRect => {
    const dw = dev(w + grow);
    const dh = dev(h + grow);
    return {
      x: edge(cx, dw),
      y: edge(cy, dh),
      w: dw,
      h: dh,
    };
  };

  let pips: CrosshairRect[] = [];
  let pipOutlines: CrosshairRect[] = [];
  if (pipWidth > 0 && pipHeight > 0) {
    pips = specs.map((spec) => makeBox(spec, 0));
    const grow = pipOutlineGap + 2 * pipOutlineBorder;
    pipOutlines = specs.map((spec) => makeBox(spec, grow));
  }

  return {
    pips,
    pipOutlines,
    pipOutlineBorder: dev(pipOutlineBorder),
    dotSize: dev(dotSize),
    dotOutlineSize: dev(dotSize + dotOutlineGap + 2 * dotOutlineBorder),
    dotOutlineBorder: dev(dotOutlineBorder),
  };
}

function fmtNum(v: number): string {
  if (!Number.isFinite(v) || v === 0) return '0';
  return String(v);
}

function fmt2dp(v: number): string {
  return fmtNum(Math.round(v * 100) / 100);
}

/**
 * Generates the exact 20-convar F7 console string matching `shiv_core::crosshair::to_commands`.
 */
export function toCrosshairCommands(c: CrosshairConfig): string {
  const entries: [string, string][] = [
    ['citadel_crosshair_pip_gap', fmtNum(c.gap)],
    ['citadel_crosshair_pip_gap_static', String(c.pipGapStatic)],
    ['citadel_crosshair_pip_height', fmtNum(c.height)],
    ['citadel_crosshair_pip_width', fmtNum(c.width)],
    ['citadel_crosshair_pip_opacity', fmt2dp(c.pipOpacity)],
    ['citadel_crosshair_pip_outline_border', fmtNum(c.pipOutlineBorder)],
    ['citadel_crosshair_pip_outline_gap', fmtNum(c.pipOutlineGap)],
    ['citadel_crosshair_pip_outline_opacity', fmt2dp(c.pipOutlineOpacity)],
    ['citadel_crosshair_dot_size', fmtNum(c.dotSize)],
    ['citadel_crosshair_dot_opacity', fmt2dp(c.dotOpacity)],
    ['citadel_crosshair_dot_outline_border', fmtNum(c.dotOutlineBorder)],
    ['citadel_crosshair_dot_outline_gap', fmtNum(c.dotOutlineGap)],
    ['citadel_crosshair_dot_outline_opacity', fmt2dp(c.dotOutlineOpacity)],
    ['citadel_crosshair_color_r', String(c.color.r)],
    ['citadel_crosshair_color_g', String(c.color.g)],
    ['citadel_crosshair_color_b', String(c.color.b)],
    ['citadel_crosshair_outline_color_r', String(c.outlineColor.r)],
    ['citadel_crosshair_outline_color_g', String(c.outlineColor.g)],
    ['citadel_crosshair_outline_color_b', String(c.outlineColor.b)],
    [
      'citadel_crosshair_disable_hero_specific_crosshairs',
      String(c.disableHeroSpecificCrosshairs),
    ],
  ];
  return entries.map(([k, v]) => `${k} ${v}`).join('; ');
}
