<script lang="ts">
  import { onMount } from 'svelte';
  import {
    applyColorMode,
    applyThemeId,
    readStoredMode,
    readStoredTheme,
    resolveEffectiveMode,
    setDocumentTheme,
    THEME_OPTIONS,
    THEME_SYNC_EVENT,
    type ColorMode,
    type ThemeId,
  } from '../lib/theme';
  import styles from './ThemePickerDemo.module.css';

  interface ThemeMeta {
    darkNote: string;
    lightNote: string;
    darkSwatches: [string, string, string, string];
    lightSwatches: [string, string, string, string];
  }

  const THEME_DETAILS: Record<ThemeId, ThemeMeta> = {
    'brass-noir': {
      darkNote: 'Warm charcoal & antique brass',
      lightNote: 'Warm parchment & burnished brass',
      darkSwatches: ['#121110', '#1E1B17', '#C9A44C', '#EDE6D6'],
      lightSwatches: ['#F6F2E8', '#FFFFFF', '#9C7B2E', '#121110'],
    },
    complock: {
      darkNote: 'Crisp slate & cyan telemetry',
      lightNote: 'Paper slate & signal vermilion',
      darkSwatches: ['#0F1114', '#161A20', '#38BDF8', '#F2F4F7'],
      lightSwatches: ['#F1F1EE', '#FAFAF8', '#C73B00', '#111210'],
    },
    'cursed-jade': {
      darkNote: 'Deep abyssal teal & jade',
      lightNote: 'Pale mist & deep teal',
      darkSwatches: ['#0C1214', '#131D20', '#2DD4BF', '#EBF4F3'],
      lightSwatches: ['#EEF4F2', '#F9FCFB', '#0F766E', '#10201E'],
    },
    statlocker: {
      darkNote: 'Obsidian dark & emerald',
      lightNote: 'Soft sage & forest green',
      darkSwatches: ['#0A0A0A', '#121212', '#69E799', '#F7FAFC'],
      lightSwatches: ['#F2F7F4', '#FFFFFF', '#1D7A49', '#101A14'],
    },
    deadchaps: {
      darkNote: 'Pure black & neon violet',
      lightNote: 'Soft lavender & royal violet',
      darkSwatches: ['#0A0A0A', '#141415', '#9D74F7', '#FFFFFF'],
      lightSwatches: ['#F6F5FB', '#FFFFFF', '#6D28D9', '#161321'],
    },
  };

  const MODES: { id: ColorMode; label: string }[] = [
    { id: 'dark', label: 'Dark' },
    { id: 'light', label: 'Light' },
    { id: 'system', label: 'Auto' },
  ];

  let committedTheme = $state<ThemeId>('brass-noir');
  let hoveredTheme = $state<ThemeId | null>(null);
  let mode = $state<ColorMode>('system');

  const effectiveMode = $derived(resolveEffectiveMode(mode));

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
        setDocumentTheme(committedTheme);
      }
    };
  });

  function previewTheme(theme: ThemeId) {
    hoveredTheme = theme;
    setDocumentTheme(theme);
  }

  function clearPreview() {
    if (hoveredTheme !== null) {
      hoveredTheme = null;
      setDocumentTheme(committedTheme);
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
    {#each THEME_OPTIONS as theme (theme.id)}
      {@const details = THEME_DETAILS[theme.id]}
      {@const swatches = effectiveMode === 'light' ? details.lightSwatches : details.darkSwatches}
      {@const note = effectiveMode === 'light' ? details.lightNote : details.darkNote}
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
          {#each swatches as hex, i (i)}
            <span class={styles.swatch} style={`background-color: ${hex};`}></span>
          {/each}
        </span>
        <span class={styles.cardNote}>{note}</span>
      </button>
    {/each}
  </div>
</div>
