<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';
  import type { EdgeRelation, NodeType } from '../types/graph';

  const RELATIONS: EdgeRelation[] = [
    'relates_to',
    'part_of',
    'depends_on',
    'fixes',
    'derived_from',
    'contradicts',
  ];

  let query = $state('');
  let queryInputEl = $state<HTMLInputElement | null>(null);
  let showAddForm = $state(false);
  let newTitle = $state('');
  let newContent = $state('');
  let newType = $state<NodeType>('semantic');
  let linkToSelected = $state(false);
  let newRelation = $state<EdgeRelation>('relates_to');
  let lastSeenNonce = 0;

  $effect(() => {
    const nonce = brainStore.addFormRequestNonce;
    if (nonce > lastSeenNonce) {
      lastSeenNonce = nonce;
      showAddForm = true;
      linkToSelected = brainStore.addFormPreferLinked && Boolean(brainStore.selectedNode);
    }
  });

  async function handleRecall(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!query.trim()) {
      queryInputEl?.focus();
    }
    await brainStore.recallThoughts(query);
  }

  function openAddFromRecall(): void {
    newTitle = brainStore.lastRecallQuery || query.trim();
    newContent = '';
    linkToSelected = false;
    showAddForm = true;
  }

  async function handleCreateNode(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!newTitle.trim() && !newContent.trim()) return;
    const selectedId = brainStore.selectedNode?.id;
    await brainStore.createNode({
      title: newTitle.trim() || 'Новый нейрон',
      content: newContent.trim(),
      nodeType: newType,
      linkToId: linkToSelected && selectedId ? selectedId : undefined,
      relation: linkToSelected && selectedId ? newRelation : undefined,
    });
    newTitle = '';
    newContent = '';
    linkToSelected = false;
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
            <option value="core">Ядро (core)</option>
            <option value="semantic">Семантика (semantic)</option>
            <option value="episodic">Эпизоды (episodic)</option>
          </select>
        </div>
        <textarea
          rows={2}
          bind:value={newContent}
          placeholder="Факт, архитектурное решение, фикс бага или контекст (Markdown)..."
          class="w-full resize-none rounded-lg border border-slate-700/80 bg-[#06080d] px-3 py-2 text-xs text-slate-200 outline-none focus:border-cyan-400"
        ></textarea>

        <div class="flex flex-wrap items-center justify-between gap-2">
          {#if brainStore.selectedNode}
            <div class="flex items-center gap-2 text-[11px] text-slate-300">
              <label class="flex cursor-pointer items-center gap-1.5">
                <input
                  type="checkbox"
                  bind:checked={linkToSelected}
                  class="h-3.5 w-3.5 accent-cyan-400"
                />
                <span class="max-w-52 truncate">
                  Связать с «{brainStore.selectedNode.title}»
                </span>
              </label>
              {#if linkToSelected}
                <select
                  bind:value={newRelation}
                  class="rounded-md border border-slate-700/80 bg-[#06080d] px-1.5 py-0.5 text-[11px] text-cyan-300 outline-none"
                >
                  {#each RELATIONS as rel}
                    <option value={rel}>{rel}</option>
                  {/each}
                </select>
              {/if}
            </div>
          {:else}
            <span class="text-[11px] text-slate-500">
              Умное авто-связывание с похожими нейронами включено
            </span>
          {/if}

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
        </div>
      </form>
    {/if}

    {#if !showAddForm && (brainStore.recallStatusKind !== 'idle' || brainStore.lastCommitSummary)}
      <div class="flex flex-wrap items-center justify-center gap-2">
        {#if brainStore.recallStatusKind !== 'idle' && brainStore.lastRecallSummary}
          <div
            class="flex items-center gap-2 rounded-full border px-3 py-1 text-[11px] shadow-lg backdrop-blur-md {brainStore.recallStatusKind === 'error'
              ? 'border-rose-500/45 bg-rose-950/85 text-rose-200'
              : brainStore.recallStatusKind === 'empty'
                ? 'border-amber-500/40 bg-[#0c101a]/92 text-amber-200'
                : 'border-cyan-500/40 bg-[#0c101a]/92 text-cyan-200'}"
          >
            {#if brainStore.recallStatusKind === 'loading'}
              <span class="h-2 w-2 animate-pulse rounded-full bg-cyan-400"></span>
            {:else if brainStore.recallStatusKind === 'error'}
              <span class="h-2 w-2 rounded-full bg-rose-400"></span>
            {:else if brainStore.recallStatusKind === 'empty'}
              <span class="h-2 w-2 rounded-full bg-amber-400"></span>
            {:else}
              <span class="h-2 w-2 rounded-full bg-emerald-400"></span>
            {/if}
            <span>{brainStore.lastRecallSummary}</span>
            {#if brainStore.recallStatusKind === 'empty' && brainStore.lastRecallQuery}
              <button
                type="button"
                onclick={openAddFromRecall}
                class="rounded-full bg-amber-500/20 px-2 py-0.5 text-[10px] font-semibold text-amber-200 transition hover:bg-amber-500/30"
              >
                + Сохранить как нейрон
              </button>
            {/if}
            {#if brainStore.recallStatusKind !== 'loading'}
              <button
                type="button"
                onclick={() => brainStore.clearRecallHighlight()}
                class="rounded-full px-1.5 py-0.5 text-[10px] opacity-80 transition hover:bg-slate-800 hover:opacity-100"
                title="Сбросить результат и подсветку"
              >
                {brainStore.recallStatusKind === 'success' ? 'Сбросить' : '×'}
              </button>
            {/if}
          </div>
        {/if}

        {#if brainStore.lastCommitSummary}
          <p class="rounded-full border border-emerald-500/30 bg-[#0c101a]/90 px-3 py-1 text-[11px] text-emerald-300 backdrop-blur-md">
            {brainStore.lastCommitSummary}
          </p>
        {/if}
      </div>
    {/if}

    <form
      onsubmit={handleRecall}
      class="flex items-center gap-2 rounded-2xl border bg-[#0c101a]/90 p-2 shadow-2xl backdrop-blur-xl transition {brainStore.recallStatusKind === 'error'
        ? 'border-rose-500/60'
        : brainStore.isRecalling
          ? 'border-cyan-400/70'
          : 'border-slate-700/80'}"
    >
      <input
        bind:this={queryInputEl}
        type="text"
        bind:value={query}
        placeholder="Проверить ассоциацию (напр. sqlite, onnx, mcp, забывания)..."
        class="min-w-0 flex-1 bg-transparent px-3 py-1.5 text-sm text-slate-100 placeholder:text-slate-500 outline-none"
      />
      <input
        type="text"
        bind:value={brainStore.recallFocus}
        placeholder="Фокус (теги)"
        title="Рабочий фокус / теги задачи (напр. auth,db) для буста релевантных нейронов"
        class="hidden w-28 rounded-lg border border-slate-800 bg-[#06080d]/80 px-2 py-1 text-[11px] text-cyan-200 placeholder:text-slate-500 outline-none focus:border-cyan-500/60 sm:block"
      />
      {#if query.length > 0}
        <button
          type="button"
          onclick={() => {
            query = '';
            brainStore.clearRecallHighlight();
            queryInputEl?.focus();
          }}
          class="rounded-lg px-1.5 py-1 text-xs text-slate-400 transition hover:bg-slate-800 hover:text-slate-100"
          title="Очистить запрос"
        >
          ×
        </button>
      {/if}
      <button
        type="submit"
        disabled={brainStore.isRecalling}
        class="flex items-center gap-1.5 rounded-xl bg-cyan-500/20 px-3.5 py-1.5 text-xs font-semibold text-cyan-300 ring-1 ring-cyan-400/30 transition hover:bg-cyan-500/30 disabled:cursor-wait disabled:opacity-70"
      >
        {#if brainStore.isRecalling}
          <span class="h-2 w-2 animate-ping rounded-full bg-cyan-300"></span>
          Поиск...
        {:else}
          Recall
        {/if}
      </button>
      <button
        type="button"
        onclick={() => {
          linkToSelected = false;
          showAddForm = !showAddForm;
        }}
        class="rounded-xl bg-slate-800 px-3 py-1.5 text-xs font-semibold text-slate-200 transition hover:bg-slate-700"
      >
        + Нейрон
      </button>
    </form>
  </div>
</div>
