<script lang="ts">
  import CommandPalette from './lib/components/CommandPalette.svelte';
  import NeuralCanvas from './lib/components/NeuralCanvas.svelte';
  import NodeInspector from './lib/components/NodeInspector.svelte';
  import OnboardingModal from './lib/components/OnboardingModal.svelte';
  import RoiHud from './lib/components/RoiHud.svelte';
  import ThoughtBar from './lib/components/ThoughtBar.svelte';
  import { brainStore } from './lib/stores/brainStore.svelte';

  const activity = $derived(brainStore.agentActivity);

  function handleGlobalKeyDown(event: KeyboardEvent): void {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
      event.preventDefault();
      brainStore.toggleCommandPalette();
    }
  }
</script>

<svelte:window onkeydown={handleGlobalKeyDown} />

<div class="flex h-screen w-screen flex-col overflow-hidden bg-[#06080d] text-slate-100">
  <RoiHud />

  <main class="relative flex min-h-0 flex-1 overflow-hidden">
    <div class="relative min-w-0 flex-1">
      <NeuralCanvas />

      {#if activity}
        <div
          class="pointer-events-auto absolute right-4 top-14 z-20 flex max-w-sm items-start gap-2.5 rounded-xl border px-3.5 py-2.5 text-xs shadow-2xl backdrop-blur-md {activity.kind === 'contradiction'
            ? 'border-rose-500/45 bg-rose-950/75 text-rose-100'
            : activity.kind === 'commit'
              ? 'border-emerald-500/40 bg-[#0c101a]/92 text-emerald-100'
              : 'border-cyan-500/40 bg-[#0c101a]/92 text-cyan-100'}"
        >
          <span
            class="mt-1 h-2 w-2 shrink-0 animate-pulse rounded-full {activity.kind === 'contradiction'
              ? 'bg-rose-400'
              : activity.kind === 'commit'
                ? 'bg-emerald-400'
                : 'bg-cyan-400'}"
          ></span>
          <div class="min-w-0 flex-1">
            <p class="truncate font-semibold">{activity.title}</p>
            <p class="mt-0.5 text-[11px] opacity-85">{activity.detail}</p>
          </div>
          <button
            type="button"
            onclick={() => brainStore.dismissAgentActivity()}
            class="shrink-0 rounded px-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            title="Скрыть"
          >
            ×
          </button>
        </div>
      {/if}

      <ThoughtBar />
    </div>

    <NodeInspector />
  </main>

  <CommandPalette />
  <OnboardingModal
    open={brainStore.showOnboarding}
    onclose={() => brainStore.completeOnboarding()}
  />
</div>
