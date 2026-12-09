<script lang="ts">
  import {
    Dialog,
    DialogBackdrop,
    DialogClose,
    DialogContent,
    DialogTitle,
    DialogTrigger,
  } from '@ui-sdk/svelte/dialog';
  import styles from './MobileNavDrawer.module.css';

  export interface NavLinkItem {
    label: string;
    href: string;
  }

  interface Props {
    links: NavLinkItem[];
    releaseUrl: string;
    version: string;
    triggerLabel?: string;
    title?: string;
  }

  let {
    links,
    releaseUrl,
    version,
    triggerLabel = 'Menu',
    title = 'Site navigation',
  }: Props = $props();

  let open = $state(false);
</script>

<Dialog bind:open presentation="dialog" modal={true}>
  <DialogTrigger class={styles.trigger} aria-label={`Open ${title.toLowerCase()}`}>
    {triggerLabel}
  </DialogTrigger>

  <DialogBackdrop class={styles.backdrop} />

  <DialogContent class={styles.sheet}>
    <div class={styles.head}>
      <DialogTitle class={styles.title}>{title}</DialogTitle>
      <DialogClose class={styles.closeBtn} aria-label={`Close ${title.toLowerCase()}`}>
        Close
      </DialogClose>
    </div>

    <nav class={styles.nav} aria-label={title}>
      {#each links as link (link.href)}
        <a
          class={styles.link}
          href={link.href}
          onclick={() => {
            open = false;
          }}
        >
          {link.label}
        </a>
      {/each}
    </nav>

    <div class={styles.footer}>
      <a class={styles.downloadLink} href={releaseUrl} target="_blank" rel="noopener noreferrer">
        Download v{version}
      </a>
    </div>
  </DialogContent>
</Dialog>
