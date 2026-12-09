export interface WorkbenchMod {
  id: string;
  name: string;
  hero: string;
  category: 'Skins' | 'HUD' | 'Audio' | 'Crosshair';
  source: string;
  pak: string;
  shard: string;
  sizeMb: string;
}

export interface ConflictOption {
  id: string;
  modName: string;
  pak: string;
  summary: string;
}

export interface RepairDiffEntry {
  file: string;
  issue: string;
  action: string;
}

export interface ArchitectureEntry {
  title: string;
  detail: string;
  hrefSlug: string;
  linkLabel: string;
}

export interface ComparisonRow {
  category: 'Runtime' | 'Mod library' | 'Competitive and CLI';
  dimension: string;
  dmm: string;
  grimoire: string;
  shiv: string;
}

export interface HardwareMetric {
  label: string;
  value: string;
  note: string;
  barPercent: number;
}

export interface InstallMethod {
  id: 'linux' | 'windows' | 'source' | 'cli';
  label: string;
  summary: string;
  commands: string;
  note: string;
}

export interface FaqEntry {
  value: string;
  question: string;
  answer: string[];
}

export const WORKBENCH_MODS: WorkbenchMod[] = [
  {
    id: 'baxter-coat',
    name: 'Baxter Society Noir Shiv',
    hero: 'Shiv',
    category: 'Skins',
    source: 'GameBanana',
    pak: 'pak01_dir.vpk',
    shard: 'addons',
    sizeMb: '42.4 MB',
  },
  {
    id: 'complock-hud',
    name: 'CompLock Clean HUD++',
    hero: 'All heroes',
    category: 'HUD',
    source: 'deadlockconfig.com',
    pak: 'pak04_dir.vpk',
    shard: 'addons',
    sizeMb: '8.1 MB',
  },
  {
    id: 'haze-amber',
    name: 'Amber Veil Haze Recolor',
    hero: 'Haze',
    category: 'Skins',
    source: 'DMM Catalog',
    pak: 'pak17_dir.vpk',
    shard: 'addons',
    sizeMb: '19.8 MB',
  },
  {
    id: 'parry-bell',
    name: 'Crisp Brass Parry Cue',
    hero: 'All heroes',
    category: 'Audio',
    source: 'DMM Catalog',
    pak: 'pak29_dir.vpk',
    shard: 'addons',
    sizeMb: '2.3 MB',
  },
  {
    id: 'dot-reticle',
    name: 'Zero-Bloom 2px Crosshair Pack',
    hero: 'All heroes',
    category: 'Crosshair',
    source: 'Interchange',
    pak: 'pak44_dir.vpk',
    shard: 'addons',
    sizeMb: '0.6 MB',
  },
  {
    id: 'talon-ash',
    name: 'Grey Talon Founder Quiver',
    hero: 'Grey Talon',
    category: 'Skins',
    source: 'GameBanana',
    pak: 'pak98_dir.vpk',
    shard: 'addons',
    sizeMb: '31.0 MB',
  },
  {
    id: 'lash-bell',
    name: 'Cathedral Ground Slam Audio',
    hero: 'Lash',
    category: 'Audio',
    source: 'DMM Catalog',
    pak: 'pak01_dir.vpk',
    shard: 'addons2',
    sizeMb: '5.7 MB',
  },
  {
    id: 'minimap-clarity',
    name: 'High-Contrast Lane Minimap',
    hero: 'All heroes',
    category: 'HUD',
    source: 'dmm-source',
    pak: 'pak12_dir.vpk',
    shard: 'addons2',
    sizeMb: '4.9 MB',
  },
];

export const SHARD_SLOTS = [
  { folder: 'addons', range: 'pak01..pak99', count: 99, max: 99, status: 'Full' },
  { folder: 'addons2', range: 'pak01..pak42', count: 42, max: 99, status: 'Active' },
  { folder: 'addons3..10', range: '792 slots', count: 0, max: 792, status: 'Standby' },
];

export const CONFLICT_OPTIONS: ConflictOption[] = [
  {
    id: 'complock-hud',
    modName: 'CompLock Clean HUD++',
    pak: 'addons/pak04_dir.vpk',
    summary: 'Prioritizes minimal HP bars and clean ability timers on launch.',
  },
  {
    id: 'minimap-clarity',
    modName: 'High-Contrast Lane Minimap',
    pak: 'addons2/pak12_dir.vpk',
    summary: 'Keeps lane icons crisp while disabling the overlapping HUD copy.',
  },
  {
    id: 'disable-both',
    modName: 'Disable both entries',
    pak: 'None',
    summary: 'Leaves vanilla Deadlock minimap textures mounted until you reorder.',
  },
];

export const REPAIR_DIFFS: RepairDiffEntry[] = [
  {
    file: 'pak17_dir.vpk -> panorama/styles/hud.vcss_c',
    issue: 'Stale patch 6860 root layout reference',
    action: 'Re-index against current base manifest (backup saved)',
  },
  {
    file: 'pak04_dir.vpk -> materials/hud/health_pip.vtex_c',
    issue: 'Truncated VPK directory entry after Steam verify',
    action: 'Restore clean CRC chunk from local backup cache',
  },
  {
    file: 'gameinfo.gi',
    issue: 'Missing addons2 overflow mount after game update',
    action: 'Re-insert SearchPaths entries in deterministic pak order',
  },
];

export const ARCHITECTURE_ENTRIES: ArchitectureEntry[] = [
  {
    title: 'Sub-millisecond search over ten thousand mods',
    detail:
      'CatalogIndex builds a compact in-memory search index and stores HTTP ETag headers on disk. Opening Shiv offline or on a throttled connection still answers keystrokes in 0.38 ms median CPU time, with a direct GameBanana fallback when the catalog API stalls.',
    hrefSlug: 'features',
    linkLabel: 'Read catalog and cache architecture',
  },
  {
    title: 'Overflow past Source 2\'s 99-pak ceiling',
    detail:
      'Source 2 stops reading pak numbers after pak99 inside a single addons directory. Shiv automatically spills new installs across addons2 through addons10 (up to 990 paks) and keeps gameinfo.gi search paths synchronized via compile-time InstallPermit guards.',
    hrefSlug: 'engineering/code-quality',
    linkLabel: 'Inspect pak slot invariants',
  },
  {
    title: 'VPK conflict scanning without a 3D engine',
    detail:
      'Instead of embedding a heavy scene renderer, Shiv parses VPK directory headers directly in Rust. Overlapping game asset paths trigger a Resolve dialog before launch so you decide which mod wins priority.',
    hrefSlug: 'features',
    linkLabel: 'Explore conflict and repair tools',
  },
  {
    title: 'Zero-copy profiles and cross-manager imports',
    detail:
      'Switching between ranked, testing, and cosmetic loadouts updates symlinks on Linux and NTFS junctions on Windows in milliseconds. Existing Deadlock Mod Manager, Grimoire, and Interchange bundles adopt files already sitting on disk.',
    hrefSlug: 'features',
    linkLabel: 'See profile and link formats',
  },
  {
    title: 'CompLock configs with restorable backups',
    detail:
      'Stage CompLock engine settings, install CRC-checked HUD++ pak releases from deadlockconfig.com, and keep restorable gameinfo.gi backups on hand. External BuilderBridge drops pause for explicit confirmation before touching game files.',
    hrefSlug: 'features',
    linkLabel: 'Review competitive toolkit',
  },
  {
    title: 'Zero memory footprint during live matches',
    detail:
      'Enable Launch & Close or drive Shiv from scripts via the headless CLI. Once Steam starts Deadlock, Shiv exits completely so zero megabytes of mod manager RAM or GPU context stay resident while you play.',
    hrefSlug: 'performance/results',
    linkLabel: 'Inspect lea hardware numbers',
  },
];

export const COMPARISON_ROWS: ComparisonRow[] = [
  {
    category: 'Runtime',
    dimension: 'UI stack and binary',
    dmm: 'Tauri + React/TypeScript (WebView2 / WebKitGTK)',
    grimoire: 'Electron + Vite (bundled Chromium)',
    shiv: 'Native Rust + Rune (wgpu), 43.6 MiB Linux ELF',
  },
  {
    category: 'Runtime',
    dimension: 'Warm idle memory',
    dmm: 'Several hundred MB up to 2+ GB depending on WebView',
    grimoire: 'Electron baseline overhead',
    shiv: '~62 MB private heap (~150 MB PSS) on Linux, 0 MB in-match',
  },
  {
    category: 'Runtime',
    dimension: 'Linux and Steam Deck',
    dmm: 'Windows-first; uneven WebKitGTK rendering',
    grimoire: 'Windows and Linux (AUR, Flatpak, RPM)',
    shiv: 'Linux-first (native Wayland/X11, AppImage, Flatpak, Nix)',
  },
  {
    category: 'Mod library',
    dimension: 'Catalog and offline fallback',
    dmm: 'DMM API (fails if API is unreachable)',
    grimoire: 'GameBanana + offline search',
    shiv: 'ETag/304 disk cache + direct GameBanana fallback + dmm-source',
  },
  {
    category: 'Mod library',
    dimension: 'Resumable downloads',
    dmm: 'Standard client (reports of 0% stalls)',
    grimoire: 'GameBanana downloads and collections',
    shiv: 'Native ureq with HTTP Range/If-Range resume and 3x retry',
  },
  {
    category: 'Mod library',
    dimension: '99-pak limit and conflicts',
    dmm: 'Workarounds, basic load-order list',
    grimoire: 'Overflow folders, VPK merge, file conflict view',
    shiv: '990-pak shards (addons2..10) + header-level Prioritize/Disable',
  },
  {
    category: 'Competitive and CLI',
    dimension: 'Patch repair and Vanilla',
    dmm: 'Experimental patch fixes',
    grimoire: 'Targeted post-patch fixes',
    shiv: 'Deterministic scanner with diff preview, backup/undo, and 1-click Vanilla',
  },
  {
    category: 'Competitive and CLI',
    dimension: 'Competitive and headless CLI',
    dmm: 'No headless CLI; stays open in background',
    grimoire: 'No headless CLI; Hero Locker 3D preview',
    shiv: 'CompLock, FPS presets, crosshair editor, Launch & Close, full CLI',
  },
  {
    category: 'Competitive and CLI',
    dimension: 'Windows code signing',
    dmm: 'Signed via SignPath.io',
    grimoire: 'Partial / community',
    shiv: 'Unsigned .exe with .minisig verification (SignPath policy published)',
  },
];

export const HARDWARE_METRICS: HardwareMetric[] = [
  {
    label: 'Warm idle private heap (Linux)',
    value: '62.0 MB',
    note: '150.1 MB PSS / 225.9 MB VmRSS on lea; 0 kB leak growth over 60 s idle',
    barPercent: 18,
  },
  {
    label: 'Search keystroke rebuild',
    value: '0.38 ms',
    note: 'Median frame CPU over 10,000+ mods; >7x headroom under 16 ms frame budget',
    barPercent: 8,
  },
  {
    label: 'Full-catalog scroll frame CPU (p50)',
    value: '1.47 ms',
    note: '3,601 frames at 60 Hz with 0 frames over 16 ms (2.66 ms p99)',
    barPercent: 14,
  },
  {
    label: 'In-match resident RAM (Launch & Close)',
    value: '0 MB',
    note: 'Shiv exits once Steam hands off Deadlock; reopen any time or drive via CLI',
    barPercent: 0,
  },
];

export function getInstallMethods(version: string): InstallMethod[] {
  return [
    {
      id: 'linux',
      label: 'Linux',
      summary: 'Run the self-updating AppImage, sandboxed Flatpak, or Nix flake directly on Wayland or X11.',
      commands: `# AppImage (x86_64, minisign-verified self-updates)
chmod +x Shiv-${version}-x86_64.AppImage
./Shiv-${version}-x86_64.AppImage

# Nix flake (run directly without installing)
nix run github:baxter-society/shiv`,
      note: 'Flatpak and AUR (shiv-bin / shiv-git) instructions are maintained in the Install guide.',
    },
    {
      id: 'windows',
      label: 'Windows',
      summary: 'Choose either the per-user Inno installer or the single-file portable executable.',
      commands: `# Per-user installer (no admin rights required)
Shiv-${version}-x64-setup.exe

# Or run the standalone portable binary
Shiv-${version}-x64-portable.exe`,
      note: 'Windows binaries are not Authenticode-signed yet; SmartScreen prompts can be verified against the published .minisig signature.',
    },
    {
      id: 'source',
      label: 'From source',
      summary: 'Build the entire workspace with Rust stable or the pinned Nix dev shell.',
      commands: `git clone https://github.com/baxter-society/shiv.git
cd shiv
cargo build --release --locked -p shiv-rune --bin shiv`,
      note: 'On Linux, nix develop provides every Vulkan, Wayland, and font dependency cleanly.',
    },
    {
      id: 'cli',
      label: 'Headless CLI',
      summary: 'Manage mods, repairs, profiles, and game launches from scripts or terminal bindings.',
      commands: `shiv status
shiv update
shiv repair --apply
shiv profiles switch competitive
shiv launch`,
      note: 'Pair shiv launch with desktop shortcuts or Steam launch wrappers for zero-UI startups.',
    },
  ];
}

export const FAQ_ITEMS: FaqEntry[] = [
  {
    value: 'vac-safety',
    question: 'Does Shiv modify game binaries or risk VAC issues?',
    answer: [
      'No. Shiv only manages VPK packages inside Deadlock\'s addons folders (addons through addons10) and updates the SearchPaths block in gameinfo.gi, using the exact same Source 2 loading mechanism Deadlock supports for community mods.',
      'Before installing CompLock or launching after an update, Shiv stages restorable backups of gameinfo.gi and offers 1-click Vanilla mode to launch completely unmodded whenever you want.',
    ],
  },
  {
    value: 'why-rune',
    question: 'Why build a custom GPU UI in Rune instead of Tauri or Electron?',
    answer: [
      'Shipping a WebView or Chromium runtime means dragging hundreds of megabytes of browser engine state along just to filter a mod list. Native Rust on Rune (wgpu) keeps warm idle private heap around 62 MB on Linux, renders virtualized lists at 0 dropped frames, and compiles into a single self-contained binary.',
    ],
  },
  {
    value: 'migration',
    question: 'Can I switch from Deadlock Mod Manager or Grimoire without re-downloading?',
    answer: [
      'Yes. Use Detect Managers in Shiv or import a share code, mp1: profile code, .modprofile, or Deadlock Mod Interchange bundle. Shiv scans your existing addons directory and adopts VPK files already present on disk.',
    ],
  },
  {
    value: 'patch-day',
    question: 'What happens when a Deadlock update breaks half my mods?',
    answer: [
      'Run the Repair scanner (or turn on Auto-fix on launch in Settings). Shiv inspects your installed VPKs deterministically, prints a preview of every file that needs adjustment, backs up the originals so you can undo at any time, and repairs gameinfo.gi search paths automatically.',
    ],
  },
  {
    value: 'windows-signing',
    question: 'Why does Windows SmartScreen warn on the .exe releases?',
    answer: [
      'Shiv is an independent GPL-3.0 project and its Windows executables are not Authenticode-signed yet. Every release file ships alongside a cryptographic .minisig signature and SHA-256 checksum, and our planned SignPath.io process is documented in CODE-SIGNING-POLICY.md.',
    ],
  },
];
