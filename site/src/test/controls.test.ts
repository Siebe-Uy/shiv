import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { createAgent, registerTools } from '@ui-sdk/svelte/agent';
import { expect, test, vi } from 'vitest';
import CommandPalette from '../components/CommandPalette.svelte';
import ComparisonMatrix from '../components/ComparisonMatrix.svelte';
import FaqAccordion from '../components/FaqAccordion.svelte';
import InstallTabs from '../components/InstallTabs.svelte';
import ModeToggle from '../components/ModeToggle.svelte';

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

test('InstallTabs switches platforms and copies commands', async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', {
    configurable: true,
    value: { writeText },
  });

  render(InstallTabs, { props: { version: '0.21.0' } });
  assertAllNamed();

  const res = await agent.act({
    steps: [
      { ref: 'Install platforms', action: 'setValue', args: ['CLI'] },
      { ref: 'Copy CLI commands', action: 'press' },
    ],
  });
  expect(res.ok, res.error?.message).toBe(true);
  expect(writeText).toHaveBeenCalledWith(expect.stringContaining('shiv repair --apply'));
  expect(screen.getByText('Copied CLI')).toBeTruthy();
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
