<script lang="ts">
  import { DEMO_CATALOG_MODS, type DemoCatalogMod } from '../data/demoCatalog';
  import ModThumb from './ModThumb.svelte';
  import styles from './InteractiveStudio.module.css';

  type CategoryFilter = 'All' | DemoCatalogMod['category'];
  type SortMode = 'downloads' | 'likes' | 'updated';
  type ViewMode = 'list' | 'grid';

  interface Props {
    activeModIds: Set<string>;
    onToggleMod: (mod: DemoCatalogMod) => void;
  }

  let { activeModIds, onToggleMod }: Props = $props();

  const CATEGORIES: CategoryFilter[] = [
    'All',
    'HUD',
    'Performance',
    'Skins',
    'Audio',
    'Gameplay',
  ];

  const HEROES = [
    'All Heroes',
    ...Array.from(new Set(DEMO_CATALOG_MODS.map((m) => m.hero))).filter(
      (h) => h !== 'All Heroes',
    ),
  ];

  let query = $state('');
  let category = $state<CategoryFilter>('All');
  let heroFilter = $state<string>('All Heroes');
  let sortBy = $state<SortMode>('downloads');
  let viewMode = $state<ViewMode>('list');
  let blurNsfw = $state(true);
  let favoritesOnly = $state(false);
  let favorites = $state<Set<string>>(new Set(['complock-hud-plus']));

  const filteredMods = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const list = DEMO_CATALOG_MODS.filter((mod) => {
      if (category !== 'All' && mod.category !== category) return false;
      if (heroFilter !== 'All Heroes' && mod.hero !== heroFilter) return false;
      if (favoritesOnly && !favorites.has(mod.id)) return false;
      if (!q) return true;
      return (
        mod.name.toLowerCase().includes(q) ||
        mod.author.toLowerCase().includes(q) ||
        mod.hero.toLowerCase().includes(q) ||
        mod.summary.toLowerCase().includes(q)
      );
    });
    return [...list].sort((a, b) => {
      if (sortBy === 'likes') return b.likes - a.likes;
      if (sortBy === 'updated') return a.updatedDaysAgo - b.updatedDaysAgo;
      return b.downloads - a.downloads;
    });
  });

  function formatCompact(n: number): string {
    if (n >= 1000) return `${(n / 1000).toFixed(1).replace(/\.0$/, '')}k`;
    return String(n);
  }

  function toggleFavorite(id: string) {
    const next = new Set(favorites);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    favorites = next;
  }
</script>

<div class={styles.viewHeader}>
  <div>
    <div class={styles.viewTitleRow}>
      <h3 class={styles.viewTitle}>Mod Catalog</h3>
      <span class={styles.countPill}>{filteredMods.length} sample mods</span>
    </div>
    <p class={styles.viewSub}>
      Browse the sample catalog, test instant filtering, and stage mods into your active profile.
    </p>
  </div>
  <span class={styles.sourceChip}>Sample Catalog ({DEMO_CATALOG_MODS.length})</span>
</div>

<div class={styles.subTabs} role="group" aria-label="Mod categories">
  {#each CATEGORIES as cat (cat)}
    <button
      type="button"
      class={styles.subTab}
      aria-pressed={category === cat}
      onclick={() => (category = cat)}
    >
      {cat}
    </button>
  {/each}
</div>

<div class={styles.toolbar}>
  <div class={styles.toolbarLeft}>
    <input
      class={styles.searchInput}
      type="search"
      aria-label="Search mods"
      placeholder="Search mods, heroes, authors..."
      bind:value={query}
    />
    <select class={styles.select} aria-label="Filter by hero" bind:value={heroFilter}>
      {#each HEROES as hero (hero)}
        <option value={hero}>{hero}</option>
      {/each}
    </select>
    <select class={styles.select} aria-label="Sort mods" bind:value={sortBy}>
      <option value="downloads">Downloads</option>
      <option value="likes">Most liked</option>
      <option value="updated">Updated</option>
    </select>
    <button
      type="button"
      class={styles.iconAction}
      aria-pressed={favoritesOnly}
      onclick={() => (favoritesOnly = !favoritesOnly)}
    >
      ★ Favorites
    </button>
  </div>

  <div class={styles.toolbarRight}>
    <label class={styles.toggleLabel}>
      <input type="checkbox" bind:checked={blurNsfw} />
      <span>Blur NSFW</span>
    </label>
    <div class={styles.viewSwitch} role="group" aria-label="Catalog layout">
      <button
        type="button"
        class={styles.viewBtn}
        aria-label="Grid view"
        aria-pressed={viewMode === 'grid'}
        onclick={() => (viewMode = 'grid')}
      >
        <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5">
          <rect x="2" y="2" width="5" height="5" rx="1" />
          <rect x="9" y="2" width="5" height="5" rx="1" />
          <rect x="2" y="9" width="5" height="5" rx="1" />
          <rect x="9" y="9" width="5" height="5" rx="1" />
        </svg>
      </button>
      <button
        type="button"
        class={styles.viewBtn}
        aria-label="List view"
        aria-pressed={viewMode === 'list'}
        onclick={() => (viewMode = 'list')}
      >
        <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.6">
          <path d="M2.5 4h11M2.5 8h11M2.5 12h11" stroke-linecap="round" />
        </svg>
      </button>
    </div>
  </div>
</div>

{#if filteredMods.length === 0}
  <div class={styles.emptyState}>
    {#if query.trim()}
      No sample mods match "{query.trim()}". Try clearing your search or filters.
    {:else}
      No sample mods match the selected filters.
    {/if}
  </div>
{:else if viewMode === 'list'}
  <div class={styles.listBody}>
    {#each filteredMods as mod (mod.id)}
      {@const inProfile = activeModIds.has(mod.id)}
      {@const isFav = favorites.has(mod.id)}
      <article class={styles.modRow}>
        <div class={styles.modRowLeft}>
          <div class={styles.rowThumb}>
            <ModThumb
              id={mod.id}
              category={mod.category}
              hero={mod.hero}
              blurred={Boolean(mod.nsfw && blurNsfw)}
            />
          </div>
          <div class={styles.rowInfo}>
            <div class={styles.titleLine}>
              <span class={styles.modTitle}>{mod.name}</span>
              {#if mod.nsfw}
                <span class={styles.nsfwTag}>NSFW</span>
              {/if}
            </div>
            <div class={styles.metaLine}>
              <span>By {mod.author}</span>
              <span class={styles.chipTag}>{mod.category}</span>
              {#if mod.hero !== 'All Heroes'}
                <span class={styles.chipTag}>{mod.hero}</span>
              {/if}
            </div>
          </div>
        </div>

        <div class={styles.modRowRight}>
          <div class={styles.rowStats}>
            <span>↓ {formatCompact(mod.downloads)}</span>
            <span>♡ {formatCompact(mod.likes)}</span>
            <span>{mod.updatedDaysAgo}d ago</span>
          </div>
          <button
            type="button"
            class={`${styles.iconAction} ${styles.starBtn}`}
            aria-label={isFav ? `Unfavorite ${mod.name}` : `Favorite ${mod.name}`}
            aria-pressed={isFav}
            onclick={() => toggleFavorite(mod.id)}
          >
            {isFav ? '★' : '☆'}
          </button>
          <button
            type="button"
            class={`${styles.iconAction} ${styles.starBtn}`}
            aria-label={inProfile ? `Remove ${mod.name} from profile` : `Add ${mod.name} to profile`}
            title={inProfile ? 'In active profile (click to remove)' : 'Add to active profile'}
            aria-pressed={inProfile}
            onclick={() => onToggleMod(mod)}
          >
            {#if inProfile}
              <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path d="M3.5 8.5 6.5 11.5 12.5 4.5" />
              </svg>
            {:else}
              <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                <path d="M8 2.5v7.5m0 0-2.75-2.75M8 10l2.75-2.75M3 12.5h10" />
              </svg>
            {/if}
          </button>
        </div>
      </article>
    {/each}
  </div>
{:else}
  <div class={styles.gridBody}>
    {#each filteredMods as mod (mod.id)}
      {@const inProfile = activeModIds.has(mod.id)}
      {@const isFav = favorites.has(mod.id)}
      <article class={styles.gridCard}>
        <ModThumb
          id={mod.id}
          category={mod.category}
          hero={mod.hero}
          blurred={Boolean(mod.nsfw && blurNsfw)}
        />
        <div class={styles.gridCardBody}>
          <div class={styles.titleLine}>
            <span class={styles.modTitle}>{mod.name}</span>
            {#if mod.nsfw}
              <span class={styles.nsfwTag}>NSFW</span>
            {/if}
          </div>
          <div class={styles.metaLine}>
            <span>By {mod.author}</span>
            <span class={styles.chipTag}>{mod.category}</span>
          </div>
          <div class={styles.gridCardFoot}>
            <span>↓ {formatCompact(mod.downloads)} · ♡ {formatCompact(mod.likes)}</span>
            <div class={styles.cardActions}>
              <button
                type="button"
                class={`${styles.iconAction} ${styles.starBtn}`}
                aria-label={isFav ? `Unfavorite ${mod.name}` : `Favorite ${mod.name}`}
                aria-pressed={isFav}
                onclick={() => toggleFavorite(mod.id)}
              >
                {isFav ? '★' : '☆'}
              </button>
              <button
                type="button"
                class={`${styles.iconAction} ${styles.starBtn}`}
                aria-label={inProfile ? `Remove ${mod.name} from profile` : `Add ${mod.name} to profile`}
                title={inProfile ? 'In active profile (click to remove)' : 'Add to active profile'}
                aria-pressed={inProfile}
                onclick={() => onToggleMod(mod)}
              >
                {#if inProfile}
                  <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                    <path d="M3.5 8.5 6.5 11.5 12.5 4.5" />
                  </svg>
                {:else}
                  <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                    <path d="M8 2.5v7.5m0 0-2.75-2.75M8 10l2.75-2.75M3 12.5h10" />
                  </svg>
                {/if}
              </button>
            </div>
          </div>
        </div>
      </article>
    {/each}
  </div>
{/if}
