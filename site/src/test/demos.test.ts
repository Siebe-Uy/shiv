import { fireEvent, render, screen, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import CrosshairDemo from '../components/CrosshairDemo.svelte';
import InteractiveStudio from '../components/InteractiveStudio.svelte';
import ThemePickerDemo from '../components/ThemePickerDemo.svelte';
import { INITIAL_DEMO_PROFILES } from '../data/demoCatalog';
import {
  computeCrosshairLayout,
  DEADLOCK_DEFAULT_CROSSHAIR,
  SHIV_DEFAULT_CROSSHAIR,
  toCrosshairCommands,
} from '../lib/crosshair';
import { buildMp1Document, decodeMp1ShareCode, encodeMp1ShareCode } from '../lib/modprofile';
import { applyColorMode, applyThemeId } from '../lib/theme';

afterEach(() => {
  applyThemeId('brass-noir');
  applyColorMode('system');
});

test('crosshair geometry and console command formatting match Shiv defaults', () => {
  const layout = computeCrosshairLayout(SHIV_DEFAULT_CROSSHAIR, 1);
  expect(layout.pips).toHaveLength(4);
  expect(layout.pipOutlines).toHaveLength(4);
  expect(layout.pipOutlineBorder).toBe(1);

  const cmd = toCrosshairCommands(SHIV_DEFAULT_CROSSHAIR);
  expect(cmd.split('; ')).toHaveLength(20);
  expect(cmd).toContain('citadel_crosshair_pip_gap 5');
  expect(cmd).toContain('citadel_crosshair_pip_gap_static true');
  expect(cmd).toContain('citadel_crosshair_color_r 0');
  expect(cmd).toContain('citadel_crosshair_color_g 255');
  expect(cmd).toContain('citadel_crosshair_color_b 0');

  const deadlockCmd = toCrosshairCommands(DEADLOCK_DEFAULT_CROSSHAIR);
  expect(deadlockCmd).toContain('citadel_crosshair_pip_opacity 0.5');
  expect(deadlockCmd).toContain('citadel_crosshair_dot_opacity 0.7');
});

test('CrosshairDemo updates presets, tabs, color swatches, and copies F7 commands', async () => {
  const user = userEvent.setup();
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: { writeText },
  });

  render(CrosshairDemo);

  expect(screen.getByRole('region', { name: 'Interactive Crosshair Studio' })).toBeTruthy();

  await user.click(screen.getByRole('button', { name: 'Crisp Dot' }));
  expect(screen.getByRole('button', { name: 'Crisp Dot' }).getAttribute('aria-pressed')).toBe(
    'true',
  );

  await user.click(screen.getByRole('tab', { name: 'Color' }));
  await user.click(screen.getByRole('button', { name: 'Crosshair color Cyan' }));

  await user.click(screen.getByRole('button', { name: 'Copy F7 command' }));
  expect(writeText).toHaveBeenCalledWith(expect.stringContaining('citadel_crosshair_color_r 0'));
  expect(writeText).toHaveBeenCalledWith(expect.stringContaining('citadel_crosshair_color_g 255'));
  expect(writeText).toHaveBeenCalledWith(expect.stringContaining('citadel_crosshair_color_b 255'));
  expect(screen.getByRole('button', { name: 'Copied F7 command' })).toBeTruthy();

  await user.click(screen.getByRole('button', { name: '4x' }));
  expect(screen.getByRole('button', { name: '4x' }).getAttribute('aria-pressed')).toBe('true');

  await user.click(screen.getByRole('button', { name: 'Reset' }));
  expect(screen.getByRole('button', { name: 'Shiv Default' }).getAttribute('aria-pressed')).toBe(
    'true',
  );
});

test('ThemePickerDemo live-previews on hover, restores on leave, and commits on click', async () => {
  const user = userEvent.setup();
  render(ThemePickerDemo);

  const grid = screen.getByRole('group', { name: 'Shiv themes' });
  const deadchapsBtn = screen.getByRole('button', { name: /Deadchaps/ });
  const complockBtn = screen.getByRole('button', { name: /CompLock/ });

  await fireEvent.pointerEnter(deadchapsBtn);
  expect(document.documentElement.dataset.theme).toBe('deadchaps');

  await fireEvent.pointerLeave(grid);
  expect(document.documentElement.dataset.theme).toBeUndefined();

  await user.click(complockBtn);
  expect(document.documentElement.dataset.theme).toBe('complock');
  expect(complockBtn.getAttribute('aria-pressed')).toBe('true');

  await user.click(screen.getByRole('button', { name: 'Light' }));
  expect(document.documentElement.dataset.mode).toBe('light');
  expect(screen.getByText('Paper slate & signal vermilion')).toBeTruthy();
});

test('mp1 share code codec round-trips v1.1 and decodes legacy flat codes with validation', async () => {
  const sample = INITIAL_DEMO_PROFILES[0];
  const doc = buildMp1Document(sample);
  expect(doc.format).toBe('mod-profile');
  expect(doc.schemaVersion).toBe('1.1');
  expect(doc.game.steamAppId).toBe(1422450);
  expect(doc.mods).toHaveLength(sample.mods.length);
  expect(doc.mods[0].source).toBe('complock');

  const code = await encodeMp1ShareCode(sample);
  expect(code.startsWith('mp1:')).toBe(true);

  const decoded = await decodeMp1ShareCode(code);
  expect(decoded.name).toBe(sample.name);
  expect(decoded.mods.map((m) => m.name)).toEqual(sample.mods.map((m) => m.name));
  expect(decoded.mods[0].source).toBe('complock');

  // Legacy flat JSON (uncompressed, uppercase MP1: prefix) matching migrate.rs
  const legacyJson = JSON.stringify({
    name: 'Legacy Pack',
    mods: [
      { remoteId: '543210', name: 'Legacy HUD', enabled: true },
      ['543211', 'sound', false],
    ],
  });
  const legacyB64 = btoa(legacyJson).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const legacyDecoded = await decodeMp1ShareCode(`MP1:${legacyB64}`);
  expect(legacyDecoded.name).toBe('Legacy Pack');
  expect(legacyDecoded.mods).toHaveLength(2);
  expect(legacyDecoded.mods[0].submissionId).toBe(543210);
  expect(legacyDecoded.mods[1].category).toBe('Audio');
  expect(legacyDecoded.mods[1].enabled).toBe(false);

  // Rejects invalid prefix and missing mod IDs
  await expect(decodeMp1ShareCode('invalid:abc')).rejects.toThrow(/mp1:/);
  const badModB64 = btoa(JSON.stringify({ name: 'Bad', mods: [{ name: 'No ID' }] }))
    .replace(/\+/g, '-')
    .replace(/\//g, '_')
    .replace(/=+$/, '');
  await expect(decodeMp1ShareCode(`mp1:${badModB64}`)).rejects.toThrow(/missing mod ID/i);
});

test('InteractiveStudio connects Catalog, Profiles, preserves Crosshair state, and updates pak slots', async () => {
  const user = userEvent.setup();
  render(InteractiveStudio);

  const search = screen.getByRole('searchbox', { name: 'Search mods' });
  await user.type(search, 'Abrams');
  expect(screen.getByText('Brass Bulwark Abrams')).toBeTruthy();
  expect(screen.queryByText('Noir Trench Haze')).toBeNull();

  const addBtn = screen.getByRole('button', { name: 'Add Brass Bulwark Abrams to profile' });
  await user.click(addBtn);
  expect(
    screen
      .getByRole('button', { name: 'Remove Brass Bulwark Abrams from profile' })
      .getAttribute('aria-pressed'),
  ).toBe('true');

  // Switch to Profiles and verify disabling a mod removes its pakNN badge
  await user.click(screen.getByRole('tab', { name: /Profiles/ }));
  const loadOrder = screen.getByRole('list', { name: 'Profile load order' });
  expect(within(loadOrder).getByText('Brass Bulwark Abrams')).toBeTruthy();
  expect(within(loadOrder).getByText('pak04')).toBeTruthy();

  await user.click(screen.getByRole('switch', { name: 'Toggle Brass Bulwark Abrams' }));
  expect(within(loadOrder).queryByText('pak04')).toBeNull();
  expect(within(loadOrder).getByText('Disabled')).toBeTruthy();

  // Customize Crosshair Studio, switch tabs away and back, verify state is preserved
  await user.click(screen.getByRole('tab', { name: 'Crosshair Studio' }));
  expect(screen.getByRole('region', { name: 'Interactive Crosshair Studio' })).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Crisp Dot' }));
  expect(screen.getByRole('button', { name: 'Crisp Dot' }).getAttribute('aria-pressed')).toBe(
    'true',
  );

  await user.click(screen.getByRole('tab', { name: 'Themes' }));
  expect(screen.getByRole('region', { name: 'Interactive Theme Picker' })).toBeTruthy();

  await user.click(screen.getByRole('tab', { name: 'Crosshair Studio' }));
  expect(screen.getByRole('button', { name: 'Crisp Dot' }).getAttribute('aria-pressed')).toBe(
    'true',
  );
});
