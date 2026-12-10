<script lang="ts">
  import { onMount } from 'svelte';
  import { Button } from '@ui-sdk/svelte/button';
  import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/svelte/tabs';
  import {
    detectPlatform,
    getInstallMethods,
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
  let copiedId = $state<InstallMethod['id'] | null>(null);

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

  async function copyCommands(method: InstallMethod) {
    if (!method.commands) {
      return;
    }
    try {
      if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(method.commands);
      }
      copiedId = method.id;
      setTimeout(() => {
        if (copiedId === method.id) {
          copiedId = null;
        }
      }, 2000);
    } catch {
      copiedId = method.id;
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
          {#if method.commands}
            <Button
              class={styles.copyBtn}
              aria-label={`Copy ${method.label} commands`}
              onclick={() => copyCommands(method)}
            >
              {copiedId === method.id ? `Copied ${method.label}` : `Copy ${method.label}`}
            </Button>
          {/if}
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

        {#if method.commands}
          <pre class={styles.codeBlock}><code>{method.commands}</code></pre>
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
