<script lang="ts">
  import { onDestroy } from 'svelte';
  import type { DemoProfile } from '../data/demoCatalog';
  import { decodeMp1ShareCode, encodeMp1ShareCode } from '../lib/modprofile';
  import ModThumb from './ModThumb.svelte';
  import styles from './InteractiveStudio.module.css';

  interface Props {
    profiles: DemoProfile[];
    activeProfile: DemoProfile;
    onSelectProfile: (id: string) => void;
    onCreateProfile: (name: string) => void;
    onImportProfile: (profile: DemoProfile) => void;
    onToggleModEnabled: (modId: string) => void;
    onMoveMod: (index: number, delta: -1 | 1) => void;
    onRemoveMod: (modId: string) => void;
    onBrowseMods: () => void;
  }

  let {
    profiles,
    activeProfile,
    onSelectProfile,
    onCreateProfile,
    onImportProfile,
    onToggleModEnabled,
    onMoveMod,
    onRemoveMod,
    onBrowseMods,
  }: Props = $props();

  let newProfileName = $state('');
  let shareCode = $state('');
  let copyState = $state<'idle' | 'copied' | 'failed'>('idle');
  let copyTimer: ReturnType<typeof setTimeout> | undefined;
  let importInput = $state('');
  let importStatus = $state<{ kind: 'ok' | 'err'; text: string } | null>(null);

  onDestroy(() => {
    clearTimeout(copyTimer);
  });

  const enabledCount = $derived(activeProfile.mods.filter((m) => m.enabled).length);

  // Assign pak01, pak02, ... strictly to enabled mods in load order.
  const pakSlots = $derived.by(() => {
    const slots = new Map<string, string>();
    let n = 1;
    for (const mod of activeProfile.mods) {
      if (mod.enabled) {
        slots.set(mod.id, `pak${String(n).padStart(2, '0')}`);
        n++;
      }
    }
    return slots;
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

  function handleCreate(event: Event) {
    event.preventDefault();
    const trimmed = newProfileName.trim();
    if (!trimmed) return;
    onCreateProfile(trimmed);
    newProfileName = '';
  }

  async function copyShareCode() {
    if (!shareCode) return;
    try {
      await navigator.clipboard.writeText(shareCode);
      copyState = 'copied';
    } catch {
      copyState = 'failed';
    }
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copyState = 'idle';
    }, 1800);
  }

  async function importShareCode(event: Event) {
    event.preventDefault();
    importStatus = null;
    try {
      const decoded = await decodeMp1ShareCode(importInput);
      onImportProfile(decoded);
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
  <button type="button" class={styles.iconAction} onclick={onBrowseMods}>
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
        onclick={() => onSelectProfile(profile.id)}
      >
        {profile.name} ({profile.mods.filter((m) => m.enabled).length})
      </button>
    {/each}
  </div>

  <form class={styles.newProfileForm} onsubmit={handleCreate}>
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
      {@const slot = pakSlots.get(mod.id)}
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
            onclick={() => onToggleModEnabled(mod.id)}
          ></button>

          <div class={styles.orderThumb}>
            <ModThumb id={mod.id} category={mod.category} />
          </div>

          <div class={styles.rowInfo}>
            <div class={styles.titleLine}>
              <span class={styles.modTitle}>{mod.name}</span>
              <span class={styles.sourceTag}>
                {mod.source === 'complock' ? 'CompLock' : mod.source === 'gamebanana' ? 'GameBanana' : mod.source}
              </span>
              {#if slot}
                <span class={styles.pakBadge}>{slot}</span>
              {:else}
                <span class={styles.chipTag}>Disabled</span>
              {/if}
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
            onclick={() => onMoveMod(idx, -1)}
          >
            ↑
          </button>
          <button
            type="button"
            class={styles.smallBtn}
            aria-label={`Move ${mod.name} down`}
            disabled={idx === activeProfile.mods.length - 1}
            onclick={() => onMoveMod(idx, 1)}
          >
            ↓
          </button>
          <button
            type="button"
            class={styles.smallBtn}
            aria-label={`Remove ${mod.name}`}
            onclick={() => onRemoveMod(mod.id)}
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
      {copyState === 'copied'
        ? 'Copied mp1: code'
        : copyState === 'failed'
          ? 'Copy unavailable'
          : 'Copy mp1: share code'}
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

  <p class={styles.shareHint}>
    Sample catalog mods use demo IDs; imported desktop <code>mp1:</code> codes preserve their real mod IDs.
  </p>

  {#if importStatus}
    <div class={importStatus.kind === 'err' ? styles.importError : styles.importOk}>
      {importStatus.text}
    </div>
  {/if}
</div>
