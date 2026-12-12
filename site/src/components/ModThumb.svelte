<script lang="ts">
  interface Props {
    id: string;
    category: string;
    hero?: string;
    blurred?: boolean;
  }

  let { id, category, hero = 'All Heroes', blurred = false }: Props = $props();

  const PALETTES: Record<string, [string, string, string]> = {
    'complock-hud-plus': ['#151b26', '#253549', '#38bdf8'],
    'complock-engine-preset': ['#141b18', '#1f352b', '#4ade80'],
    'haze-noir-trench': ['#1a1622', '#31233f', '#c9a44c'],
    'abrams-brass-bulwark': ['#1e1812', '#3d2c1b', '#e5a94c'],
    'crisp-soul-confirm': ['#12161c', '#1e2836', '#2dd4bf'],
    'clean-minimap-callouts': ['#131a21', '#213344', '#60a5fa'],
    'paradox-obsidian-carbine': ['#11161f', '#1c2b40', '#38bdf8'],
    'minimal-hitmarkers': ['#161319', '#2b1e33', '#f472b6'],
    'clean-lane-fog': ['#171d24', '#2c3d4f', '#93c5fd'],
    'lash-belltower-sfx': ['#1b1611', '#382a1a', '#f59e0b'],
    'infernus-ember-gloves': ['#1f1312', '#451d1a', '#f97316'],
    'shop-quick-compare': ['#151916', '#243327', '#69e799'],
    'vindicta-midnight-cloak': ['#1a1324', '#39224d', '#c084fc'],
  };

  const colors = $derived(PALETTES[id] ?? ['#16181d', '#282c36', '#c9a44c']);
  const gradId = $derived(`thumb-g-${id.replace(/[^a-z0-9]/gi, '')}`);
</script>

<div class="thumb-wrap" data-blurred={blurred ? 'true' : 'false'} aria-hidden="true">
  <svg viewBox="0 0 160 90" width="160" height="90" class="thumb-svg">
    <defs>
      <linearGradient id={gradId} x1="0" y1="0" x2="1" y2="1">
        <stop offset="0%" stop-color={colors[0]} />
        <stop offset="100%" stop-color={colors[1]} />
      </linearGradient>
    </defs>

    <rect width="160" height="90" fill={`url(#${gradId})`} />

    {#if category === 'Audio'}
      <rect x="0" y="0" width="160" height="90" fill="rgba(0,0,0,0.28)" />
      <g fill={colors[2]} opacity="0.28">
        <rect x="20" y="38" width="5" height="14" rx="2" />
        <rect x="30" y="28" width="5" height="34" rx="2" />
        <rect x="40" y="20" width="5" height="50" rx="2" />
        <rect x="50" y="32" width="5" height="26" rx="2" />
        <rect x="105" y="32" width="5" height="26" rx="2" />
        <rect x="115" y="20" width="5" height="50" rx="2" />
        <rect x="125" y="28" width="5" height="34" rx="2" />
        <rect x="135" y="38" width="5" height="14" rx="2" />
      </g>
      <circle cx="80" cy="45" r="18" fill="rgba(0,0,0,0.42)" stroke={colors[2]} stroke-width="1.5" />
      <path
        d="M77 52V37l12-3v14"
        fill="none"
        stroke={colors[2]}
        stroke-width="2"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <circle cx="74.5" cy="52" r="2.8" fill={colors[2]} />
      <circle cx="86.5" cy="48.5" r="2.8" fill={colors[2]} />
    {:else if category === 'HUD'}
      <g opacity="0.18" stroke="#fff" stroke-width="0.6">
        <line x1="0" y1="30" x2="160" y2="30" />
        <line x1="0" y1="60" x2="160" y2="60" />
        <line x1="53" y1="0" x2="53" y2="90" />
        <line x1="107" y1="0" x2="107" y2="90" />
      </g>
      <rect x="14" y="14" width="52" height="10" rx="2" fill="rgba(0,0,0,0.55)" />
      <rect x="16" y="16" width="38" height="6" rx="1.5" fill={colors[2]} />
      <rect x="14" y="28" width="34" height="5" rx="1.5" fill="rgba(255,255,255,0.25)" />
      <circle cx="132" cy="64" r="16" fill="rgba(0,0,0,0.5)" stroke={colors[2]} stroke-width="1.5" />
      <circle cx="132" cy="64" r="3" fill={colors[2]} />
      <circle cx="125" cy="58" r="2" fill="#f87171" />
      <circle cx="139" cy="69" r="2" fill="#4ade80" />
      <text
        x="76"
        y="52"
        fill={colors[2]}
        font-family="monospace"
        font-size="16"
        font-weight="700"
      >
        -248
      </text>
    {:else if category === 'Performance'}
      <path d="M0 68 L36 52 L68 58 L108 32 L160 20 L160 90 L0 90 Z" fill={colors[2]} opacity="0.18" />
      <polyline
        points="0,68 36,52 68,58 108,32 160,20"
        fill="none"
        stroke={colors[2]}
        stroke-width="2.2"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
      <rect x="12" y="12" width="66" height="22" rx="4" fill="rgba(0,0,0,0.55)" />
      <text
        x="20"
        y="27"
        fill={colors[2]}
        font-family="monospace"
        font-size="11"
        font-weight="700"
      >
        +52% FPS
      </text>
    {:else if category === 'Gameplay'}
      <g fill="rgba(0,0,0,0.45)" stroke={colors[2]} stroke-opacity="0.4" stroke-width="1">
        <rect x="16" y="14" width="38" height="26" rx="3" />
        <rect x="61" y="14" width="38" height="26" rx="3" />
        <rect x="106" y="14" width="38" height="26" rx="3" />
        <rect x="16" y="48" width="38" height="26" rx="3" />
        <rect x="61" y="48" width="38" height="26" rx="3" />
        <rect x="106" y="48" width="38" height="26" rx="3" />
      </g>
      <rect x="61" y="14" width="38" height="26" rx="3" fill={colors[2]} opacity="0.28" />
      <circle cx="80" cy="27" r="6" fill={colors[2]} />
    {:else}
      <!-- Skins / Hero artwork -->
      <circle cx="118" cy="26" r="38" fill={colors[2]} opacity="0.18" />
      <polygon points="0,90 54,28 112,90" fill="rgba(0,0,0,0.34)" />
      <polygon points="48,90 108,18 160,90" fill="rgba(0,0,0,0.24)" />
      <circle cx="80" cy="36" r="14" fill="rgba(0,0,0,0.52)" stroke={colors[2]} stroke-width="1.6" />
      <path d="M54 78 C58 58, 102 58, 106 78" fill="rgba(0,0,0,0.52)" stroke={colors[2]} stroke-width="1.6" />
      <rect x="10" y="68" width="58" height="14" rx="2.5" fill="rgba(0,0,0,0.62)" />
      <text
        x="16"
        y="78"
        fill={colors[2]}
        font-family="sans-serif"
        font-size="8.5"
        font-weight="700"
        letter-spacing="0.6"
      >
        {hero.toUpperCase()}
      </text>
    {/if}
  </svg>
</div>

<style>
  .thumb-wrap {
    position: relative;
    width: 100%;
    aspect-ratio: 16 / 9;
    border-radius: 5px;
    overflow: hidden;
    border: 1px solid var(--border);
    background-color: var(--bg-sunken);
    flex-shrink: 0;
  }

  .thumb-svg {
    display: block;
    width: 100%;
    height: 100%;
    transition: filter 180ms ease;
  }

  .thumb-wrap[data-blurred='true'] .thumb-svg {
    filter: blur(8px) brightness(0.8);
    transform: scale(1.12);
  }
</style>
