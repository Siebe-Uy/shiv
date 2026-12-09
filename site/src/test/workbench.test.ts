import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { createAgent } from '@ui-sdk/svelte/agent';
import { expect, test } from 'vitest';
import ShivWorkbench from '../components/ShivWorkbench.svelte';

const agent = createAgent();

test('agent can discover and drive ShivWorkbench controls', async () => {
  render(ShivWorkbench);

  const components = agent
    .snapshot()
    .filter(
      (entry) =>
        !entry.offPage && entry.component !== 'more' && entry.component !== 'closed',
    );

  for (const entry of components) {
    expect(entry.label, `${entry.component} ${entry.ref} has no name`).toBeTruthy();
  }

  const labels = components.map((entry) => entry.label);
  for (const expected of [
    'Shiv workbench views',
    'App theme preset',
    'Sync page theme',
    'Search catalog',
    'Mod category',
  ]) {
    expect(labels, `${expected} is missing from snapshot`).toContain(expected);
  }

  const searchRes = await agent.act({
    steps: [
      { ref: 'Search catalog', action: 'setValue', args: ['Haze'] },
      { ref: 'Mod category', action: 'setValue', args: ['Skins'] },
    ],
  });
  expect(searchRes.ok, searchRes.error?.message).toBe(true);
  expect(screen.getByText('Amber Veil Haze Recolor')).toBeTruthy();
  expect(screen.queryByText('CompLock Clean HUD++')).toBeNull();

  const shardsRes = await agent.act({
    steps: [
      { ref: 'Shiv workbench views', action: 'setValue', args: ['Overflow and conflicts'] },
    ],
  });
  expect(shardsRes.ok, shardsRes.error?.message).toBe(true);
  expect(screen.getByText('990-pak overflow shards')).toBeTruthy();

  const conflictRes = await agent.act({
    steps: [
      {
        ref: 'Priority winner for minimap texture',
        action: 'setValue',
        args: ['High-Contrast Lane Minimap'],
      },
    ],
  });
  expect(conflictRes.ok, conflictRes.error?.message).toBe(true);
  expect(
    screen.getByText(/Keeps lane icons crisp while disabling the overlapping HUD copy/),
  ).toBeTruthy();

  const repairRes = await agent.act({
    steps: [
      { ref: 'Shiv workbench views', action: 'setValue', args: ['Patch repair'] },
      { ref: 'Vanilla mode', action: 'toggle' },
      { ref: 'App theme preset', action: 'setValue', args: ['CompLock'] },
    ],
  });
  expect(repairRes.ok, repairRes.error?.message).toBe(true);
  expect(screen.getByText('Mod citadel/addons_disabled (Vanilla mode active)')).toBeTruthy();
  expect(document.documentElement.dataset.theme).toBe('complock');
});

test('keyboard interaction switches tabs and sync switch cleanly', async () => {
  const user = userEvent.setup();
  render(ShivWorkbench);

  const catalogTab = screen.getByRole('tab', { name: 'Catalog search' });
  catalogTab.focus();
  await user.keyboard('{ArrowRight}');
  expect(screen.getByText('990-pak overflow shards')).toBeTruthy();

  const syncSwitch = screen.getByRole('switch', { name: 'Sync page theme' });
  expect(syncSwitch.getAttribute('aria-checked')).toBe('true');
  syncSwitch.focus();
  await user.keyboard(' ');
  expect(syncSwitch.getAttribute('aria-checked')).toBe('false');
});
