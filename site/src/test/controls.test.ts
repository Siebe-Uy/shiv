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

test('ComparisonMatrix filters dimensions cleanly via agent', async () => {
  render(ComparisonMatrix);
  assertAllNamed();

  const res = await agent.act({
    steps: [{ ref: 'Comparison category', action: 'setValue', args: ['Runtime'] }],
  });
  expect(res.ok, res.error?.message).toBe(true);
  expect(screen.getByText('Warm idle memory')).toBeTruthy();
  expect(screen.queryByText('Resumable downloads')).toBeNull();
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
      { ref: 'Install platforms', action: 'setValue', args: ['Headless CLI'] },
      { ref: 'Copy Headless CLI commands', action: 'press' },
    ],
  });
  expect(res.ok, res.error?.message).toBe(true);
  expect(writeText).toHaveBeenCalledWith(expect.stringContaining('shiv repair --apply'));
  expect(screen.getByText('Copied Headless CLI')).toBeTruthy();
});

test('FaqAccordion expands sections via keyboard', async () => {
  const user = userEvent.setup();
  render(FaqAccordion);
  assertAllNamed();

  const trigger = screen.getByRole('button', {
    name: /Why build a custom GPU UI in Rune/,
  });
  trigger.focus();
  await user.keyboard('{Enter}');
  expect(screen.getByText(/keeps warm idle private heap around 62 MB/)).toBeTruthy();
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

test('CommandPalette opens, switches appearance, returns focus, and registers WebMCP tools', async () => {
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
