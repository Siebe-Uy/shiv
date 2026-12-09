import { createAgent, registerTools } from '@ui-sdk/svelte/agent';

type AgentInstance = ReturnType<typeof createAgent>;

let sharedAgent: AgentInstance | null = null;
let unregisterWebMcp: (() => void) | null = null;

export function initAgentBridge(): AgentInstance {
  if (!sharedAgent) {
    sharedAgent = createAgent({
      allow: (step) => !step.confirm,
    });
  }
  if (!unregisterWebMcp && typeof document !== 'undefined') {
    unregisterWebMcp = registerTools(sharedAgent, {
      allow: (step) => !step.confirm,
    });
  }
  if (typeof window !== 'undefined') {
    (window as Window & { __shivAgent?: AgentInstance }).__shivAgent = sharedAgent;
  }
  return sharedAgent;
}

export function teardownAgentBridge(): void {
  if (unregisterWebMcp) {
    unregisterWebMcp();
    unregisterWebMcp = null;
  }
}
