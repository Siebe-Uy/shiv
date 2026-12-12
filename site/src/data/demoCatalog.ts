export interface DemoCatalogMod {
  id: string;
  submissionId: number;
  fileId: number;
  name: string;
  author: string;
  category: 'HUD' | 'Skins' | 'Audio' | 'Performance' | 'Gameplay';
  hero: string;
  summary: string;
  downloads: number;
  likes: number;
  updatedDaysAgo: number;
  nsfw?: boolean;
}

export interface DemoProfileEntry {
  id: string;
  source: string;
  submissionId: number;
  fileId: number;
  name: string;
  author: string;
  category: string;
  enabled: boolean;
}

export interface DemoProfile {
  id: string;
  name: string;
  description: string;
  mods: DemoProfileEntry[];
}

export const DEMO_CATALOG_MODS: DemoCatalogMod[] = [
  {
    id: 'complock-hud-plus',
    submissionId: 582101,
    fileId: 1384210,
    name: 'CompLock HUD++ Damage Numbers',
    author: 'CompLock',
    category: 'HUD',
    hero: 'All Heroes',
    summary: 'Crisp stacked damage numbers, minimal clutter, and clear crit callouts.',
    downloads: 84200,
    likes: 2340,
    updatedDaysAgo: 2,
  },
  {
    id: 'complock-engine-preset',
    submissionId: 582104,
    fileId: 1384215,
    name: 'CompLock Sweaty FPS Pack',
    author: 'CompLock',
    category: 'Performance',
    hero: 'All Heroes',
    summary: 'Low-latency visibility pass with cleaner particles and ~50% higher FPS.',
    downloads: 112500,
    likes: 3180,
    updatedDaysAgo: 1,
  },
  {
    id: 'haze-noir-trench',
    submissionId: 571420,
    fileId: 1351902,
    name: 'Noir Trench Haze',
    author: 'VelvetVPK',
    category: 'Skins',
    hero: 'Haze',
    summary: 'Brass-accented trench coat with muted twilight smoke trails.',
    downloads: 46800,
    likes: 1520,
    updatedDaysAgo: 5,
  },
  {
    id: 'abrams-brass-bulwark',
    submissionId: 569811,
    fileId: 1347708,
    name: 'Brass Bulwark Abrams',
    author: 'FoundryWorks',
    category: 'Skins',
    hero: 'Abrams',
    summary: 'Weathered gilded tome and warm lantern glow on charge impact.',
    downloads: 31900,
    likes: 980,
    updatedDaysAgo: 9,
  },
  {
    id: 'crisp-soul-confirm',
    submissionId: 579330,
    fileId: 1378820,
    name: 'Crisp Soul Confirm Audio',
    author: 'EchoLane',
    category: 'Audio',
    hero: 'All Heroes',
    summary: 'Distinct high-clarity chime for soul secures and denies in busy teamfights.',
    downloads: 63400,
    likes: 1890,
    updatedDaysAgo: 4,
  },
  {
    id: 'clean-minimap-callouts',
    submissionId: 574210,
    fileId: 1360442,
    name: 'High-Contrast Minimap Icons',
    author: 'LaneSense',
    category: 'HUD',
    hero: 'All Heroes',
    summary: 'Sharper hero silhouettes and objective timers readable at a glance.',
    downloads: 52100,
    likes: 1410,
    updatedDaysAgo: 6,
  },
  {
    id: 'paradox-obsidian-carbine',
    submissionId: 564902,
    fileId: 1331105,
    name: 'Obsidian Kinetic Carbine',
    author: 'ChronoCraft',
    category: 'Skins',
    hero: 'Paradox',
    summary: 'Matte carbon rifle finish with cyan charge telemetry.',
    downloads: 27400,
    likes: 865,
    updatedDaysAgo: 12,
  },
  {
    id: 'minimal-hitmarkers',
    submissionId: 580115,
    fileId: 1380012,
    name: 'Minimalist Headshot Hitsounds',
    author: 'CompLock',
    category: 'Audio',
    hero: 'All Heroes',
    summary: 'Tight, non-fatiguing crit feedback tuned for long ranked sessions.',
    downloads: 71300,
    likes: 2105,
    updatedDaysAgo: 3,
  },
  {
    id: 'clean-lane-fog',
    submissionId: 577640,
    fileId: 1372094,
    name: 'Clear Sightlines Skybox',
    author: 'OptiFrame',
    category: 'Performance',
    hero: 'All Heroes',
    summary: 'Reduces distant volumetric haze for cleaner mid-lane target contrast.',
    downloads: 44700,
    likes: 1290,
    updatedDaysAgo: 7,
  },
  {
    id: 'lash-belltower-sfx',
    submissionId: 568220,
    fileId: 1341900,
    name: 'Belltower Slam Audio',
    author: 'SkylineAudio',
    category: 'Audio',
    hero: 'Lash',
    summary: 'Resonant brass bell cue on Death Slam lock-on and landing.',
    downloads: 38900,
    likes: 1640,
    updatedDaysAgo: 8,
  },
  {
    id: 'infernus-ember-gloves',
    submissionId: 561180,
    fileId: 1320541,
    name: 'Ember Syndicate Infernus',
    author: 'CinderMod',
    category: 'Skins',
    hero: 'Infernus',
    summary: 'Deep crimson suit with refined flame trail particles.',
    downloads: 29500,
    likes: 910,
    updatedDaysAgo: 15,
  },
  {
    id: 'shop-quick-compare',
    submissionId: 575990,
    fileId: 1366520,
    name: 'Compact Item Shop Grid',
    author: 'GridUI',
    category: 'Gameplay',
    hero: 'All Heroes',
    summary: 'Tighter tier spacing so late-game counter items stay one click away.',
    downloads: 35600,
    likes: 1120,
    updatedDaysAgo: 11,
  },
  {
    id: 'vindicta-midnight-cloak',
    submissionId: 573004,
    fileId: 1356118,
    name: 'Midnight Pinup Vindicta',
    author: 'NocturneArt',
    category: 'Skins',
    hero: 'Vindicta',
    summary: 'Stylized evening attire — flagged mature for automatic NSFW blur testing.',
    downloads: 19800,
    likes: 640,
    updatedDaysAgo: 14,
    nsfw: true,
  },
];

export const INITIAL_DEMO_PROFILES: DemoProfile[] = [
  {
    id: 'ranked-complock',
    name: 'Ranked / CompLock',
    description: 'High-FPS competitive setup with crisp audio and HUD++.',
    mods: [
      {
        id: 'complock-engine-preset',
        source: 'complock',
        submissionId: 582104,
        fileId: 1384215,
        name: 'CompLock Sweaty FPS Pack',
        author: 'CompLock',
        category: 'Performance',
        enabled: true,
      },
      {
        id: 'complock-hud-plus',
        source: 'complock',
        submissionId: 582101,
        fileId: 1384210,
        name: 'CompLock HUD++ Damage Numbers',
        author: 'CompLock',
        category: 'HUD',
        enabled: true,
      },
      {
        id: 'crisp-soul-confirm',
        source: 'gamebanana',
        submissionId: 579330,
        fileId: 1378820,
        name: 'Crisp Soul Confirm Audio',
        author: 'EchoLane',
        category: 'Audio',
        enabled: true,
      },
    ],
  },
  {
    id: 'casual-skins',
    name: 'Casual Skins',
    description: 'Hero cosmetics and custom audio for unranked matches.',
    mods: [
      {
        id: 'haze-noir-trench',
        source: 'gamebanana',
        submissionId: 571420,
        fileId: 1351902,
        name: 'Noir Trench Haze',
        author: 'VelvetVPK',
        category: 'Skins',
        enabled: true,
      },
      {
        id: 'lash-belltower-sfx',
        source: 'gamebanana',
        submissionId: 568220,
        fileId: 1341900,
        name: 'Belltower Slam Audio',
        author: 'SkylineAudio',
        category: 'Audio',
        enabled: true,
      },
    ],
  },
  {
    id: 'vanilla',
    name: 'Vanilla',
    description: 'Zero active mods for clean patch verification.',
    mods: [],
  },
];
