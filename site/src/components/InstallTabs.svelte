<script lang="ts">
  import { Button } from '@ui-sdk/svelte/button';
  import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/svelte/tabs';
  import { getInstallMethods, type InstallMethod } from '../data/landing';
  import styles from './InstallTabs.module.css';

  interface Props {
    version: string;
  }

  let { version }: Props = $props();

  const methods = $derived(getInstallMethods(version));
  let copiedId = $state<InstallMethod['id'] | null>(null);

  async function copyCommands(method: InstallMethod) {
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
  <Tabs class={styles.tabs} defaultValue="linux">
    <TabsList class={styles.tabsList} aria-label="Install platforms">
      {#each methods as method (method.id)}
        <TabsTab class={styles.tab} value={method.id}>{method.label}</TabsTab>
      {/each}
    </TabsList>

    {#each methods as method (method.id)}
      <TabsPanel class={styles.panel} value={method.id}>
        <div class={styles.panelHeader}>
          <p class={styles.summary}>{method.summary}</p>
          <Button
            class={styles.copyBtn}
            aria-label={`Copy ${method.label} commands`}
            onclick={() => copyCommands(method)}
          >
            {copiedId === method.id ? `Copied ${method.label}` : `Copy ${method.label}`}
          </Button>
        </div>

        <pre class={styles.codeBlock}><code>{method.commands}</code></pre>

        <p class={styles.note}>{method.note}</p>
      </TabsPanel>
    {/each}
  </Tabs>
</div>
