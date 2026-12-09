<script lang="ts">
  import { onMount } from 'svelte';
  import {
    SegmentedControl,
    SegmentedControlIndicator,
    SegmentedControlItem,
  } from '@ui-sdk/svelte/segmented-control';
  import {
    applyColorMode,
    readStoredMode,
    THEME_SYNC_EVENT,
    type ColorMode,
  } from '../lib/theme';
  import styles from './ModeToggle.module.css';

  let mode = $state<ColorMode>('system');

  onMount(() => {
    mode = readStoredMode();

    const onSync = (event: Event) => {
      const detail = (event as CustomEvent<{ mode?: ColorMode }>).detail;
      if (detail?.mode && detail.mode !== mode) {
        mode = detail.mode;
      }
    };

    window.addEventListener(THEME_SYNC_EVENT, onSync);
    return () => window.removeEventListener(THEME_SYNC_EVENT, onSync);
  });

  function handleChange(next: string | null) {
    if (next === 'light' || next === 'system' || next === 'dark') {
      mode = next;
      applyColorMode(next);
    }
  }
</script>

<SegmentedControl
  class={styles.control}
  aria-label="Color mode"
  value={mode}
  onValueChange={handleChange}
>
  <SegmentedControlIndicator class={styles.indicator} />
  <SegmentedControlItem class={styles.item} value="light">Light</SegmentedControlItem>
  <SegmentedControlItem class={styles.item} value="system">Auto</SegmentedControlItem>
  <SegmentedControlItem class={styles.item} value="dark">Dark</SegmentedControlItem>
</SegmentedControl>
