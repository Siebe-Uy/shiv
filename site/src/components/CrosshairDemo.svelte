<script lang="ts">
  import { onDestroy } from 'svelte';
  import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/svelte/tabs';
  import {
    cloneCrosshair,
    computeCrosshairLayout,
    CROSSHAIR_PRESETS,
    hexToRgb,
    QUICK_COLORS,
    QUICK_OUTLINE_COLORS,
    rgbToCss,
    rgbToHex,
    sameRgb,
    SHIV_DEFAULT_CROSSHAIR,
    toCrosshairCommands,
    type CrosshairConfig,
    type Rgb,
  } from '../lib/crosshair';
  import styles from './CrosshairDemo.module.css';

  type TabId = 'lines' | 'dot' | 'color';
  type BackdropId = 'night' | 'lane' | 'bright';

  const ZOOMS = [1, 2, 4, 6] as const;
  const BACKDROPS: { id: BackdropId; label: string }[] = [
    { id: 'night', label: 'Night' },
    { id: 'lane', label: 'Lane' },
    { id: 'bright', label: 'Bright' },
  ];

  let config = $state<CrosshairConfig>(cloneCrosshair(SHIV_DEFAULT_CROSSHAIR));
  let activePresetId = $state<string | null>('shiv-default');
  let activeTab = $state<TabId>('lines');
  let zoom = $state<number>(2);
  let backdrop = $state<BackdropId>('night');
  let aimOffset = $state<{ x: number; y: number }>({ x: 0, y: 0 });
  let copyState = $state<'idle' | 'copied' | 'failed'>('idle');
  let copyTimer: ReturnType<typeof setTimeout> | undefined;

  onDestroy(() => {
    clearTimeout(copyTimer);
  });

  const layout = $derived(computeCrosshairLayout(config, 1));
  const commands = $derived(toCrosshairCommands(config));

  function updateConfig<K extends keyof CrosshairConfig>(key: K, value: CrosshairConfig[K]) {
    config = { ...config, [key]: value };
    activePresetId = null;
  }

  function applyPreset(presetId: string) {
    const found = CROSSHAIR_PRESETS.find((p) => p.id === presetId);
    if (!found) return;
    config = cloneCrosshair(found.config);
    activePresetId = presetId;
  }

  function resetDefault() {
    applyPreset('shiv-default');
  }

  function setColor(key: 'color' | 'outlineColor', rgb: Rgb) {
    config = { ...config, [key]: { ...rgb } };
    activePresetId = null;
  }

  function onHexInput(key: 'color' | 'outlineColor', event: Event) {
    const val = (event.currentTarget as HTMLInputElement).value;
    const rgb = hexToRgb(val);
    if (rgb) setColor(key, rgb);
  }

  function onStagePointerMove(event: PointerEvent) {
    if (event.pointerType === 'touch') return;
    const el = event.currentTarget as HTMLElement;
    const rect = el.getBoundingClientRect();
    const dx = event.clientX - (rect.left + rect.width / 2);
    const dy = event.clientY - (rect.top + rect.height / 2);
    const maxX = rect.width * 0.36;
    const maxY = rect.height * 0.36;
    aimOffset = {
      x: Math.max(-maxX, Math.min(maxX, dx)),
      y: Math.max(-maxY, Math.min(maxY, dy)),
    };
  }

  function onStagePointerLeave() {
    aimOffset = { x: 0, y: 0 };
  }

  async function copyCommands() {
    try {
      await navigator.clipboard.writeText(commands);
      copyState = 'copied';
    } catch {
      copyState = 'failed';
    }
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copyState = 'idle';
    }, 1800);
  }
</script>

<div class={styles.studio} role="region" aria-label="Interactive Crosshair Studio">
  <div class={styles.workspace}>
    <div class={styles.stageCol}>
      <div class={styles.stageHeader}>
        <span class={styles.stageTitle}>Live Reticle Preview</span>
        <div class={styles.stageToolbar}>
          <div class={styles.chipGroup} role="group" aria-label="Preview backdrop">
            {#each BACKDROPS as bg (bg.id)}
              <button
                type="button"
                class={styles.chip}
                aria-pressed={backdrop === bg.id}
                onclick={() => (backdrop = bg.id)}
              >
                {bg.label}
              </button>
            {/each}
          </div>

          <div class={styles.chipGroup} role="group" aria-label="Preview zoom">
            {#each ZOOMS as z (z)}
              <button
                type="button"
                class={styles.chip}
                aria-pressed={zoom === z}
                onclick={() => (zoom = z)}
              >
                {z}x
              </button>
            {/each}
          </div>
        </div>
      </div>

      <div
        class={styles.stage}
        role="img"
        aria-label="Live crosshair preview stage"
        data-bg={backdrop}
        onpointermove={onStagePointerMove}
        onpointerleave={onStagePointerLeave}
      >
        <div
          class={styles.reticleLayer}
          style={`transform: translate(${aimOffset.x}px, ${aimOffset.y}px);`}
        >
          <svg
            class={styles.reticleSvg}
            width="160"
            height="160"
            viewBox="-80 -80 160 160"
            aria-hidden="true"
          >
            <g transform={`scale(${zoom})`}>
              {#if config.pipOutlineOpacity > 0 && layout.pipOutlineBorder > 0}
                {#each layout.pipOutlines as rect, i (i)}
                  {@const b = layout.pipOutlineBorder}
                  {@const fill = rgbToCss(config.outlineColor, config.pipOutlineOpacity)}
                  {#if rect.w <= 2 * b || rect.h <= 2 * b}
                    <rect
                      x={rect.x}
                      y={rect.y}
                      width={rect.w}
                      height={rect.h}
                      {fill}
                      shape-rendering="crispEdges"
                    />
                  {:else}
                    <rect x={rect.x} y={rect.y} width={rect.w} height={b} {fill} shape-rendering="crispEdges" />
                    <rect x={rect.x} y={rect.y + rect.h - b} width={rect.w} height={b} {fill} shape-rendering="crispEdges" />
                    <rect x={rect.x} y={rect.y + b} width={b} height={rect.h - 2 * b} {fill} shape-rendering="crispEdges" />
                    <rect
                      x={rect.x + rect.w - b}
                      y={rect.y + b}
                      width={b}
                      height={rect.h - 2 * b}
                      {fill}
                      shape-rendering="crispEdges"
                    />
                  {/if}
                {/each}
              {/if}

              {#if config.pipOpacity > 0}
                {#each layout.pips as rect, i (i)}
                  <rect
                    x={rect.x}
                    y={rect.y}
                    width={rect.w}
                    height={rect.h}
                    fill={rgbToCss(config.color, config.pipOpacity)}
                    shape-rendering="crispEdges"
                  />
                {/each}
              {/if}

              {#if config.dotOutlineOpacity > 0 && layout.dotOutlineBorder > 0 && layout.dotOutlineSize > 0}
                {@const r = layout.dotOutlineSize / 2}
                {@const b = layout.dotOutlineBorder}
                <circle
                  cx="0"
                  cy="0"
                  r={Math.max(0, r - b / 2)}
                  fill="none"
                  stroke={rgbToCss(config.outlineColor, config.dotOutlineOpacity)}
                  stroke-width={b}
                />
              {/if}

              {#if config.dotOpacity > 0 && layout.dotSize > 0}
                <circle
                  cx="0"
                  cy="0"
                  r={layout.dotSize / 2}
                  fill={rgbToCss(config.color, config.dotOpacity)}
                />
              {/if}
            </g>
          </svg>
        </div>
        <span class={styles.stageHint}>Move pointer to test aim tracking</span>
      </div>

      <div class={styles.presetBar} role="group" aria-label="Crosshair presets">
        <span class={styles.presetLabel}>Presets</span>
        {#each CROSSHAIR_PRESETS as preset (preset.id)}
          <button
            type="button"
            class={styles.presetBtn}
            aria-pressed={activePresetId === preset.id}
            onclick={() => applyPreset(preset.id)}
          >
            {preset.name}
          </button>
        {/each}
      </div>
    </div>

    <div class={styles.controlsCol}>
      <Tabs class={styles.tabsRoot} bind:value={activeTab}>
        <TabsList class={styles.tabs} aria-label="Crosshair settings">
          <TabsTab class={styles.tabBtn} value="lines">Lines</TabsTab>
          <TabsTab class={styles.tabBtn} value="dot">Center Dot</TabsTab>
          <TabsTab class={styles.tabBtn} value="color">Color</TabsTab>
        </TabsList>

        <TabsPanel class={styles.controlBody} value="lines">
          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Pip Gap</span>
              <span class={styles.sliderVal}>{config.gap}</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="-10"
              max="30"
              step="1"
              value={config.gap}
              oninput={(e) => updateConfig('gap', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Pip Width</span>
              <span class={styles.sliderVal}>{config.width}</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="16"
              step="1"
              value={config.width}
              oninput={(e) => updateConfig('width', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Pip Height</span>
              <span class={styles.sliderVal}>{config.height}</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="32"
              step="1"
              value={config.height}
              oninput={(e) => updateConfig('height', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Pip Opacity</span>
              <span class={styles.sliderVal}>{Math.round(config.pipOpacity * 100)}%</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="1"
              step="0.05"
              value={config.pipOpacity}
              oninput={(e) => updateConfig('pipOpacity', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Outline Thickness</span>
              <span class={styles.sliderVal}>{config.pipOutlineBorder}</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="6"
              step="1"
              value={config.pipOutlineBorder}
              oninput={(e) => updateConfig('pipOutlineBorder', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Outline Gap</span>
              <span class={styles.sliderVal}>{config.pipOutlineGap}</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="10"
              step="1"
              value={config.pipOutlineGap}
              oninput={(e) => updateConfig('pipOutlineGap', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Outline Opacity</span>
              <span class={styles.sliderVal}>{Math.round(config.pipOutlineOpacity * 100)}%</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="1"
              step="0.05"
              value={config.pipOutlineOpacity}
              oninput={(e) => updateConfig('pipOutlineOpacity', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.checkRow}>
            <input
              type="checkbox"
              checked={config.pipGapStatic}
              onchange={(e) => updateConfig('pipGapStatic', e.currentTarget.checked)}
            />
            <span>Static gap (don't expand while firing)</span>
          </label>
        </TabsPanel>

        <TabsPanel class={styles.controlBody} value="dot">
          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Dot Size</span>
              <span class={styles.sliderVal}>{config.dotSize}</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="24"
              step="1"
              value={config.dotSize}
              oninput={(e) => updateConfig('dotSize', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Dot Opacity</span>
              <span class={styles.sliderVal}>{Math.round(config.dotOpacity * 100)}%</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="1"
              step="0.05"
              value={config.dotOpacity}
              oninput={(e) => updateConfig('dotOpacity', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Dot Outline Border</span>
              <span class={styles.sliderVal}>{config.dotOutlineBorder}</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="6"
              step="1"
              value={config.dotOutlineBorder}
              oninput={(e) => updateConfig('dotOutlineBorder', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Dot Outline Gap</span>
              <span class={styles.sliderVal}>{config.dotOutlineGap}</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="10"
              step="1"
              value={config.dotOutlineGap}
              oninput={(e) => updateConfig('dotOutlineGap', Number(e.currentTarget.value))}
            />
          </label>

          <label class={styles.sliderRow}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Dot Outline Opacity</span>
              <span class={styles.sliderVal}>{Math.round(config.dotOutlineOpacity * 100)}%</span>
            </span>
            <input
              class={styles.range}
              type="range"
              min="0"
              max="1"
              step="0.05"
              value={config.dotOutlineOpacity}
              oninput={(e) => updateConfig('dotOutlineOpacity', Number(e.currentTarget.value))}
            />
          </label>
        </TabsPanel>

        <TabsPanel class={styles.controlBody} value="color">
          <div class={styles.colorGroup}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Crosshair Color</span>
              <span class={styles.sliderVal}>{rgbToHex(config.color).toUpperCase()}</span>
            </span>
            <div class={styles.swatchRow} role="group" aria-label="Crosshair color presets">
              {#each QUICK_COLORS as swatch (swatch.label)}
                <button
                  type="button"
                  class={styles.swatch}
                  style={`background-color: ${rgbToHex(swatch.rgb)};`}
                  aria-label={`Crosshair color ${swatch.label}`}
                  aria-pressed={sameRgb(config.color, swatch.rgb)}
                  onclick={() => setColor('color', swatch.rgb)}
                ></button>
              {/each}
              <input
                class={styles.colorInput}
                type="color"
                aria-label="Custom crosshair color"
                value={rgbToHex(config.color)}
                oninput={(e) => onHexInput('color', e)}
              />
            </div>
          </div>

          <div class={styles.colorGroup}>
            <span class={styles.sliderTop}>
              <span class={styles.sliderLabel}>Outline Color</span>
              <span class={styles.sliderVal}>{rgbToHex(config.outlineColor).toUpperCase()}</span>
            </span>
            <div class={styles.swatchRow} role="group" aria-label="Outline color presets">
              {#each QUICK_OUTLINE_COLORS as swatch (swatch.label)}
                <button
                  type="button"
                  class={styles.swatch}
                  style={`background-color: ${rgbToHex(swatch.rgb)};`}
                  aria-label={`Outline color ${swatch.label}`}
                  aria-pressed={sameRgb(config.outlineColor, swatch.rgb)}
                  onclick={() => setColor('outlineColor', swatch.rgb)}
                ></button>
              {/each}
              <input
                class={styles.colorInput}
                type="color"
                aria-label="Custom outline color"
                value={rgbToHex(config.outlineColor)}
                oninput={(e) => onHexInput('outlineColor', e)}
              />
            </div>
          </div>

          <label class={styles.checkRow}>
            <input
              type="checkbox"
              checked={config.disableHeroSpecificCrosshairs}
              onchange={(e) =>
                updateConfig('disableHeroSpecificCrosshairs', e.currentTarget.checked)}
            />
            <span>Disable hero-specific crosshairs</span>
          </label>
        </TabsPanel>
      </Tabs>
    </div>
  </div>

  <div class={styles.commandBar}>
    <code class={styles.commandCode} title={commands}>{commands}</code>
    <div class={styles.commandActions}>
      <button type="button" class={styles.resetBtn} onclick={resetDefault}>Reset</button>
      <button type="button" class={styles.copyBtn} onclick={copyCommands}>
        {copyState === 'copied'
          ? 'Copied F7 command'
          : copyState === 'failed'
            ? 'Copy unavailable'
            : 'Copy F7 command'}
      </button>
    </div>
  </div>
</div>
