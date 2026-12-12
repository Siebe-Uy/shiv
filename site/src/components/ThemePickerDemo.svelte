<script lang="ts">
  import { onMount } from 'svelte';
  import {
    applyColorMode,
    applyThemeId,
    readStoredMode,
    readStoredTheme,
    THEME_SYNC_EVENT,
    type ColorMode,
    type ThemeId,
  } from '../lib/theme';
  import styles from './ThemePickerDemo.module.css';

  interface ThemeCardSpec {
    id: ThemeId;
    label: string;
    note: string;
    swatches: [string, string, string, string];
  }

  const THEMES: ThemeCardSpec[] = [
    {
      id: 'brass-noir',
      label: 'Brass Noir',
      note: 'Warm charcoal & antique brass',
      swatches: ['#121110', '#1E1B17', '#C9A44C', '#EDE6D6'],
    },
    {
      id: 'complock',
      label: 'CompLock',
      note: 'Crisp slate & cyan telemetry',
      swatches: ['#0F1114', '#161A20', '#38BDF8', '#F2F4F7'],
    },
    {
      id: 'cursed-jade',
      label: 'Cursed Jade',
      note: 'Deep abyssal teal & jade',
      swatches: ['#0C1214', '#131D20', '#2DD4BF', '#EBF4F3'],
    },
    {
      id: 'statlocker',
      label: 'Statlocker',
      note: 'Obsidian dark & emerald',
      swatches: ['#0A0A0A', '#121212', '#69E799', '#F7FAFC'],
    },
    {
      id: 'deadchaps',
      label: 'Deadchaps',
      note: 'Pure black & neon violet',
      swatches: ['#0A0A0A', '#141415', '#9D74F7', '#FFFFFF'],
    },
  ];

  const MODES: { id: ColorMode; label: string }[] = [
    { id: 'dark', label: 'Dark' },
    { id: 'light', label: 'Light' },
    { id: 'system', label: 'Auto' },
  ];

  let committedTheme = $state<ThemeId>('brass-noir');
  let hoveredTheme = $state<ThemeId | null>(null);
  let mode = $state<ColorMode>('system');

  function setDomTheme(theme: ThemeId) {
    if (typeof document === 'undefined') return;
    if (theme === 'brass-noir') {
      delete document.documentElement.dataset.theme;
    } else {
      document.documentElement.dataset.theme = theme;
    }
  }

  onMount(() => {
    committedTheme = readStoredTheme();
    mode = readStoredMode();

    const onSync = (event: Event) => {
      const detail = (event as CustomEvent<{ mode?: ColorMode; theme?: ThemeId }>).detail;
      if (detail?.theme && detail.theme !== committedTheme) {
        committedTheme = detail.theme;
      }
      if (detail?.mode && detail.mode !== mode) {
        mode = detail.mode;
      }
    };

    window.addEventListener(THEME_SYNC_EVENT, onSync);
    return () => {
      window.removeEventListener(THEME_SYNC_EVENT, onSync);
      if (hoveredTheme) {
        setDomTheme(committedTheme);
      }
    };
  });

  function previewTheme(theme: ThemeId) {
    hoveredTheme = theme;
    setDomTheme(theme);
  }

  function clearPreview() {
    if (hoveredTheme !== null) {
      hoveredTheme = null;
      setDomTheme(committedTheme);
    }
  }

  function selectTheme(theme: ThemeId) {
    committedTheme = theme;
    hoveredTheme = null;
    applyThemeId(theme);
  }

  function selectMode(next: ColorMode) {
    mode = next;
    applyColorMode(next);
  }
</script>

<div class={styles.picker} role="region" aria-label="Interactive Theme Picker">
  <div class={styles.topRow}>
    <div class={styles.heading}>
      <span class={styles.title}>Live Theme Picker</span>
      <span class={styles.subtitle}>
        Hover any palette to preview it live across this page, or click to apply.
      </span>
    </div>

    <div class={styles.modeGroup} role="group" aria-label="Theme color mode">
      {#each MODES as m (m.id)}
        <button
          type="button"
          class={styles.modeBtn}
          aria-pressed={mode === m.id}
          onclick={() => selectMode(m.id)}
        >
          {m.label}
        </button>
      {/each}
    </div>
  </div>

  <div class={styles.grid} role="group" aria-label="Shiv themes" onpointerleave={clearPreview}>
    {#each THEMES as theme (theme.id)}
      {@const isSelected = committedTheme === theme.id}
      {@const isPreviewing = hoveredTheme === theme.id && !isSelected}
      <button
        type="button"
        class={styles.card}
        aria-pressed={isSelected}
        onpointerenter={() => previewTheme(theme.id)}
        onfocus={() => previewTheme(theme.id)}
        onblur={clearPreview}
        onclick={() => selectTheme(theme.id)}
      >
        <span class={styles.cardHead}>
          <span class={styles.cardName}>{theme.label}</span>
          {#if isSelected}
            <span class={styles.badge}>Active</span>
          {:else if isPreviewing}
            <span class={styles.badge}>Preview</span>
          {/if}
        </span>
        <span class={styles.swatches} aria-hidden="true">
          {#each theme.swatches as hex, i (i)}
            <span class={styles.swatch} style={`background-color: ${hex};`}></span>
          {/each}
        </span>
        <span class={styles.cardNote}>{theme.note}</span>
      </button>
    {/each}
  </div>
</div>
