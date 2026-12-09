<script lang="ts">
  import { onMount } from 'svelte';
  import { Field, FieldDescription, FieldLabel } from '@ui-sdk/svelte/field';
  import { Input, InputClear, InputGroup } from '@ui-sdk/svelte/input';
  import { Radio, RadioGroup, RadioIndicator } from '@ui-sdk/svelte/radio';
  import {
    SegmentedControl,
    SegmentedControlIndicator,
    SegmentedControlItem,
  } from '@ui-sdk/svelte/segmented-control';
  import { Switch, SwitchThumb } from '@ui-sdk/svelte/switch';
  import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/svelte/tabs';
  import {
    CONFLICT_OPTIONS,
    REPAIR_DIFFS,
    SHARD_SLOTS,
    WORKBENCH_MODS,
  } from '../data/landing';
  import {
    applyThemeId,
    readStoredTheme,
    THEME_OPTIONS,
    THEME_SYNC_EVENT,
    type ThemeId,
  } from '../lib/theme';
  import styles from './ShivWorkbench.module.css';

  let activeTab = $state('catalog');
  let searchQuery = $state('');
  let category = $state<'All' | 'Skins' | 'HUD' | 'Audio' | 'Crosshair'>('All');
  let selectedTheme = $state<ThemeId>('brass-noir');
  let syncPageTheme = $state(true);
  let conflictWinner = $state<string>('complock-hud');
  let autoFixOnLaunch = $state(true);
  let vanillaMode = $state(false);

  const filteredMods = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    return WORKBENCH_MODS.filter((mod) => {
      if (category !== 'All' && mod.category !== category) {
        return false;
      }
      if (!q) {
        return true;
      }
      return (
        mod.name.toLowerCase().includes(q) ||
        mod.hero.toLowerCase().includes(q) ||
        mod.source.toLowerCase().includes(q) ||
        mod.shard.toLowerCase().includes(q)
      );
    });
  });

  const activeThemeMeta = $derived(
    THEME_OPTIONS.find((item) => item.id === selectedTheme) ?? THEME_OPTIONS[0],
  );

  const selectedConflict = $derived(
    CONFLICT_OPTIONS.find((item) => item.id === conflictWinner) ?? CONFLICT_OPTIONS[0],
  );

  const gameInfoPaths = $derived.by(() => {
    if (vanillaMode) {
      return [
        'Game citadel',
        'Mod citadel/addons_disabled (Vanilla mode active)',
      ];
    }
    const base = ['Game citadel/addons', 'Game citadel/addons2'];
    if (autoFixOnLaunch) {
      base.push('Pre-launch repair scan: enabled');
    }
    return base;
  });

  onMount(() => {
    selectedTheme = readStoredTheme();

    const onSync = (event: Event) => {
      const detail = (event as CustomEvent<{ theme?: ThemeId }>).detail;
      if (detail?.theme && detail.theme !== selectedTheme) {
        selectedTheme = detail.theme;
      }
    };

    window.addEventListener(THEME_SYNC_EVENT, onSync);
    return () => window.removeEventListener(THEME_SYNC_EVENT, onSync);
  });

  function handleThemeChange(next: string | null) {
    const match = THEME_OPTIONS.find((item) => item.id === next);
    if (!match) {
      return;
    }
    selectedTheme = match.id;
    if (syncPageTheme) {
      applyThemeId(match.id);
    }
  }

  function handleSyncToggle(checked: boolean) {
    syncPageTheme = checked;
    if (checked) {
      applyThemeId(selectedTheme);
    }
  }
</script>

<div class={styles.workbench}>
  <span class={`${styles.corner} ${styles.cornerTl}`} aria-hidden="true"></span>
  <span class={`${styles.corner} ${styles.cornerTr}`} aria-hidden="true"></span>
  <span class={`${styles.corner} ${styles.cornerBl}`} aria-hidden="true"></span>
  <span class={`${styles.corner} ${styles.cornerBr}`} aria-hidden="true"></span>

  <Tabs class={styles.tabsRoot} bind:value={activeTab}>
    <div class={styles.topBar}>
      <TabsList class={styles.tabsList} aria-label="Shiv workbench views">
        <TabsTab class={styles.tab} value="catalog">Catalog search</TabsTab>
        <TabsTab class={styles.tab} value="shards">Overflow and conflicts</TabsTab>
        <TabsTab class={styles.tab} value="repair">Patch repair</TabsTab>
      </TabsList>

      <div class={styles.themeControls}>
        <SegmentedControl
          class={styles.themePicker}
          aria-label="App theme preset"
          value={selectedTheme}
          onValueChange={handleThemeChange}
        >
          <SegmentedControlIndicator class={styles.segmentIndicator} />
          {#each THEME_OPTIONS as opt (opt.id)}
            <SegmentedControlItem class={styles.segmentItem} value={opt.id}>
              {opt.label}
            </SegmentedControlItem>
          {/each}
        </SegmentedControl>

        <Field class={styles.syncField}>
          <FieldLabel class={styles.syncLabel}>Sync page theme</FieldLabel>
          <Switch
            class={styles.switchRoot}
            checked={syncPageTheme}
            onCheckedChange={handleSyncToggle}
          >
            <SwitchThumb class={styles.switchThumb} />
          </Switch>
        </Field>
      </div>
    </div>

    <TabsPanel class={styles.panel} value="catalog">
      <div class={styles.catalogControls}>
        <Field class={styles.searchField}>
          <FieldLabel class={styles.fieldLabel}>Search catalog</FieldLabel>
          <InputGroup class={styles.inputGroup}>
            <Input
              class={styles.input}
              type="search"
              placeholder="Filter by mod, hero, source, or shard..."
              value={searchQuery}
              onValueChange={(next) => {
                searchQuery = next;
              }}
            />
            {#if searchQuery.length > 0}
              <InputClear class={styles.clearBtn} aria-label="Clear catalog search">
                Clear
              </InputClear>
            {/if}
          </InputGroup>
        </Field>

        <SegmentedControl
          class={styles.categoryPicker}
          aria-label="Mod category"
          value={category}
          onValueChange={(next) => {
            if (
              next === 'All' ||
              next === 'Skins' ||
              next === 'HUD' ||
              next === 'Audio' ||
              next === 'Crosshair'
            ) {
              category = next;
            }
          }}
        >
          <SegmentedControlIndicator class={styles.segmentIndicator} />
          <SegmentedControlItem class={styles.segmentItem} value="All">All</SegmentedControlItem>
          <SegmentedControlItem class={styles.segmentItem} value="Skins">Skins</SegmentedControlItem>
          <SegmentedControlItem class={styles.segmentItem} value="HUD">HUD</SegmentedControlItem>
          <SegmentedControlItem class={styles.segmentItem} value="Audio">Audio</SegmentedControlItem>
          <SegmentedControlItem class={styles.segmentItem} value="Crosshair">
            Crosshair
          </SegmentedControlItem>
        </SegmentedControl>
      </div>

      <div class={styles.ledgerMeta}>
        <span>
          Showing {filteredMods.length} of {WORKBENCH_MODS.length} sample entries (10,000+ indexed in app)
        </span>
        <span>Active palette: {activeThemeMeta.label}</span>
      </div>

      {#if filteredMods.length === 0}
        <div class={styles.emptyState}>
          No mods match "{searchQuery}". Clear the query or switch category back to All.
        </div>
      {:else}
        <div class={styles.tableScroll}>
          <table class={styles.ledgerTable}>
            <thead>
              <tr>
                <th>Mod</th>
                <th>Hero</th>
                <th>Category</th>
                <th>Source</th>
                <th>Pak slot</th>
                <th>Size</th>
              </tr>
            </thead>
            <tbody>
              {#each filteredMods as mod (mod.id)}
                <tr>
                  <td class={styles.primaryCell}>{mod.name}</td>
                  <td>{mod.hero}</td>
                  <td>{mod.category}</td>
                  <td>{mod.source}</td>
                  <td class={styles.monoCell}>{mod.shard}/{mod.pak}</td>
                  <td class={styles.numCell}>{mod.sizeMb}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </TabsPanel>

    <TabsPanel class={styles.panel} value="shards">
      <div class={styles.splitGrid}>
        <div class={styles.splitColumn}>
          <h3 class={styles.columnHeading}>990-pak overflow shards</h3>
          <p class={styles.columnCopy}>
            Source 2 stops reading numbered pak files at pak99 per directory. Once addons fills up, Shiv allocates pak numbers inside sibling shards automatically.
          </p>
          <div class={styles.shardList}>
            {#each SHARD_SLOTS as shard (shard.folder)}
              <div class={styles.shardRow}>
                <div class={styles.shardRowTop}>
                  <span class={styles.monoCell}>{shard.folder}</span>
                  <span>{shard.range}</span>
                  <span class={styles.shardStatus}>{shard.status} ({shard.count}/{shard.max})</span>
                </div>
                <div class={styles.shardBarTrack}>
                  <div
                    class={styles.shardBarFill}
                    style={`width: ${Math.max(4, Math.round((shard.count / shard.max) * 100))}%`}
                  ></div>
                </div>
              </div>
            {/each}
          </div>
        </div>

        <div class={styles.splitColumn}>
          <Field class={styles.radioField}>
            <FieldLabel class={styles.columnHeading}>
              Priority winner for minimap texture
            </FieldLabel>
            <p class={styles.columnCopy}>
              Two enabled packages modify materials/hud/minimap.vtex_c. Select which pak keeps load-order priority before Steam launches Deadlock.
            </p>
            <RadioGroup
              class={styles.radioGroup}
              value={conflictWinner}
              onValueChange={(next) => {
                if (next) {
                  conflictWinner = next;
                }
              }}
            >
              {#each CONFLICT_OPTIONS as opt (opt.id)}
                <Field class={styles.radioRow}>
                  <Radio class={styles.radioControl} value={opt.id}>
                    <RadioIndicator class={styles.radioIndicator} />
                  </Radio>
                  <div class={styles.radioText}>
                    <FieldLabel class={styles.radioTitle}>{opt.modName}</FieldLabel>
                    <FieldDescription class={styles.radioSub}>{opt.pak}</FieldDescription>
                  </div>
                </Field>
              {/each}
            </RadioGroup>
          </Field>
          <p class={styles.resolutionSummary}>
            Active decision: {selectedConflict.summary}
          </p>
        </div>
      </div>
    </TabsPanel>

    <TabsPanel class={styles.panel} value="repair">
      <div class={styles.splitGrid}>
        <div class={styles.splitColumn}>
          <h3 class={styles.columnHeading}>Post-patch repair preview</h3>
          <p class={styles.columnCopy}>
            Every repair scan inspects VPK headers before touching disk, saves restorable backups, and shows exact changes upfront.
          </p>
          <div class={styles.diffList}>
            {#each REPAIR_DIFFS as diff (diff.file)}
              <div class={styles.diffRow}>
                <div class={styles.monoCell}>{diff.file}</div>
                <div class={styles.diffIssue}>{diff.issue}</div>
                <div class={styles.diffAction}>{diff.action}</div>
              </div>
            {/each}
          </div>
        </div>

        <div class={styles.splitColumn}>
          <h3 class={styles.columnHeading}>Launch safeguards</h3>
          <div class={styles.switchList}>
            <Field class={styles.switchRow}>
              <div class={styles.switchCopy}>
                <FieldLabel class={styles.switchLabel}>Auto-fix on launch</FieldLabel>
                <span class={styles.switchHint}>
                  Run deterministic repair checks right before Steam starts Deadlock.
                </span>
              </div>
              <Switch
                class={styles.switchRoot}
                checked={autoFixOnLaunch}
                onCheckedChange={(next) => {
                  autoFixOnLaunch = next;
                }}
              >
                <SwitchThumb class={styles.switchThumb} />
              </Switch>
            </Field>

            <Field class={styles.switchRow}>
              <div class={styles.switchCopy}>
                <FieldLabel class={styles.switchLabel}>Vanilla mode</FieldLabel>
                <span class={styles.switchHint}>
                  Temporarily launch Deadlock unmodded while keeping all profiles intact.
                </span>
              </div>
              <Switch
                class={styles.switchRoot}
                checked={vanillaMode}
                onCheckedChange={(next) => {
                  vanillaMode = next;
                }}
              >
                <SwitchThumb class={styles.switchThumb} />
              </Switch>
            </Field>
          </div>

          <div class={styles.manifestBox}>
            <div class={styles.manifestTitle}>Effective gameinfo.gi SearchPaths</div>
            {#each gameInfoPaths as line (line)}
              <div class={styles.monoCell}>{line}</div>
            {/each}
          </div>
        </div>
      </div>
    </TabsPanel>
  </Tabs>
</div>
