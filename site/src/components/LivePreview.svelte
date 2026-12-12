<script lang="ts">
  import { onMount } from 'svelte';
  import styles from './LivePreview.module.css';

  interface Props {
    moduleUrl: string;
    initialScreen?: string;
    fallbackUrl: string;
  }

  let { moduleUrl, initialScreen = 'profiles', fallbackUrl }: Props = $props();

  type Status = 'loading' | 'running' | 'error';
  let status = $state<Status>('loading');
  let statusText = $state('Loading WebAssembly runtime…');
  let errorDetail = $state('');
  let canvasEl: HTMLCanvasElement | undefined = $state();

  async function bootPreview() {
    status = 'loading';
    errorDetail = '';
    statusText = 'Loading Shiv (WebAssembly + Rune GPU)…';
    try {
      const url = new URL(moduleUrl, window.location.href).href;
      const mod = await import(/* @vite-ignore */ url);
      statusText = 'Initializing WebGPU / WebGL2 canvas…';
      await mod.default();
      const params = new URLSearchParams(window.location.search);
      const screen = params.get('screen') || initialScreen;
      mod.mount_shiv_preview('shiv-preview-canvas', screen);
      status = 'running';
    } catch (err) {
      status = 'error';
      errorDetail = err instanceof Error ? err.message : String(err);
    }
  }

  onMount(() => {
    void bootPreview();
  });
</script>

<div class={styles.stage}>
  <div class={styles.frame}>
    <canvas
      id="shiv-preview-canvas"
      bind:this={canvasEl}
      class={styles.canvas}
      aria-label="Shiv interactive live preview"
    ></canvas>

    {#if status === 'loading'}
      <div class={styles.overlay} role="status" aria-live="polite">
        <div class={styles.spinner} aria-hidden="true"></div>
        <p class={styles.overlayTitle}>{statusText}</p>
        <p class={styles.overlaySub}>
          Runs the real Rust + Rune UI locally in your browser with offline showcase data. No files on your computer are touched.
        </p>
      </div>
    {:else if status === 'error'}
      <div class={styles.overlay} role="alert">
        <p class={styles.overlayTitle}>Could not start the browser preview</p>
        <p class={styles.overlaySub}>
          Your browser may have WebGPU and WebGL2 disabled, or the WebAssembly bundle has not been built yet.
        </p>
        {#if errorDetail}
          <pre class={styles.errorBox}>{errorDetail}</pre>
        {/if}
        <div class={styles.actions}>
          <button type="button" class={styles.retryBtn} onclick={() => void bootPreview()}>
            Retry
          </button>
          <a class={styles.fallbackLink} href={fallbackUrl}>Back to screenshots</a>
        </div>
      </div>
    {/if}
  </div>
</div>
