<script lang="ts">
  import {
    SegmentedControl,
    SegmentedControlIndicator,
    SegmentedControlItem,
  } from '@ui-sdk/svelte/segmented-control';
  import {
    COMPARISON_ROWS,
    HONEST_GAPS,
    type ComparisonRow,
  } from '../data/landing';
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
  <div class={styles.gapsBox}>
    <h3 class={styles.gapsTitle}>Where Shiv is not good yet</h3>
    <ul class={styles.gapsList}>
      {#each HONEST_GAPS as gap (gap.title)}
        <li>
          <strong>{gap.title}:</strong> {gap.detail}
        </li>
      {/each}
    </ul>
  </div>

  <div class={styles.toolbar}>
    <SegmentedControl
      class={styles.filterControl}
      aria-label="Comparison category"
      value={category}
      onValueChange={(next) => {
        if (
          next === 'All' ||
          next === 'Modding' ||
          next === 'Performance & config' ||
          next === 'Maturity & extras'
        ) {
          category = next;
        }
      }}
    >
      <SegmentedControlIndicator class={styles.indicator} />
      <SegmentedControlItem class={styles.item} value="All">All</SegmentedControlItem>
      <SegmentedControlItem class={styles.item} value="Modding">Modding</SegmentedControlItem>
      <SegmentedControlItem class={styles.item} value="Performance & config">
        Performance & config
      </SegmentedControlItem>
      <SegmentedControlItem class={styles.item} value="Maturity & extras">
        Maturity & extras
      </SegmentedControlItem>
    </SegmentedControl>
  </div>

  <div class={styles.tableWrap}>
    <table class={styles.table}>
      <thead>
        <tr>
          <th>Area</th>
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
        Mature, all-in-one community suite with a server browser, server picker, match stats, Mod Foundry, Discord RPC, and signed Windows releases.
      </p>
    </div>
    <div class={styles.posItem}>
      <h3>Grimoire</h3>
      <p>
        Best choice for skins and cosmetics: Hero Locker, 3D model and particle previews, ability VFX recoloring, and mature profile management.
      </p>
    </div>
    <div class={styles.posItem}>
      <h3>Shiv</h3>
      <p>
        Started in November 2026 and still growing, but already strong if you want fast mod installing, built-in CompLock integration, and a light native UI.
      </p>
    </div>
  </div>
</div>
