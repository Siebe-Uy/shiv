<script lang="ts">
  import {
    Dialog,
    DialogBackdrop,
    DialogClose,
    DialogContent,
    DialogTitle,
    DialogTrigger,
  } from '@ui-sdk/svelte/dialog';
  import styles from './DocsMobileMenu.module.css';

  export interface DocsSectionGroup {
    section: string;
    items: Array<{
      title: string;
      href: string;
      slug: string;
    }>;
  }

  interface Props {
    groups: DocsSectionGroup[];
    currentSlug: string;
  }

  let { groups, currentSlug }: Props = $props();
  let open = $state(false);
</script>

<Dialog bind:open presentation="dialog" modal={true}>
  <DialogTrigger class={styles.trigger} aria-label="Open documentation chapters">
    Documentation chapters
  </DialogTrigger>

  <DialogBackdrop class={styles.backdrop} />

  <DialogContent class={styles.sheet}>
    <div class={styles.head}>
      <DialogTitle class={styles.title}>Documentation chapters</DialogTitle>
      <DialogClose class={styles.closeBtn} aria-label="Close documentation chapters">
        Close
      </DialogClose>
    </div>

    <nav class={styles.nav} aria-label="Documentation chapters">
      {#each groups as group (group.section)}
        <div class={styles.group}>
          <div class={styles.groupLabel}>{group.section}</div>
          {#each group.items as item (item.slug)}
            <a
              class={styles.link}
              data-current={item.slug === currentSlug ? 'true' : undefined}
              href={item.href}
              onclick={() => {
                open = false;
              }}
            >
              {item.title}
            </a>
          {/each}
        </div>
      {/each}
    </nav>
  </DialogContent>
</Dialog>
