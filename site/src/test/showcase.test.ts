import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { createAgent } from '@ui-sdk/svelte/agent';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import AppShowcase, { type ShowcaseScreen } from '../components/AppShowcase.svelte';

const agent = createAgent();

const SAMPLE_SCREENS: ShowcaseScreen[] = [
  {
    id: 'complock',
    label: 'CompLock',
    src: '/shiv/assets/shiv-complock.webp',
    alt: 'CompLock Pack Studio in Shiv',
    caption: 'Stage CompLock engine settings, HUD++, and custom builders.',
  },
  {
    id: 'browse',
    label: 'Mod Catalog',
    src: '/shiv/assets/shiv-browse.webp',
    alt: 'Mod Catalog in Shiv',
    caption: 'Browse and search 13,000+ Deadlock mods with instant filtering.',
  },
  {
    id: 'installed',
    label: 'Installed Mods',
    src: '/shiv/assets/shiv-installed.webp',
    alt: 'Installed Mods in Shiv',
    caption: 'Manage load order and update installed mods.',
  },
  {
    id: 'profiles',
    label: 'Profiles',
    src: '/shiv/assets/shiv-profiles.webp',
    alt: 'Vault-backed Mod Profiles in Shiv',
    caption: 'Manage Vault-backed mod loadouts with deduplicated storage and per-mod toggles.',
  },
  {
    id: 'profiles-share',
    label: 'Profile Sharing',
    src: '/shiv/assets/shiv-profiles-share.webp',
    alt: 'Profile Share Modal in Shiv',
    caption: 'Export loadouts as mp1: codes, .modprofile.json files, or DMM Share IDs.',
  },
  {
    id: 'performance',
    label: 'Gameinfo.gi',
    src: '/shiv/assets/shiv-performance.webp',
    alt: 'Gameinfo.gi ConVar inspector in Shiv',
    caption: 'Search and edit gameinfo.gi ConVars or apply built-in FPS presets.',
  },
  {
    id: 'crosshair',
    label: 'Crosshair Studio',
    src: '/shiv/assets/shiv-crosshair.webp',
    alt: 'Crosshair Studio in Shiv',
    caption: 'Fine-tune reticles with 1x–6x preview zoom and backdrop toggles.',
  },
  {
    id: 'settings',
    label: 'Settings & Themes',
    src: '/shiv/assets/shiv-settings.webp',
    alt: 'Settings and Theme Picker in Shiv',
    caption: 'Switch palettes and typography with the searchable Theme Picker.',
  },
];

const SLIDE_W = 1000;
const savedDescriptors = new Map<string, PropertyDescriptor | undefined>();
let rectSpy: ReturnType<typeof vi.spyOn> | undefined;

function slideIndex(el: HTMLElement): number {
  const viewport = el.closest('[data-slot="carousel-viewport"]');
  const items = viewport
    ? Array.from(viewport.querySelectorAll('[data-slot="carousel-item"]'))
    : [];
  return Math.max(0, items.indexOf(el));
}

function makeRect(x: number, y: number, w: number, h: number): DOMRect {
  return {
    x,
    y,
    width: w,
    height: h,
    top: y,
    left: x,
    right: x + w,
    bottom: y + h,
    toJSON() {
      return this;
    },
  } as DOMRect;
}

function overrideProp(name: keyof HTMLElement, getter: (this: HTMLElement) => unknown) {
  savedDescriptors.set(
    String(name),
    Object.getOwnPropertyDescriptor(HTMLElement.prototype, name),
  );
  Object.defineProperty(HTMLElement.prototype, name, {
    configurable: true,
    get: getter,
  });
}

beforeEach(() => {
  overrideProp('clientWidth', function () {
    const slot = this.getAttribute('data-slot');
    return slot === 'carousel-viewport' || slot === 'carousel-item' ? SLIDE_W : 0;
  });
  overrideProp('offsetWidth', function () {
    const slot = this.getAttribute('data-slot');
    return slot === 'carousel-viewport' || slot === 'carousel-item' ? SLIDE_W : 0;
  });
  overrideProp('offsetHeight', function () {
    const slot = this.getAttribute('data-slot');
    return slot === 'carousel-viewport' || slot === 'carousel-item' ? 540 : 0;
  });
  overrideProp('offsetLeft', function () {
    if (this.getAttribute('data-slot') === 'carousel-item') {
      const order = Number(this.style.order || 0);
      return (order || slideIndex(this)) * SLIDE_W;
    }
    return 0;
  });
  overrideProp('scrollWidth', function () {
    if (this.getAttribute('data-slot') === 'carousel-viewport') {
      const count = this.querySelectorAll('[data-slot="carousel-item"]').length;
      return count * SLIDE_W;
    }
    return 0;
  });

  rectSpy = vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
    function (this: HTMLElement) {
      const slot = this.getAttribute('data-slot');
      if (slot === 'carousel-viewport') {
        return makeRect(0, 0, SLIDE_W, 540);
      }
      if (slot === 'carousel-item') {
        const viewport = this.closest('[data-slot="carousel-viewport"]');
        const scrollLeft = viewport ? viewport.scrollLeft : 0;
        return makeRect(slideIndex(this) * SLIDE_W - scrollLeft, 0, SLIDE_W, 540);
      }
      return makeRect(0, 0, 0, 0);
    },
  );
});

afterEach(() => {
  rectSpy?.mockRestore();
  for (const [name, desc] of savedDescriptors.entries()) {
    if (desc) {
      Object.defineProperty(HTMLElement.prototype, name, desc);
    } else {
      delete (HTMLElement.prototype as unknown as Record<string, unknown>)[name];
    }
  }
  savedDescriptors.clear();
});

test('agent discovers named Carousel controls and indicators', () => {
  render(AppShowcase, { props: { screens: SAMPLE_SCREENS } });

  const components = agent
    .snapshot()
    .filter(
      (entry) =>
        !entry.offPage && entry.component !== 'more' && entry.component !== 'closed',
    );

  for (const entry of components) {
    expect(entry.label, `${entry.component} ${entry.ref} has no name`).toBeTruthy();
  }

  expect(screen.getByRole('region', { name: 'Shiv screenshots' })).toBeTruthy();
  expect(screen.getByRole('tablist', { name: 'Choose screenshot' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Previous screenshot' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Next screenshot' })).toBeTruthy();
  expect(screen.getAllByRole('tab')).toHaveLength(8);
  expect(screen.getByRole('tab', { name: 'CompLock' }).getAttribute('aria-selected')).toBe('true');
});

test('clicking indicators, next button, and play toggle updates carousel state cleanly', async () => {
  const user = userEvent.setup();
  render(AppShowcase, { props: { screens: SAMPLE_SCREENS } });

  const nextBtn = screen.getByRole('button', { name: 'Next screenshot' });
  await user.click(nextBtn);
  expect(screen.getByRole('tab', { name: 'Mod Catalog' }).getAttribute('aria-selected')).toBe(
    'true',
  );

  const profilesTab = screen.getByRole('tab', { name: 'Profiles' });
  await user.click(profilesTab);
  expect(profilesTab.getAttribute('aria-selected')).toBe('true');

  const shareTab = screen.getByRole('tab', { name: 'Profile Sharing' });
  await user.click(shareTab);
  expect(shareTab.getAttribute('aria-selected')).toBe('true');

  const gameinfoTab = screen.getByRole('tab', { name: 'Gameinfo.gi' });
  await user.click(gameinfoTab);
  expect(gameinfoTab.getAttribute('aria-selected')).toBe('true');

  const crosshairTab = screen.getByRole('tab', { name: 'Crosshair Studio' });
  await user.click(crosshairTab);
  expect(crosshairTab.getAttribute('aria-selected')).toBe('true');

  const settingsTab = screen.getByRole('tab', { name: 'Settings & Themes' });
  await user.click(settingsTab);
  expect(settingsTab.getAttribute('aria-selected')).toBe('true');

  const playToggle = screen.getByRole('button', { name: /^(Play|Pause)$/ });
  const before = playToggle.textContent?.trim();
  await user.click(playToggle);
  expect(playToggle.textContent?.trim()).not.toBe(before);
});
