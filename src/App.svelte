<script lang="ts">
  import NeuralCanvas from './lib/components/NeuralCanvas.svelte';
  import NodeInspector from './lib/components/NodeInspector.svelte';
  import RoiHud from './lib/components/RoiHud.svelte';
  import ThoughtBar from './lib/components/ThoughtBar.svelte';
</script>

<div class="flex h-screen w-screen flex-col overflow-hidden bg-[#06080d] text-slate-100">
  <RoiHud />

  <main class="relative flex min-h-0 flex-1 overflow-hidden">
    <div class="relative min-w-0 flex-1">
      <NeuralCanvas />
      <ThoughtBar />
    </div>

    <NodeInspector />
  </main>
</div>
