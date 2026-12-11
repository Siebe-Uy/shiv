<script lang="ts">
  import { onMount } from 'svelte';
  import { Button } from '@ui-sdk/svelte/button';
  import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/svelte/tabs';
  import {
    detectPlatform,
    getInstallMethods,
    type CommandBlock,
    type DetectedPlatform,
    type InstallMethod,
  } from '../data/landing';
  import styles from './InstallTabs.module.css';

  interface Props {
    version: string;
    repoUrl?: string;
    releaseUrl?: string;
  }

  let {
    version,
    repoUrl = 'https://github.com/baxter-society/shiv',
    releaseUrl = 'https://github.com/baxter-society/shiv/releases/latest',
  }: Props = $props();

  const methods = $derived(getInstallMethods(version, repoUrl));
  let activeTab = $state<InstallMethod['id']>('linux');
  let detected = $state<DetectedPlatform | null>(null);
  let copiedId = $state<string | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | null = null;

  onMount(() => {
    if (typeof navigator === 'undefined') {
      return;
    }
    const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
    const result = detectPlatform(
      navigator.userAgent,
      nav.userAgentData?.platform || navigator.platform,
    );
    if (result) {
      detected = result;
      activeTab = result.tab;
    }
  });

  async function copyBlock(block: CommandBlock) {
    try {
      if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(block.code);
      }
      copiedId = block.id;
      if (copyTimer) {
        clearTimeout(copyTimer);
      }
      copyTimer = setTimeout(() => {
        if (copiedId === block.id) {
          copiedId = null;
        }
        copyTimer = null;
      }, 2000);
    } catch {
      copiedId = block.id;
    }
  }
</script>

<div class={styles.wrapper}>
  <Tabs class={styles.tabs} bind:value={activeTab}>
    <div class={styles.tabsBar}>
      <TabsList class={styles.tabsList} aria-label="Install platforms">
        {#each methods as method (method.id)}
          <TabsTab class={styles.tab} value={method.id}>{method.label}</TabsTab>
        {/each}
      </TabsList>
      {#if detected}
        <span class={styles.detectedBadge}>Detected: {detected.label}</span>
      {/if}
    </div>

    {#each methods as method (method.id)}
      <TabsPanel class={styles.panel} value={method.id}>
        <div class={styles.panelHeader}>
          <p class={styles.summary}>{method.summary}</p>
        </div>

        {#if method.downloads && method.downloads.length > 0}
          <div class={styles.downloadGrid}>
            {#each method.downloads as asset (asset.filename)}
              <div class={styles.downloadCard} data-primary={asset.primary ? 'true' : undefined}>
                <a
                  class={asset.primary ? styles.primaryDownload : styles.secondaryDownload}
                  href={asset.href}
                >
                  {asset.label}
                </a>
                <p class={styles.assetDetail}>{asset.detail}</p>
                <div class={styles.assetMeta}>
                  <code class={styles.assetFile}>{asset.filename}</code>
                  <span class={styles.verifyLinks}>
                    <a href={asset.sha256Href}>.sha256</a>
                    <span aria-hidden="true">·</span>
                    <a href={asset.minisigHref}>.minisig</a>
                  </span>
                </div>
              </div>
            {/each}
          </div>
        {/if}

        {#if method.blocks && method.blocks.length > 0}
          <div class={styles.blockStack}>
            {#each method.blocks as block (block.id)}
              <div class={styles.codeGroup}>
                <span class={styles.blockLabel}>{block.label}</span>
                <div class={styles.codeBox}>
                  <pre class={styles.codeBlock}><code>{block.code}</code></pre>
                  <Button
                    class={styles.copyIconBtn}
                    aria-label={copiedId === block.id ? `Copied ${block.label}` : `Copy ${block.label}`}
                    title={copiedId === block.id ? 'Copied' : 'Copy'}
                    data-copied={copiedId === block.id ? 'true' : undefined}
                    onclick={() => copyBlock(block)}
                  >
                    {#if copiedId === block.id}
                      <svg
                        class={styles.copyIcon}
                        viewBox="0 0 24 24"
                        width="16"
                        height="16"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="2"
                        stroke-linecap="round"
                        stroke-linejoin="round"
                        aria-hidden="true"
                      >
                        <polyline points="20 6 9 17 4 12" />
                      </svg>
                    {:else}
                      <svg
                        class={styles.copyIcon}
                        viewBox="0 0 24 24"
                        width="16"
                        height="16"
                        fill="none"
                        stroke="currentColor"
                        stroke-width="1.75"
                        stroke-linecap="round"
                        stroke-linejoin="round"
                        aria-hidden="true"
                      >
                        <rect x="9" y="9" width="13" height="13" rx="2" ry="2" />
                        <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
                      </svg>
                    {/if}
                  </Button>
                </div>
              </div>
            {/each}
          </div>
        {/if}

        <p class={styles.note}>{method.note}</p>
      </TabsPanel>
    {/each}
  </Tabs>

  <div class={styles.footerBar}>
    <span>Latest release: <strong>v{version}</strong></span>
    <a href={releaseUrl} target="_blank" rel="noopener noreferrer">
      All release assets &amp; notes on GitHub
    </a>
  </div>
</div>
