<script lang="ts">
  import { onMount } from 'svelte';
  import { initAgentBridge, teardownAgentBridge } from '../lib/agent';

  onMount(() => {
    initAgentBridge();
    return () => {
      teardownAgentBridge();
    };
  });
</script>
