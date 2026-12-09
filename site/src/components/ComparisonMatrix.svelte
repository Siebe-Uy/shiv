<script lang="ts">
  import {
    SegmentedControl,
    SegmentedControlIndicator,
    SegmentedControlItem,
  } from '@ui-sdk/svelte/segmented-control';
  import { COMPARISON_ROWS, type ComparisonRow } from '../data/landing';
  import styles from './ComparisonMatrix.module.css';

  type Filter = 'All' | ComparisonRow['category'];

  let category = $state<Filter>('All');

  const visibleRows = $derived(
    category === 'All'
      ? COMPARISON_ROWS
      : COMPARISON_ROWS.filter((row) => row.category === category),
  );
</script>

<div class={styles.wrapper}>
  <div class={styles.toolbar}>
    <SegmentedControl
      class={styles.filterControl}
      aria-label="Comparison category"
      value={category}
      onValueChange={(next) => {
        if (
          next === 'All' ||
          next === 'Runtime' ||
          next === 'Mod library' ||
          next === 'Competitive and CLI'
        ) {
          category = next;
        }
      }}
    >
      <SegmentedControlIndicator class={styles.indicator} />
      <SegmentedControlItem class={styles.item} value="All">All</SegmentedControlItem>
      <SegmentedControlItem class={styles.item} value="Runtime">Runtime</SegmentedControlItem>
      <SegmentedControlItem class={styles.item} value="Mod library">Mod library</SegmentedControlItem>
      <SegmentedControlItem class={styles.item} value="Competitive and CLI">
        Competitive and CLI
      </SegmentedControlItem>
    </SegmentedControl>
  </div>

  <div class={styles.tableWrap}>
    <table class={styles.table}>
      <thead>
        <tr>
          <th>Dimension</th>
          <th>Deadlock Mod Manager</th>
          <th>Grimoire</th>
          <th class={styles.shivCol}>Shiv</th>
        </tr>
      </thead>
      <tbody>
        {#each visibleRows as row (row.dimension)}
          <tr>
            <td class={styles.dimCell}>{row.dimension}</td>
            <td>{row.dmm}</td>
            <td>{row.grimoire}</td>
            <td class={styles.shivCell}>{row.shiv}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>

  <div class={styles.positioningGrid}>
    <div class={styles.posItem}>
      <h3>Deadlock Mod Manager</h3>
      <p>
        Fits players who want an all-in-one community suite with a server browser, firewall server picker, match stats, and Discord Rich Presence, and do not mind WebView memory usage.
      </p>
    </div>
    <div class={styles.posItem}>
      <h3>Grimoire</h3>
      <p>
        Fits cosmetic power users looking for a per-slot Hero Locker, live 3D particle previews, ability VFX recoloring, and skin shuffling.
      </p>
    </div>
    <div class={styles.posItem}>
      <h3>Shiv</h3>
      <p>
        Fits Linux, Steam Deck, and competitive players who want sub-millisecond search, deterministic post-patch repair, CompLock presets, and zero resident RAM once a match starts.
      </p>
    </div>
  </div>
</div>
