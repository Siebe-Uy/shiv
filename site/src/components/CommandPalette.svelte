<script lang="ts">
  import {
    Command,
    CommandEmpty,
    CommandGroup,
    CommandGroupLabel,
    CommandInput,
    CommandItem,
    CommandItemText,
    CommandList,
    CommandSeparator,
  } from '@ui-sdk/svelte/command';
  import {
    Dialog,
    DialogBackdrop,
    DialogClose,
    DialogContent,
    DialogShortcut,
    DialogTitle,
    DialogTrigger,
  } from '@ui-sdk/svelte/dialog';
  import { applyColorMode, applyThemeId, THEME_OPTIONS } from '../lib/theme';
  import styles from './CommandPalette.module.css';

  export interface PaletteDocItem {
    title: string;
    href: string;
    section: string;
  }

  interface Props {
    homeHref: string;
    releaseUrl: string;
    repoUrl: string;
    docs: PaletteDocItem[];
  }

  let { homeHref, releaseUrl, repoUrl, docs }: Props = $props();

  let open = $state(false);

  function handleAction(value: string) {
    open = false;

    if (value.startsWith('nav:')) {
      window.location.assign(value.slice(4));
      return;
    }

    if (value.startsWith('ext:')) {
      window.open(value.slice(4), '_blank', 'noopener,noreferrer');
      return;
    }

    if (value.startsWith('mode:')) {
      const next = value.slice(5);
      if (next === 'dark' || next === 'light' || next === 'system') {
        applyColorMode(next);
      }
      return;
    }

    if (value.startsWith('theme:')) {
      const id = value.slice(6);
      const match = THEME_OPTIONS.find((item) => item.id === id);
      if (match) {
        applyThemeId(match.id);
      }
    }
  }
</script>

<Dialog bind:open>
  <DialogTrigger class={styles.trigger} shortcut="mod+k" aria-label="Open quick navigation">
    <span>Search</span>
    <DialogShortcut class={styles.shortcut} />
  </DialogTrigger>

  <DialogBackdrop class={styles.backdrop} />

  <DialogContent class={styles.content}>
    <div class={styles.header}>
      <DialogTitle class={styles.title}>Quick navigation</DialogTitle>
      <DialogClose class={styles.closeBtn} aria-label="Close quick navigation">Esc</DialogClose>
    </div>

    <Command class={styles.command} onAction={handleAction}>
      <div class={styles.inputRow}>
        <span class={styles.prompt} aria-hidden="true">/</span>
        <CommandInput
          class={styles.input}
          aria-label="Filter pages, themes, and links"
          placeholder="Jump to install, repair, benchmarks, or theme..."
        />
      </div>

      <CommandEmpty class={styles.empty}>No matching page or command.</CommandEmpty>

      <CommandList class={styles.list}>
        <CommandGroup>
          <CommandGroupLabel class={styles.groupLabel}>Documentation</CommandGroupLabel>
          <CommandItem class={styles.item} value={`nav:${homeHref}`} keywords={['home', 'overview', 'workbench']}>
            <CommandItemText>Home</CommandItemText>
            <span class={styles.meta}>Landing</span>
          </CommandItem>
          {#each docs as doc (doc.href)}
            <CommandItem
              class={styles.item}
              value={`nav:${doc.href}`}
              keywords={[doc.section.toLowerCase(), doc.title.toLowerCase()]}
            >
              <CommandItemText>{doc.title}</CommandItemText>
              <span class={styles.meta}>{doc.section}</span>
            </CommandItem>
          {/each}
        </CommandGroup>

        <CommandSeparator class={styles.separator} />

        <CommandGroup>
          <CommandGroupLabel class={styles.groupLabel}>Releases and source</CommandGroupLabel>
          <CommandItem class={styles.item} value={`ext:${releaseUrl}`} keywords={['download', 'binary', 'installer']}>
            <CommandItemText>Latest GitHub release</CommandItemText>
            <span class={styles.meta}>External</span>
          </CommandItem>
          <CommandItem class={styles.item} value={`ext:${repoUrl}`} keywords={['git', 'rust', 'code']}>
            <CommandItemText>Repository on GitHub</CommandItemText>
            <span class={styles.meta}>External</span>
          </CommandItem>
        </CommandGroup>

        <CommandSeparator class={styles.separator} />

        <CommandGroup>
          <CommandGroupLabel class={styles.groupLabel}>Appearance</CommandGroupLabel>
          <CommandItem class={styles.item} value="mode:dark" keywords={['night', 'noir']}>
            <CommandItemText>Mode: Dark</CommandItemText>
            <span class={styles.meta}>Mode</span>
          </CommandItem>
          <CommandItem class={styles.item} value="mode:light" keywords={['paper', 'day']}>
            <CommandItemText>Mode: Light</CommandItemText>
            <span class={styles.meta}>Mode</span>
          </CommandItem>
          <CommandItem class={styles.item} value="mode:system" keywords={['auto', 'os']}>
            <CommandItemText>Mode: Auto</CommandItemText>
            <span class={styles.meta}>Mode</span>
          </CommandItem>
          {#each THEME_OPTIONS as opt (opt.id)}
            <CommandItem
              class={styles.item}
              value={`theme:${opt.id}`}
              keywords={['palette', opt.label.toLowerCase()]}
            >
              <CommandItemText>Theme: {opt.label}</CommandItemText>
              <span class={styles.meta}>Palette</span>
            </CommandItem>
          {/each}
        </CommandGroup>
      </CommandList>
    </Command>
  </DialogContent>
</Dialog>
