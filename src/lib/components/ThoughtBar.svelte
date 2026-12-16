<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';
  import type { NodeType } from '../types/graph';

  let query = $state('');
  let showAddForm = $state(false);
  let newTitle = $state('');
  let newContent = $state('');
  let newType = $state<NodeType>('semantic');

  async function handleRecall(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    await brainStore.recallThoughts(query);
  }

  async function handleCreateNode(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!newTitle.trim() && !newContent.trim()) return;
    await brainStore.createNode({
      title: newTitle.trim() || 'Новый нейрон',
      content: newContent.trim(),
      nodeType: newType,
    });
    newTitle = '';
    newContent = '';
    showAddForm = false;
  }
</script>

<div class="pointer-events-none absolute inset-x-0 bottom-4 z-20 flex flex-col items-center px-4">
  <div class="pointer-events-auto w-full max-w-2xl space-y-2">
    {#if showAddForm}
      <form
        onsubmit={handleCreateNode}
        class="rounded-2xl border border-slate-700/80 bg-[#0c101a]/95 p-3 shadow-2xl backdrop-blur-xl space-y-2.5"
      >
        <div class="flex items-center gap-2">
          <input
            type="text"
            bind:value={newTitle}
            placeholder="Заголовок нейрона..."
            class="flex-1 rounded-lg border border-slate-700/80 bg-[#06080d] px-3 py-1.5 text-xs text-slate-100 outline-none focus:border-cyan-400"
          />
          <select
            bind:value={newType}
            class="rounded-lg border border-slate-700/80 bg-[#06080d] px-2.5 py-1.5 text-xs text-slate-200 outline-none focus:border-cyan-400"
          >
            <option value="core">core</option>
            <option value="semantic">semantic</option>
            <option value="episodic">episodic</option>
          </select>
        </div>
        <textarea
          rows={2}
          bind:value={newContent}
          placeholder="Факт, архитектурное решение или контекст (Markdown)..."
          class="w-full resize-none rounded-lg border border-slate-700/80 bg-[#06080d] px-3 py-2 text-xs text-slate-200 outline-none focus:border-cyan-400"
        ></textarea>
        <div class="flex justify-end gap-2">
          <button
            type="button"
            onclick={() => (showAddForm = false)}
            class="rounded-lg px-3 py-1 text-xs text-slate-400 hover:bg-slate-800 hover:text-slate-200"
          >
            Отмена
          </button>
          <button
            type="submit"
            class="rounded-lg bg-cyan-500 px-3.5 py-1 text-xs font-semibold text-slate-950 transition hover:bg-cyan-400"
          >
            Сохранить нейрон
          </button>
        </div>
      </form>
    {/if}

    <form
      onsubmit={handleRecall}
      class="flex items-center gap-2 rounded-2xl border border-slate-700/80 bg-[#0c101a]/90 p-2 shadow-2xl backdrop-blur-xl"
    >
      <input
        type="text"
        bind:value={query}
        placeholder="Проверить ассоциацию (напр. sqlite, onnx, mcp, забывания)..."
        class="min-w-0 flex-1 bg-transparent px-3 py-1.5 text-sm text-slate-100 placeholder:text-slate-500 outline-none"
      />
      {#if brainStore.lastRecallSummary}
        <span class="hidden text-[11px] text-cyan-300/90 sm:inline">
          {brainStore.lastRecallSummary}
        </span>
      {/if}
      <button
        type="submit"
        class="rounded-xl bg-cyan-500/20 px-3.5 py-1.5 text-xs font-semibold text-cyan-300 ring-1 ring-cyan-400/30 transition hover:bg-cyan-500/30"
      >
        Recall
      </button>
      <button
        type="button"
        onclick={() => (showAddForm = !showAddForm)}
        class="rounded-xl bg-slate-800 px-3 py-1.5 text-xs font-semibold text-slate-200 transition hover:bg-slate-700"
      >
        + Нейрон
      </button>
    </form>
  </div>
</div>
