<script lang="ts">
  import {
    DEMO_CATALOG_MODS,
    INITIAL_DEMO_PROFILES,
    type DemoCatalogMod,
    type DemoProfile,
  } from '../data/demoCatalog';
  import { decodeMp1ShareCode, encodeMp1ShareCode } from '../lib/modprofile';
  import CrosshairDemo from './CrosshairDemo.svelte';
  import ModThumb from './ModThumb.svelte';
  import ThemePickerDemo from './ThemePickerDemo.svelte';
  import styles from './InteractiveStudio.module.css';

  type StudioTab = 'catalog' | 'profiles' | 'crosshair' | 'themes';
  type CategoryFilter = 'All' | DemoCatalogMod['category'];
  type SortMode = 'downloads' | 'likes' | 'updated';
  type ViewMode = 'list' | 'grid';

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

  let activeTab = $state<StudioTab>('catalog');

  // Browse state
  let query = $state('');
  let category = $state<CategoryFilter>('All');
  let heroFilter = $state<string>('All Heroes');
  let sortBy = $state<SortMode>('downloads');
  let viewMode = $state<ViewMode>('list');
  let blurNsfw = $state(true);
  let favorites = $state<Set<string>>(new Set(['complock-hud-plus']));

  // Profiles state
  let profiles = $state<DemoProfile[]>(
    INITIAL_DEMO_PROFILES.map((p) => ({
      ...p,
      mods: p.mods.map((m) => ({ ...m })),
    })),
  );
  let activeProfileId = $state<string>(INITIAL_DEMO_PROFILES[0].id);
  let newProfileName = $state('');
  let shareCode = $state('');
  let copiedShare = $state(false);
  let copyTimer: ReturnType<typeof setTimeout> | undefined;
  let importInput = $state('');
  let importStatus = $state<{ kind: 'ok' | 'err'; text: string } | null>(null);

  const activeProfile = $derived(
    profiles.find((p) => p.id === activeProfileId) ?? profiles[0],
  );

  const activeModIds = $derived(new Set(activeProfile.mods.map((m) => m.id)));

  const enabledCount = $derived(
    activeProfile.mods.filter((m) => m.enabled).length,
  );

  const filteredMods = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const list = DEMO_CATALOG_MODS.filter((mod) => {
      if (category !== 'All' && mod.category !== category) return false;
      if (heroFilter !== 'All Heroes' && mod.hero !== heroFilter) return false;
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

  $effect(() => {
    let cancelled = false;
    const snapshot: DemoProfile = {
      ...activeProfile,
      mods: activeProfile.mods.map((m) => ({ ...m })),
    };
    encodeMp1ShareCode(snapshot)
      .then((code) => {
        if (!cancelled) shareCode = code;
      })
      .catch(() => {
        if (!cancelled) shareCode = '';
      });
    return () => {
      cancelled = true;
    };
  });

  function formatCompact(n: number): string {
    if (n >= 1000) return `${(n / 1000).toFixed(1).replace(/\.0$/, '')}k`;
    return String(n);
  }

  function pakSlot(idx: number): string {
    return `pak${String(idx + 1).padStart(2, '0')}`;
  }

  function toggleFavorite(id: string) {
    const next = new Set(favorites);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    favorites = next;
  }

  function mutateActiveProfile(fn: (profile: DemoProfile) => DemoProfile) {
    profiles = profiles.map((p) => (p.id === activeProfile.id ? fn(p) : p));
  }

  function toggleCatalogMod(mod: DemoCatalogMod) {
    mutateActiveProfile((p) => {
      const exists = p.mods.some((m) => m.id === mod.id);
      if (exists) {
        return { ...p, mods: p.mods.filter((m) => m.id !== mod.id) };
      }
      return {
        ...p,
        mods: [
          ...p.mods,
          {
            id: mod.id,
            submissionId: mod.submissionId,
            fileId: mod.fileId,
            name: mod.name,
            author: mod.author,
            category: mod.category,
            enabled: true,
          },
        ],
      };
    });
  }

  function toggleModEnabled(modId: string) {
    mutateActiveProfile((p) => ({
      ...p,
      mods: p.mods.map((m) => (m.id === modId ? { ...m, enabled: !m.enabled } : m)),
    }));
  }

  function moveMod(index: number, delta: -1 | 1) {
    mutateActiveProfile((p) => {
      const target = index + delta;
      if (target < 0 || target >= p.mods.length) return p;
      const next = [...p.mods];
      const [item] = next.splice(index, 1);
      next.splice(target, 0, item);
      return { ...p, mods: next };
    });
  }

  function removeMod(modId: string) {
    mutateActiveProfile((p) => ({
      ...p,
      mods: p.mods.filter((m) => m.id !== modId),
    }));
  }

  function createProfile(event: Event) {
    event.preventDefault();
    const trimmed = newProfileName.trim();
    if (!trimmed) return;
    const id = `custom-${Date.now()}`;
    profiles = [
      ...profiles,
      {
        id,
        name: trimmed,
        description: 'Custom profile created in browser preview.',
        mods: [],
      },
    ];
    activeProfileId = id;
    newProfileName = '';
  }

  async function copyShareCode() {
    if (!shareCode) return;
    try {
      await navigator.clipboard.writeText(shareCode);
      copiedShare = true;
      clearTimeout(copyTimer);
      copyTimer = setTimeout(() => {
        copiedShare = false;
      }, 1800);
    } catch {
      copiedShare = false;
    }
  }

  async function importShareCode(event: Event) {
    event.preventDefault();
    importStatus = null;
    try {
      const decoded = await decodeMp1ShareCode(importInput);
      profiles = [...profiles, decoded];
      activeProfileId = decoded.id;
      importInput = '';
      importStatus = {
        kind: 'ok',
        text: `Imported "${decoded.name}" (${decoded.mods.length} mods).`,
      };
    } catch (err) {
      importStatus = {
        kind: 'err',
        text: err instanceof Error ? err.message : 'Invalid mp1: share code.',
      };
    }
  }
</script>

<div class={styles.window}>
  <aside class={styles.sidebar} aria-label="Shiv preview navigation">
    <div class={styles.sidebarTop}>
      <div class={styles.brandRow}>
        <span class={styles.brandLeft}>
          <svg viewBox="0 0 120 120" width="20" height="20" aria-hidden="true">
            <g transform="rotate(40 60 60)">
              <polygon points="58,4 70,40 67,64 51,64 50,30" fill="currentColor"></polygon>
              <polygon points="58,4 59,64 51,64 50,30" fill="var(--text-muted)"></polygon>
              <rect x="50" y="69" width="20" height="46" rx="3" fill="var(--accent)"></rect>
            </g>
          </svg>
          <span class={styles.brandWord}>SHIV</span>
        </span>
        <span class={styles.previewPill}>Web</span>
      </div>

      <label class={styles.sidebarProfile}>
        <span class={styles.sidebarProfileLabel}>Profile</span>
        <select
          class={styles.sidebarProfileSelect}
          aria-label="Active profile"
          bind:value={activeProfileId}
        >
          {#each profiles as profile (profile.id)}
            <option value={profile.id}>
              {profile.name} ({profile.mods.filter((m) => m.enabled).length})
            </option>
          {/each}
        </select>
      </label>

      <div class={styles.navList} role="tablist" aria-label="Interactive Shiv tools">
        <button
          type="button"
          role="tab"
          class={styles.navItem}
          aria-selected={activeTab === 'catalog'}
          onclick={() => (activeTab = 'catalog')}
        >
          <span class={styles.navItemLeft}>
            <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
              <rect x="2" y="2" width="5" height="5" rx="1" />
              <rect x="9" y="2" width="5" height="5" rx="1" />
              <rect x="2" y="9" width="5" height="5" rx="1" />
              <rect x="9" y="9" width="5" height="5" rx="1" />
            </svg>
            <span>Browse</span>
          </span>
        </button>

        <button
          type="button"
          role="tab"
          class={styles.navItem}
          aria-selected={activeTab === 'profiles'}
          onclick={() => (activeTab = 'profiles')}
        >
          <span class={styles.navItemLeft}>
            <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
              <path d="M2.5 5.5 8 2.5l5.5 3L8 8.5 2.5 5.5Z" />
              <path d="M2.5 8.5 8 11.5l5.5-3" />
              <path d="M2.5 11.5 8 14.5l5.5-3" />
            </svg>
            <span>Profiles</span>
          </span>
          <span class={styles.navBadge}>{enabledCount}</span>
        </button>

        <button
          type="button"
          role="tab"
          class={styles.navItem}
          aria-selected={activeTab === 'crosshair'}
          onclick={() => (activeTab = 'crosshair')}
        >
          <span class={styles.navItemLeft}>
            <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
              <circle cx="8" cy="8" r="4.5" />
              <path d="M8 1.5v2.5M8 12v2.5M1.5 8H4M12 8h2.5" />
            </svg>
            <span>Crosshair Studio</span>
          </span>
        </button>

        <button
          type="button"
          role="tab"
          class={styles.navItem}
          aria-selected={activeTab === 'themes'}
          onclick={() => (activeTab = 'themes')}
        >
          <span class={styles.navItemLeft}>
            <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
              <circle cx="8" cy="8" r="5.5" />
              <path d="M8 2.5v11" />
            </svg>
            <span>Themes</span>
          </span>
        </button>
      </div>
    </div>

    <div class={styles.sidebarFoot}>
      <a class={styles.launchBtn} href="#download" title="Download desktop Shiv to launch Deadlock">
        Download Shiv
      </a>
    </div>
  </aside>

  <div class={styles.main}>
    {#if activeTab === 'catalog'}
      <div role="tabpanel" aria-label="Mod Catalog preview">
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
            No sample mods match "{query}". Try clearing your search or hero filter.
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
                    onclick={() => toggleCatalogMod(mod)}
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
                    <button
                      type="button"
                      class={`${styles.iconAction} ${styles.starBtn}`}
                      aria-label={inProfile ? `Remove ${mod.name} from profile` : `Add ${mod.name} to profile`}
                      title={inProfile ? 'In active profile (click to remove)' : 'Add to active profile'}
                      aria-pressed={inProfile}
                      onclick={() => toggleCatalogMod(mod)}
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
              </article>
            {/each}
          </div>
        {/if}
      </div>
    {:else if activeTab === 'profiles'}
      <div class={styles.main} role="tabpanel" aria-label="Mod Profiles preview">
        <div class={styles.viewHeader}>
          <div>
            <div class={styles.viewTitleRow}>
              <h3 class={styles.viewTitle}>{activeProfile.name}</h3>
              <span class={styles.countPill}>
                {enabledCount} of {activeProfile.mods.length} enabled
              </span>
            </div>
            <p class={styles.viewSub}>{activeProfile.description}</p>
          </div>
          <button type="button" class={styles.iconAction} onclick={() => (activeTab = 'catalog')}>
            + Browse Mods
          </button>
        </div>

        <div class={styles.profileBar}>
          <div class={styles.profilePills} role="group" aria-label="Saved profiles">
            {#each profiles as profile (profile.id)}
              <button
                type="button"
                class={styles.profilePill}
                aria-pressed={profile.id === activeProfile.id}
                onclick={() => (activeProfileId = profile.id)}
              >
                {profile.name} ({profile.mods.filter((m) => m.enabled).length})
              </button>
            {/each}
          </div>

          <form class={styles.newProfileForm} onsubmit={createProfile}>
            <input
              class={styles.newProfileInput}
              type="text"
              aria-label="New profile name"
              placeholder="New profile..."
              bind:value={newProfileName}
            />
            <button type="submit" class={styles.smallBtn}>+ New</button>
          </form>
        </div>

        {#if activeProfile.mods.length === 0}
          <div class={styles.emptyState}>
            No mods in this profile yet. Add mods from <strong>Browse</strong> or paste an
            <code>mp1:</code> share code below.
          </div>
        {:else}
          <div class={styles.listBody} role="list" aria-label="Profile load order" style="padding-top: 0.75rem;">
            {#each activeProfile.mods as mod, idx (mod.id)}
              <div
                class={styles.modRow}
                role="listitem"
                data-disabled={mod.enabled ? 'false' : 'true'}
              >
                <div class={styles.modRowLeft}>
                  <button
                    type="button"
                    role="switch"
                    class={styles.toggleSwitch}
                    aria-label={`Toggle ${mod.name}`}
                    aria-checked={mod.enabled}
                    onclick={() => toggleModEnabled(mod.id)}
                  ></button>

                  <div class={styles.orderThumb}>
                    <ModThumb id={mod.id} category={mod.category} />
                  </div>

                  <div class={styles.rowInfo}>
                    <div class={styles.titleLine}>
                      <span class={styles.modTitle}>{mod.name}</span>
                      <span class={styles.sourceTag}>
                        {mod.author === 'CompLock' ? 'CompLock' : 'GameBanana'}
                      </span>
                      <span class={styles.pakBadge}>{pakSlot(idx)}</span>
                    </div>
                    <div class={styles.metaLine}>
                      <span>By {mod.author}</span>
                      <span class={styles.chipTag}>{mod.category}</span>
                    </div>
                  </div>
                </div>

                <div class={styles.modRowRight}>
                  <button
                    type="button"
                    class={styles.smallBtn}
                    aria-label={`Move ${mod.name} up`}
                    disabled={idx === 0}
                    onclick={() => moveMod(idx, -1)}
                  >
                    ↑
                  </button>
                  <button
                    type="button"
                    class={styles.smallBtn}
                    aria-label={`Move ${mod.name} down`}
                    disabled={idx === activeProfile.mods.length - 1}
                    onclick={() => moveMod(idx, 1)}
                  >
                    ↓
                  </button>
                  <button
                    type="button"
                    class={styles.smallBtn}
                    aria-label={`Remove ${mod.name}`}
                    onclick={() => removeMod(mod.id)}
                  >
                    ×
                  </button>
                </div>
              </div>
            {/each}
          </div>
        {/if}

        <div class={styles.shareBox}>
          <div class={styles.shareRow}>
            <code class={styles.shareCode} title={shareCode}>
              {shareCode || 'Generating mp1: share code...'}
            </code>
            <button
              type="button"
              class={styles.primaryBtn}
              disabled={!shareCode}
              onclick={copyShareCode}
            >
              {copiedShare ? 'Copied mp1: code' : 'Copy mp1: share code'}
            </button>
          </div>

          <form class={styles.shareRow} onsubmit={importShareCode}>
            <input
              class={styles.searchInput}
              type="text"
              aria-label="Import mp1 share code"
              placeholder="Paste any Shiv mp1:... share code to inspect or edit"
              bind:value={importInput}
            />
            <button type="submit" class={styles.smallBtn}>Import</button>
          </form>

          {#if importStatus}
            <div class={importStatus.kind === 'err' ? styles.importError : styles.importOk}>
              {importStatus.text}
            </div>
          {/if}
        </div>
      </div>
    {:else if activeTab === 'crosshair'}
      <div role="tabpanel" aria-label="Crosshair Studio preview">
        <div class={styles.viewHeader}>
          <div>
            <h3 class={styles.viewTitle}>Crosshair Studio</h3>
            <p class={styles.viewSub}>
              Panorama-exact reticle preview with 1x–6x zoom and one-click Deadlock F7 console export.
            </p>
          </div>
        </div>
        <div class={styles.embeddedPane}>
          <CrosshairDemo />
        </div>
      </div>
    {:else}
      <div role="tabpanel" aria-label="Themes preview">
        <div class={styles.viewHeader}>
          <div>
            <h3 class={styles.viewTitle}>Settings & Themes</h3>
            <p class={styles.viewSub}>
              Hover any built-in Shiv palette to preview it live across this window and the entire page.
            </p>
          </div>
        </div>
        <div class={styles.embeddedPane}>
          <ThemePickerDemo />
        </div>
      </div>
    {/if}
  </div>
</div>
