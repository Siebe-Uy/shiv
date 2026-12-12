<script lang="ts">
  import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/svelte/tabs';
  import {
    INITIAL_DEMO_PROFILES,
    type DemoCatalogMod,
    type DemoProfile,
  } from '../data/demoCatalog';
  import CatalogDemo from './CatalogDemo.svelte';
  import CrosshairDemo from './CrosshairDemo.svelte';
  import ProfilesDemo from './ProfilesDemo.svelte';
  import ThemePickerDemo from './ThemePickerDemo.svelte';
  import styles from './InteractiveStudio.module.css';

  type StudioTab = 'catalog' | 'profiles' | 'crosshair' | 'themes';

  let nextProfileSeq = 1;
  let activeTab = $state<StudioTab>('catalog');

  let profiles = $state<DemoProfile[]>(
    INITIAL_DEMO_PROFILES.map((p) => ({
      ...p,
      mods: p.mods.map((m) => ({ ...m })),
    })),
  );
  let activeProfileId = $state<string>(INITIAL_DEMO_PROFILES[0].id);

  const activeProfile = $derived(
    profiles.find((p) => p.id === activeProfileId) ?? profiles[0],
  );
  const activeModIds = $derived(new Set(activeProfile.mods.map((m) => m.id)));
  const enabledCount = $derived(activeProfile.mods.filter((m) => m.enabled).length);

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
            source: mod.author === 'CompLock' ? 'complock' : 'gamebanana',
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

  function createProfile(name: string) {
    const id = `custom-${nextProfileSeq++}`;
    profiles = [
      ...profiles,
      {
        id,
        name,
        description: 'Custom profile created in browser preview.',
        mods: [],
      },
    ];
    activeProfileId = id;
  }

  function importProfile(decoded: DemoProfile) {
    profiles = [...profiles, decoded];
    activeProfileId = decoded.id;
  }
</script>

<Tabs class={styles.window} bind:value={activeTab}>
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

      <TabsList class={styles.navList} aria-label="Interactive Shiv tools">
        <TabsTab class={styles.navItem} value="catalog">
          <span class={styles.navItemLeft}>
            <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
              <rect x="2" y="2" width="5" height="5" rx="1" />
              <rect x="9" y="2" width="5" height="5" rx="1" />
              <rect x="2" y="9" width="5" height="5" rx="1" />
              <rect x="9" y="9" width="5" height="5" rx="1" />
            </svg>
            <span>Browse</span>
          </span>
        </TabsTab>

        <TabsTab class={styles.navItem} value="profiles">
          <span class={styles.navItemLeft}>
            <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
              <path d="M2.5 5.5 8 2.5l5.5 3L8 8.5 2.5 5.5Z" />
              <path d="M2.5 8.5 8 11.5l5.5-3" />
              <path d="M2.5 11.5 8 14.5l5.5-3" />
            </svg>
            <span>Profiles</span>
          </span>
          <span class={styles.navBadge}>{enabledCount}</span>
        </TabsTab>

        <TabsTab class={styles.navItem} value="crosshair">
          <span class={styles.navItemLeft}>
            <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
              <circle cx="8" cy="8" r="4.5" />
              <path d="M8 1.5v2.5M8 12v2.5M1.5 8H4M12 8h2.5" />
            </svg>
            <span>Crosshair Studio</span>
          </span>
        </TabsTab>

        <TabsTab class={styles.navItem} value="themes">
          <span class={styles.navItemLeft}>
            <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
              <circle cx="8" cy="8" r="5.5" />
              <path d="M8 2.5v11" />
            </svg>
            <span>Themes</span>
          </span>
        </TabsTab>
      </TabsList>
    </div>

    <div class={styles.sidebarFoot}>
      <a class={styles.launchBtn} href="#download" title="Download desktop Shiv to launch Deadlock">
        Download Shiv
      </a>
    </div>
  </aside>

  <div class={styles.main}>
    <TabsPanel class={styles.panelPane} value="catalog" keepMounted>
      <CatalogDemo {activeModIds} onToggleMod={toggleCatalogMod} />
    </TabsPanel>

    <TabsPanel class={styles.panelPane} value="profiles">
      <ProfilesDemo
        {profiles}
        {activeProfile}
        onSelectProfile={(id) => (activeProfileId = id)}
        onCreateProfile={createProfile}
        onImportProfile={importProfile}
        onToggleModEnabled={toggleModEnabled}
        onMoveMod={moveMod}
        onRemoveMod={removeMod}
        onBrowseMods={() => (activeTab = 'catalog')}
      />
    </TabsPanel>

    <TabsPanel class={styles.panelPane} value="crosshair" keepMounted>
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
    </TabsPanel>

    <TabsPanel class={styles.panelPane} value="themes">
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
    </TabsPanel>
  </div>
</Tabs>
