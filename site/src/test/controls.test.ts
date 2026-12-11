import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { createAgent, registerTools } from '@ui-sdk/svelte/agent';
import { expect, test, vi } from 'vitest';
import CommandPalette from '../components/CommandPalette.svelte';
import ComparisonMatrix from '../components/ComparisonMatrix.svelte';
import FaqAccordion from '../components/FaqAccordion.svelte';
import InstallTabs from '../components/InstallTabs.svelte';
import ModeToggle from '../components/ModeToggle.svelte';

import { detectPlatform } from '../data/landing';

const agent = createAgent();

function assertAllNamed() {
  const components = agent
    .snapshot()
    .filter(
      (entry) =>
        !entry.offPage && entry.component !== 'more' && entry.component !== 'closed',
    );
  for (const entry of components) {
    expect(entry.label, `${entry.component} ${entry.ref} has no name`).toBeTruthy();
  }
  return components;
}

test('ComparisonMatrix shows honest gaps and filters categories via agent', async () => {
  render(ComparisonMatrix);
  assertAllNamed();

  expect(screen.getByText('Where Shiv is not good yet')).toBeTruthy();

  const res = await agent.act({
    steps: [{ ref: 'Comparison category', action: 'setValue', args: ['Modding'] }],
  });
  expect(res.ok, res.error?.message).toBe(true);
  expect(screen.getByText('Installing mods')).toBeTruthy();
  expect(screen.queryByText('Windows code signing')).toBeNull();
});

test('InstallTabs auto-detects OS, links direct downloads, and copies NixOS/CLI commands', async () => {
  expect(detectPlatform('Mozilla/5.0 (Windows NT 10.0; Win64; x64)', 'Win32')).toEqual({
    tab: 'windows',
    label: 'Windows',
  });
  expect(detectPlatform('Mozilla/5.0 (X11; Linux x86_64)', 'Linux x86_64')).toEqual({
    tab: 'linux',
    label: 'Linux',
  });
  expect(detectPlatform('Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0)', 'MacIntel')).toEqual({
    tab: 'source',
    label: 'macOS (build from source)',
  });

  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: { writeText },
  });
  Object.defineProperty(navigator, 'platform', {
    configurable: true,
    value: 'Win32',
  });

  render(InstallTabs, { props: { version: '0.22.0' } });
  assertAllNamed();

  expect(screen.getByText('Detected: Windows')).toBeTruthy();
  const winLink = screen.getByRole('link', { name: 'Download Installer (v0.22.0)' });
  expect(winLink.getAttribute('href')).toBe(
    'https://github.com/baxter-society/shiv/releases/download/v0.22.0/Shiv-0.22.0-x64-setup.exe',
  );

  const res = await agent.act({
    steps: [
      { ref: 'Install platforms', action: 'setValue', args: ['NixOS / Nix'] },
      { ref: 'Copy Declarative NixOS / Home Manager (flake.nix)', action: 'press' },
      { ref: 'Install platforms', action: 'setValue', args: ['CLI'] },
      { ref: 'Copy Repair broken mods after a game patch', action: 'press' },
    ],
  });
  expect(res.ok, res.error?.message).toBe(true);
  expect(writeText).toHaveBeenCalledWith(expect.stringContaining('shiv.packages.'));
  expect(writeText).toHaveBeenCalledWith(expect.stringContaining('baxter-society.cachix.org'));
  expect(writeText).toHaveBeenCalledWith('shiv repair --apply');
  expect(
    screen.getByRole('button', { name: 'Copied Repair broken mods after a game patch' }),
  ).toBeTruthy();
  expect(screen.getAllByText(/programs\.appimage/).length).toBeGreaterThan(0);
});

test('FaqAccordion expands and collapses sections via click and keyboard', async () => {
  const user = userEvent.setup();
  render(FaqAccordion);
  assertAllNamed();

  expect(screen.getByText(/first-class Linux support/)).toBeTruthy();

  const smartScreenTrigger = screen.getByRole('button', {
    name: /Why does Windows SmartScreen warn/,
  });
  await user.click(smartScreenTrigger);
  expect(screen.getByText(/Authenticode-signed yet/)).toBeTruthy();

  await user.click(smartScreenTrigger);
  expect(smartScreenTrigger.getAttribute('aria-expanded')).toBe('false');

  const steamTrigger = screen.getByRole('button', {
    name: /Do I need to launch Deadlock through Shiv/,
  });
  steamTrigger.focus();
  await user.keyboard('{Enter}');
  expect(steamTrigger.getAttribute('aria-expanded')).toBe('true');
});

test('ModeToggle switches document color mode', async () => {
  render(ModeToggle);
  assertAllNamed();

  const res = await agent.act({
    steps: [{ ref: 'Color mode', action: 'setValue', args: ['Light'] }],
  });
  expect(res.ok, res.error?.message).toBe(true);
  expect(document.documentElement.dataset.mode).toBe('light');
});

test('CommandPalette opens, returns focus, and registers WebMCP tools', async () => {
  const user = userEvent.setup();
  render(CommandPalette, {
    props: {
      homeHref: '/shiv/',
      releaseUrl: 'https://github.com/baxter-society/shiv/releases/latest',
      repoUrl: 'https://github.com/baxter-society/shiv',
      docs: [{ title: 'Features', href: '/shiv/docs/features/', section: 'Overview' }],
    },
  });
  assertAllNamed();

  const tools = new Map<string, { execute: (input: object) => unknown }>();
  Object.assign(document, {
    modelContext: {
      registerTool: async (tool: {
        name: string;
        execute: (input: object) => unknown;
      }) => {
        tools.set(tool.name, tool);
      },
    },
  });
  const unregister = registerTools(agent, { allow: () => true });
  expect(await tools.get('snapshot')!.execute({})).toBeInstanceOf(Array);
  unregister();

  const trigger = screen.getByRole('button', { name: 'Open quick navigation' });
  await user.click(trigger);
  expect(screen.getByRole('heading', { name: 'Quick navigation' })).toBeTruthy();

  const closeBtn = screen.getByRole('button', { name: 'Close quick navigation' });
  await user.click(closeBtn);
  expect(document.activeElement).toBe(trigger);
});
