export interface MainFeature {
  title: string;
  detail: string;
  href?: string;
  linkLabel?: string;
}

export interface ExtraTool {
  name: string;
  detail: string;
}

export interface BenchmarkRow {
  metric: string;
  note?: string;
  dmm: string;
  grimoire: string;
  shiv: string;
}

export interface HonestGap {
  title: string;
  detail: string;
}

export interface ComparisonRow {
  category: 'Modding' | 'Performance & config' | 'Maturity & extras';
  dimension: string;
  dmm: string;
  grimoire: string;
  shiv: string;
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

export const MAIN_FEATURES: MainFeature[] = [
  {
    title: 'Install and update mods from anywhere',
    detail:
      'Browse and search over 13,000 Deadlock mods with local caching and a direct GameBanana fallback. Install from the catalog, drop local .zip/.rar/.7z/.vpk files onto the window, or paste GameBanana, 1-click, or direct download links. Check for updates in place, catch file conflicts, and go past Source 2\'s 99-pak limit.',
  },
  {
    title: 'CompLock built right in',
    detail:
      'CompLock (deadlockconfig.com) is Deadlock\'s competitive performance config, delivering around 50% higher FPS through tuned engine settings, HUD++, and visual pruning. Shiv watches for CompLock config and mod updates and updates them directly in place without replacing your gameinfo.gi or making you swap pak files by hand. Custom HP Bar and Hitsound builds from the web builder also load straight into your mod list.',
  },
  {
    title: 'Much faster and lighter than the competition',
    detail:
      'Built as a native Rust GPU app instead of Electron or a WebView, Shiv beats both Deadlock Mod Manager and Grimoire by a wide margin on startup speed, memory, and background CPU. It opens in 44 ms, scrolls smoothly across the full catalog, and sits at ~0.008% CPU if you leave it open in the background. Runs on Linux and Windows, with Linux best tested today.',
    href: '#benchmarks',
    linkLabel: 'See the 3-way benchmarks',
  },
];

export const EXTRA_TOOLS: ExtraTool[] = [
  {
    name: 'Gameinfo.gi editor and FPS presets',
    detail:
      'Prefer not to use CompLock? Search and edit gameinfo.gi ConVars directly or apply built-in presets (Pretty, Balanced, Sweaty, Potato).',
  },
  {
    name: 'Themes and languages',
    detail:
      'Brass Noir, CompLock, Cursed Jade, Statlocker, Deadchaps, plus live System/Omarchy colors in dark or light mode across 8 languages.',
  },
  {
    name: 'Post-patch repair and Vanilla launch',
    detail:
      'Scan mods broken by Deadlock updates with a preview and undo, or launch without mods in one click.',
  },
  {
    name: 'Crosshair editor and profiles',
    detail:
      'Live-preview crosshair builder, plus early profile support (note: profiles are not heavily tested yet).',
  },
];

export const BENCHMARK_META = {
  shivVersion: '0.21.0',
  dmmVersion: '2.4.0',
  grimoireVersion: '1.35.1',
  environment:
    'Measured on 2026-12-10 on NixOS Linux (Wayland/Hyprland, Ryzen 7 9800X3D, RTX 4090, 60 GiB RAM), median of 3 runs per app.',
  methodology:
    'Each app ran with an isolated copy of its warm catalog cache (Shiv on Browse with 13,811 mods, DMM on Dashboard, Grimoire on Installed). Full process trees including Electron and WebKit subprocesses were measured via systemd cgroups while left open in the background for 60 seconds.',
};

export const BENCHMARK_ROWS: BenchmarkRow[] = [
  {
    metric: 'Startup to window mapped',
    note: 'Warm cache, exec to visible Wayland window',
    dmm: '203 ms',
    grimoire: '529 ms',
    shiv: '44 ms',
  },
  {
    metric: 'Foreground RAM (PSS / RSS)',
    note: 'Full process tree after 20 s',
    dmm: '836 MB / 1,133 MB',
    grimoire: '715 MB / 1,218 MB',
    shiv: '175 MB / 259 MB',
  },
  {
    metric: 'Background RAM (PSS / RSS)',
    note: 'Left open on another workspace for 60 s',
    dmm: '752 MB / 1,049 MB',
    grimoire: '594 MB / 1,099 MB',
    shiv: '175 MB / 258 MB',
  },
  {
    metric: 'Background CPU (60 s idle)',
    note: 'Total cgroup CPU time (% of 1 core)',
    dmm: '3.62 s (6.04%)',
    grimoire: '1.17 s (1.96%)',
    shiv: '0.005 s (0.008%)',
  },
  {
    metric: 'GPU VRAM (FG / BG)',
    note: 'NVIDIA RTX 4090; DMM WebKitGTK mostly CPU-rasterizes',
    dmm: '6 MiB / 6 MiB',
    grimoire: '103 MiB / 103 MiB',
    shiv: '65 MiB / 49 MiB',
  },
  {
    metric: 'Processes / threads (BG)',
    note: 'Active OS processes and threads while idle',
    dmm: '3 procs / 103 threads',
    grimoire: '8 procs / 88 threads',
    shiv: '1 proc / 11 threads',
  },
  {
    metric: 'Install / runtime size',
    note: 'Package size / Nix runtime closure on disk',
    dmm: '76 MB / 1.2 GiB',
    grimoire: '163 MB / 1.6 GiB',
    shiv: '48 MB / 148 MiB',
  },
];

export const HONEST_GAPS: HonestGap[] = [
  {
    title: 'New project (started November 2026)',
    detail:
      'Shiv is much younger than Deadlock Mod Manager and Grimoire, so you can still run into occasional bugs or rough edges. It is backed by a thorough automated test suite and bugs get fixed quickly.',
  },
  {
    title: 'No 3D models or mature skin support',
    detail:
      'There is no 3D model or particle viewer, no Hero Locker, and no skin shuffle or VFX recoloring. Use Grimoire if skins and cosmetics are your main focus.',
  },
  {
    title: 'Profiles are not well tested',
    detail:
      'Profile switching and manager imports exist, but have not seen the real-world testing that DMM and Grimoire have.',
  },
  {
    title: 'No community suite extras',
    detail:
      'No server browser, server picker, or match stats. Use Deadlock Mod Manager if you want an all-in-one community suite.',
  },
  {
    title: 'Unsigned Windows builds',
    detail:
      'Windows .exe releases are not Authenticode-signed yet and will trigger SmartScreen (every release includes .minisig and .sha256 files).',
  },
];

export const COMPARISON_ROWS: ComparisonRow[] = [
  {
    category: 'Modding',
    dimension: 'Installing mods',
    dmm: 'DMM store, 1-click links, local files, custom sources',
    grimoire: 'GameBanana browse, collections, 1-click links, local files',
    shiv: 'Catalog + GameBanana fallback, drag-and-drop archives, pasted links, custom sources',
  },
  {
    category: 'Modding',
    dimension: 'Skins and cosmetics',
    dmm: 'Hero Skins tab and Mod Foundry tools',
    grimoire: 'Best in class: Hero Locker, live 3D previews, VFX recoloring, skin shuffle',
    shiv: 'Basic mod installs only (no 3D viewer, no Hero Locker, no mature skin tooling)',
  },
  {
    category: 'Modding',
    dimension: '99-pak limit and conflicts',
    dmm: 'Load-order list and basic management',
    grimoire: 'Overflow folders, VPK merge, file overlap view',
    shiv: 'Overflow shards (addons2..10, up to 990 paks) and VPK file conflict dialog',
  },
  {
    category: 'Modding',
    dimension: 'Profiles',
    dmm: 'Mature profiles, share codes, Interchange bundles',
    grimoire: 'Mature profiles, mp1: codes, .modprofile',
    shiv: 'Supported (symlinks/junctions + imports), but early and not heavily tested yet',
  },
  {
    category: 'Performance & config',
    dimension: 'CompLock integration',
    dmm: 'Manual mod/config install and manual file swaps on updates',
    grimoire: 'Manual mod/config install and manual file swaps on updates',
    shiv: 'Built in: detects CompLock config & mod updates and applies them in place without replacing gameinfo.gi or swapping paks; custom HP Bar & Hitsound builders load directly',
  },
  {
    category: 'Performance & config',
    dimension: 'Gameinfo.gi and FPS presets',
    dmm: 'Performance / autoexec settings',
    grimoire: 'Autoexec editor',
    shiv: 'Built-in FPS presets (Pretty/Balanced/Sweaty/Potato) as an alternative to CompLock, plus a searchable gameinfo.gi editor',
  },
  {
    category: 'Performance & config',
    dimension: 'UI stack and speed',
    dmm: 'Tauri + React (WebKitGTK / WebView2); heavier CPU/RAM on Linux',
    grimoire: 'Electron + Chromium; 8 processes, higher RAM and VRAM',
    shiv: 'Native Rust GPU UI (Rune); 44 ms startup, 175 MB PSS, 0.008% background CPU',
  },
  {
    category: 'Maturity & extras',
    dimension: 'Maturity and stability',
    dmm: 'Established, widely tested across Windows and Linux',
    grimoire: 'Established, widely tested across Windows and Linux',
    shiv: 'Started November 2026; can still have bugs, backed by a strong test suite and fast bug fixes (Linux best tested)',
  },
  {
    category: 'Maturity & extras',
    dimension: 'Discord Rich Presence',
    dmm: 'Basic app / status presence',
    grimoire: 'None',
    shiv: 'Native zero-dep gameplay RPC (opt-in, 0 idle CPU): live hero portrait (5 styles), phase, match mode, party size, match timer, tracker button dropdown (Deadlock Labs, Deadchaps, Statlocker, Deadlock API), plus headless Steam %command% wrapper',
  },
  {
    category: 'Maturity & extras',
    dimension: 'Community extras',
    dmm: 'Server browser, server picker, match stats',
    grimoire: 'Cosmetic locker and visual tools',
    shiv: 'Focused on mods, CompLock, Discord RPC, and speed (no server browser or match stats)',
  },
  {
    category: 'Maturity & extras',
    dimension: 'Windows code signing',
    dmm: 'Signed (SignPath.io)',
    grimoire: 'Community / partial',
    shiv: 'Unsigned .exe (.minisig and .sha256 checksums provided)',
  },
];

export function getInstallMethods(version: string): InstallMethod[] {
  return [
    {
      id: 'linux',
      label: 'Linux',
      summary: 'Run the self-updating AppImage, Flatpak, or Nix flake directly on Wayland or X11.',
      commands: `# AppImage (x86_64)
chmod +x Shiv-${version}-x86_64.AppImage
./Shiv-${version}-x86_64.AppImage

# Nix flake
nix run github:baxter-society/shiv`,
      note: 'Flatpak setup and Steam library overrides are documented in the Install guide.',
    },
    {
      id: 'windows',
      label: 'Windows',
      summary: 'Use the per-user installer or the standalone portable executable.',
      commands: `# Per-user installer (no admin rights needed)
Shiv-${version}-x64-setup.exe

# Or standalone portable binary
Shiv-${version}-x64-portable.exe`,
      note: 'Windows builds are not Authenticode-signed yet, so SmartScreen may prompt. Verify against the .minisig and .sha256 files on the release page.',
    },
    {
      id: 'source',
      label: 'From source',
      summary: 'Build with stable Rust or the repository Nix dev shell.',
      commands: `git clone https://github.com/baxter-society/shiv.git
cd shiv
cargo build --release --locked -p shiv-rune --bin shiv`,
      note: 'On Linux, nix develop includes the required Wayland, Vulkan, and font libraries.',
    },
    {
      id: 'cli',
      label: 'CLI',
      summary: 'Optional terminal commands for status, updates, repair, and profiles.',
      commands: `shiv status
shiv update
shiv repair --apply
shiv profiles list`,
      note: 'Once your mods and configs are applied, you can also launch Deadlock directly from Steam.',
    },
  ];
}

export const FAQ_ITEMS: FaqEntry[] = [
  {
    value: 'why-another',
    question: 'Why another mod manager?',
    answer: [
      'None of the other Deadlock mod managers focus on native performance and first-class Linux support. Both Deadlock Mod Manager and Grimoire run on browser engines, which shows up in startup time, memory usage, and background CPU on Linux.',
      'And why not?',
    ],
  },
  {
    value: 'launch-steam',
    question: 'Do I need to launch Deadlock through Shiv every time?',
    answer: [
      'No. Once Shiv has installed your mods or applied CompLock and gameinfo.gi settings, you can launch Deadlock straight from Steam as usual.',
      'If you do leave Shiv open in the background, it uses about 175 MB PSS and ~0.01% CPU on Linux.',
    ],
  },
  {
    value: 'vac-safety',
    question: 'Does Shiv modify game binaries or risk VAC issues?',
    answer: [
      'No. Shiv only manages VPK files in Deadlock\'s addons folders and updates the SearchPaths block in gameinfo.gi, using the standard Source 2 mechanism for community mods.',
      'Backups of gameinfo.gi are kept so you can undo changes or launch Vanilla without mods at any time.',
    ],
  },
  {
    value: 'migration',
    question: 'Can I switch from Deadlock Mod Manager or Grimoire?',
    answer: [
      'Yes. Shiv scans your existing Deadlock addons directory and adopts VPK files already on disk, and supports importing DMM, Grimoire, and Interchange formats. Note that profile switching is still early and less tested than in DMM or Grimoire.',
    ],
  },
  {
    value: 'windows-signing',
    question: 'Why does Windows SmartScreen warn on the .exe releases?',
    answer: [
      'Shiv is an independent GPL-3.0 project and its Windows executables are not Authenticode-signed yet. Every release ships with a .minisig signature and SHA-256 checksum on GitHub Releases.',
    ],
  },
];
