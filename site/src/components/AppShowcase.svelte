<script lang="ts">
  import {
    Carousel,
    CarouselContent,
    CarouselIndicator,
    CarouselIndicatorGroup,
    CarouselItem,
    CarouselNext,
    CarouselPlayToggle,
    CarouselPrevious,
    CarouselViewport,
  } from '@ui-sdk/svelte/carousel';
  import styles from './AppShowcase.module.css';

  export interface ShowcaseScreen {
    id: string;
    label: string;
    src: string;
    alt: string;
    caption: string;
  }

  interface Props {
    screens: ShowcaseScreen[];
    intervalMs?: number;
  }

  let { screens, intervalMs = 6000 }: Props = $props();
  let page = $state(1);
</script>

<Carousel
  class={styles.carousel}
  aria-label="Shiv screenshots"
  loop
  defaultPlaying
  interval={intervalMs}
  bind:page
>
  <div class={styles.controls}>
    <CarouselIndicatorGroup class={styles.indicators} aria-label="Choose screenshot">
      {#each screens as screen, index (screen.id)}
        <CarouselIndicator class={styles.indicator} page={index + 1}>
          <span class={styles.indicatorLabel}>{screen.label}</span>
          <span class={styles.track} aria-hidden="true">
            {#if page === index + 1}
              {#key page}
                <span class={styles.progress}></span>
              {/key}
            {/if}
          </span>
        </CarouselIndicator>
      {/each}
    </CarouselIndicatorGroup>

    <div class={styles.navActions}>
      <CarouselPrevious class={styles.iconBtn} aria-label="Previous screenshot">
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <path
            d="M10 3.5 5.5 8l4.5 4.5"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
      </CarouselPrevious>

      <CarouselPlayToggle class={styles.playBtn}>
        {#snippet children(state)}
          {state.playing ? 'Pause' : 'Play'}
        {/snippet}
      </CarouselPlayToggle>

      <CarouselNext class={styles.iconBtn} aria-label="Next screenshot">
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <path
            d="M6 3.5 10.5 8 6 12.5"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
      </CarouselNext>
    </div>
  </div>

  <div class={styles.frame}>
    <CarouselViewport class={styles.viewport}>
      <CarouselContent class={styles.content}>
        {#each screens as screen, index (screen.id)}
          <CarouselItem class={styles.item} aria-label={`${screen.label} (${index + 1} of ${screens.length})`}>
            <figure class={styles.figure}>
              <img
                class={styles.image}
                src={screen.src}
                alt={screen.alt}
                width="1892"
                height="1026"
                loading={index === 0 ? 'eager' : 'lazy'}
                decoding="async"
                draggable="false"
              />
              <figcaption class={styles.caption}>{screen.caption}</figcaption>
            </figure>
          </CarouselItem>
        {/each}
      </CarouselContent>
    </CarouselViewport>
  </div>
</Carousel>
