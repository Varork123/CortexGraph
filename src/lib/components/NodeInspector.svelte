<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';
  import type { EdgeRelation, NodeRevisionRecord, NodeType } from '../types/graph';
  import { renderNoteMarkdown } from '../utils/markdown';

  const NODE_TYPES: Array<{ id: NodeType; label: string }> = [
    { id: 'core', label: 'Ядро (core)' },
    { id: 'semantic', label: 'Семантика (semantic)' },
    { id: 'episodic', label: 'Эпизоды (episodic)' },
    { id: 'archive', label: 'Архив (archive)' },
  ];

  const LAYER_BADGE: Record<NodeType, string> = {
    core: 'Ядро',
    semantic: 'Семантика',
    episodic: 'Эпизод',
    archive: 'Архив',
  };

  const RELATIONS: Array<{ id: EdgeRelation; label: string }> = [
    { id: 'relates_to', label: 'связан с (relates_to)' },
    { id: 'part_of', label: 'часть (part_of)' },
    { id: 'depends_on', label: 'зависит от (depends_on)' },
    { id: 'fixes', label: 'исправляет (fixes)' },
    { id: 'derived_from', label: 'выведен из (derived_from)' },
    { id: 'contradicts', label: 'противоречит (contradicts)' },
  ];

  let linkTargetId = $state('');
  let linkRelation = $state<EdgeRelation>('relates_to');
  let revisions = $state<NodeRevisionRecord[]>([]);
  let viewMode = $state<'read' | 'edit'>('read');
  let confirmDelete = $state(false);
  let verifyingFile = $state(false);

  // Local buffered editor fields with 380ms debounce so typing doesn't spam SQLite/embeddings
  let draftNodeId = $state<string | null>(null);
  let draftTitle = $state('');
  let draftContent = $state('');
  let draftFilePath = $state('');
  let draftTags = $state('');
  let saveTimer: ReturnType<typeof setTimeout> | null = null;

  const node = $derived(brainStore.selectedNode);
  const renderedMarkdown = $derived(
    node ? renderNoteMarkdown(draftNodeId === node.id ? draftContent : node.content) : ''
  );

  const staleEntry = $derived.by(() => {
    if (!node || !brainStore.brainHealth) return null;
    return brainStore.brainHealth.staleFiles.find((f) => f.nodeId === node.id) ?? null;
  });

  function flushDraftNow(): void {
    if (saveTimer) {
      clearTimeout(saveTimer);
      saveTimer = null;
    }
    if (!draftNodeId) return;
    const current = brainStore.nodes.find((n) => n.id === draftNodeId);
    if (!current) return;

    const patch: {
      title?: string;
      content?: string;
      filePath?: string;
      tags?: string;
    } = {};
    if (draftTitle !== current.title) patch.title = draftTitle;
    if (draftContent !== current.content) patch.content = draftContent;
    if (draftFilePath !== (current.filePath ?? '')) patch.filePath = draftFilePath;
    if (draftTags !== (current.tags ?? '')) patch.tags = draftTags;

    if (Object.keys(patch).length > 0) {
      void brainStore.updateNode(draftNodeId, patch);
    }
  }

  function scheduleDraftSave(): void {
    if (saveTimer) clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      flushDraftNow();
    }, 380);
  }

  $effect(() => {
    const current = node;
    const currentId = current?.id ?? null;
    if (currentId !== draftNodeId) {
      flushDraftNow();
      draftNodeId = currentId;
      draftTitle = current?.title ?? '';
      draftContent = current?.content ?? '';
      draftFilePath = current?.filePath ?? '';
      draftTags = current?.tags ?? '';
      confirmDelete = false;
    } else if (current && saveTimer === null) {
      // Sync external MCP/backend updates if user isn't actively typing
      draftTitle = current.title;
      draftContent = current.content;
      draftFilePath = current.filePath ?? '';
      draftTags = current.tags ?? '';
    }
  });

  $effect(() => {
    const currentId = node?.id;
    const activeBrain = brainStore.activeBrainPath;
    const nodeCount = brainStore.nodes.length;
    if (!currentId) {
      revisions = [];
      return;
    }
    void brainStore.getNodeRevisions(currentId).then((items) => {
      if (
        brainStore.selectedNodeId === currentId &&
        brainStore.activeBrainPath === activeBrain &&
        brainStore.nodes.length === nodeCount
      ) {
        revisions = items;
      }
    });
  });

  const connectedEdges = $derived.by(() => {
    if (!node) return [];
    return brainStore.edges
      .filter((e) => e.sourceId === node.id || e.targetId === node.id)
      .map((edge) => {
        const peerId = edge.sourceId === node.id ? edge.targetId : edge.sourceId;
        const peer = brainStore.nodes.find((n) => n.id === peerId);
        return {
          edge,
          peerId,
          peerTitle: peer?.title ?? peerId,
          direction: edge.sourceId === node.id ? '→' : '←',
        };
      });
  });

  const linkableNodes = $derived.by(() => {
    if (!node) return [];
    return brainStore.nodes.filter((n) => n.id !== node.id);
  });

  const quickLinkSuggestions = $derived.by(() => {
    if (!node) return [];
    const connectedIds = new Set(connectedEdges.map((c) => c.peerId));
    return brainStore.nodes
      .filter((n) => n.id !== node.id && !connectedIds.has(n.id) && n.nodeType !== 'archive')
      .slice(0, 3);
  });

  function handleAddLink(): void {
    if (!node || !linkTargetId) return;
    void brainStore.linkNodes(node.id, linkTargetId, linkRelation);
    linkTargetId = '';
  }

  async function handleVerifyFile(id: string): Promise<void> {
    verifyingFile = true;
    try {
      await brainStore.verifyNodeFile(id);
    } finally {
      verifyingFile = false;
    }
  }

  function handleMarkdownClick(event: MouseEvent): void {
    const targetEl = event.target as HTMLElement | null;
    const wikiBtn = targetEl?.closest<HTMLElement>('[data-wikilink]');
    if (!wikiBtn) return;
    const rawTarget = wikiBtn.dataset.wikilink;
    if (!rawTarget) return;
    const resolved = brainStore.resolveWikilink(rawTarget);
    if (resolved) {
      if (brainStore.layerFilter !== 'all' && brainStore.layerFilter !== resolved.nodeType) {
        brainStore.setLayerFilter('all');
      }
      brainStore.selectNode(resolved.id);
    } else {
      brainStore.setCanvasSearch(rawTarget);
    }
  }
</script>

<aside
  class="flex h-full w-88 shrink-0 flex-col border-l border-slate-800/80 bg-[#0c101a]/95 text-slate-100 backdrop-blur-md"
>
  {#if node}
    <div class="shrink-0 space-y-2.5 border-b border-slate-800/80 bg-[#0c101a] px-4 py-3">
      <div class="flex items-center justify-between gap-2">
        <div class="min-w-0">
          <p class="text-[11px] font-medium tracking-wider text-cyan-400 uppercase">Инспектор нейрона</p>
          <p class="truncate font-mono text-[11px] text-slate-400">{node.id}</p>
        </div>
        <div class="flex shrink-0 items-center gap-1.5">
          <div class="flex rounded-lg border border-slate-800 bg-[#06080d] p-0.5 text-[10px]">
            <button
              type="button"
              onclick={() => {
                flushDraftNow();
                viewMode = 'read';
              }}
              class="rounded-md px-2 py-0.5 font-medium transition {viewMode === 'read'
                ? 'bg-cyan-500/20 text-cyan-200'
                : 'text-slate-400 hover:text-slate-200'}"
            >
              Чтение
            </button>
            <button
              type="button"
              onclick={() => (viewMode = 'edit')}
              class="rounded-md px-2 py-0.5 font-medium transition {viewMode === 'edit'
                ? 'bg-cyan-500/20 text-cyan-200'
                : 'text-slate-400 hover:text-slate-200'}"
            >
              Правка
            </button>
          </div>
          <button
            type="button"
            onclick={() => {
              flushDraftNow();
              brainStore.selectNode(null);
            }}
            class="rounded-md px-2 py-1 text-xs text-slate-400 transition hover:bg-slate-800 hover:text-slate-100"
          >
            Закрыть
          </button>
        </div>
      </div>

      <div class="flex items-start justify-between gap-2 border-t border-slate-800/60 pt-2.5">
        <h2
          class="min-w-0 flex-1 text-sm font-semibold leading-snug text-slate-50"
          title={node.title}
        >
          {node.title}
        </h2>
        <span
          class="shrink-0 rounded-md px-2 py-0.5 font-mono text-[10px] {node.nodeType === 'core'
            ? 'bg-cyan-500/15 text-cyan-300 ring-1 ring-cyan-500/30'
            : node.nodeType === 'semantic'
              ? 'bg-indigo-500/15 text-indigo-300 ring-1 ring-indigo-500/30'
              : node.nodeType === 'episodic'
                ? 'bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/30'
                : 'bg-slate-800 text-slate-400'}"
        >
          {LAYER_BADGE[node.nodeType]}{node.pinned ? ' · закреплён' : ''}
        </span>
      </div>
    </div>

    <div class="flex-1 space-y-4 overflow-y-auto p-4">
      {#if viewMode === 'edit'}
        <label class="block space-y-1">
          <span class="text-xs font-medium text-slate-300">Заголовок</span>
          <input
            type="text"
            bind:value={draftTitle}
            oninput={scheduleDraftSave}
            onblur={flushDraftNow}
            class="w-full rounded-lg border border-slate-700/80 bg-[#06080d] px-3 py-1.5 text-sm text-slate-100 outline-none focus:border-cyan-400"
          />
        </label>

        <div class="grid grid-cols-2 gap-3">
          <label class="block space-y-1">
            <span class="text-xs font-medium text-slate-300">Слой памяти</span>
            <select
              value={node.nodeType}
              onchange={(e) =>
                brainStore.updateNode(node.id, { nodeType: e.currentTarget.value as NodeType })}
              class="w-full rounded-lg border border-slate-700/80 bg-[#06080d] px-2.5 py-1.5 text-xs text-slate-100 outline-none focus:border-cyan-400"
            >
              {#each NODE_TYPES as typeOption}
                <option value={typeOption.id}>{typeOption.label}</option>
              {/each}
            </select>
          </label>

          <div class="flex flex-col justify-end">
            <label
              class="flex cursor-pointer items-center justify-between rounded-lg border border-slate-700/80 bg-[#06080d] px-3 py-1.5 text-xs text-slate-200"
            >
              <span>Закреплён</span>
              <input
                type="checkbox"
                checked={node.pinned}
                onchange={(e) => brainStore.updateNode(node.id, { pinned: e.currentTarget.checked })}
                class="h-4 w-4 accent-cyan-400"
              />
            </label>
          </div>
        </div>

        <div class="grid grid-cols-2 gap-2">
          <label class="block space-y-1">
            <span class="text-[11px] font-medium text-slate-400">Файл проекта</span>
            <input
              type="text"
              bind:value={draftFilePath}
              oninput={scheduleDraftSave}
              onblur={flushDraftNow}
              placeholder="src/..."
              class="w-full rounded-lg border border-slate-700/80 bg-[#06080d] px-2.5 py-1 font-mono text-[11px] text-slate-200 outline-none focus:border-cyan-400"
            />
          </label>
          <label class="block space-y-1">
            <span class="text-[11px] font-medium text-slate-400">Теги задачи</span>
            <input
              type="text"
              bind:value={draftTags}
              oninput={scheduleDraftSave}
              onblur={flushDraftNow}
              placeholder="auth,db,api"
              class="w-full rounded-lg border border-slate-700/80 bg-[#06080d] px-2.5 py-1 font-mono text-[11px] text-slate-200 outline-none focus:border-cyan-400"
            />
          </label>
        </div>
      {/if}

      <!-- Retention & Plasticity metrics -->
      <div class="rounded-xl border border-slate-800 bg-[#06080d]/80 p-3 space-y-2">
        <div class="flex items-center justify-between text-xs">
          <span class="text-slate-400">Удержанность памяти</span>
          <span class="font-mono text-cyan-300">{Math.round(node.retention * 100)}%</span>
        </div>
        <div class="h-1.5 w-full overflow-hidden rounded-full bg-slate-800">
          <div
            class="h-full rounded-full bg-gradient-to-r from-indigo-500 to-cyan-400 transition-all"
            style="width: {Math.round(node.retention * 100)}%"
          ></div>
        </div>
        <div class="flex items-center justify-between pt-1 text-[11px] text-slate-400">
          <span>Сила S: <strong class="text-slate-200">{node.strength.toFixed(1)}</strong></span>
          <span>Обращений: <strong class="text-slate-200">{node.accessCount}</strong></span>
          <span>~{node.tokenEstimate} ток.</span>
        </div>
      </div>

      <!-- File Grounding & Freshness Status -->
      {#if node.filePath}
        <div
          class="rounded-xl border p-2.5 text-[11px] {staleEntry
            ? 'border-amber-500/40 bg-amber-950/20'
            : 'border-slate-800 bg-[#06080d]/75'}"
        >
          <div class="flex items-center justify-between gap-2">
            <span class="font-medium {staleEntry ? 'text-amber-200' : 'text-slate-300'}">
              {staleEntry
                ? staleEntry.status === 'missing'
                  ? 'Привязанный файл не найден'
                  : 'Файл изменён на диске (возможно устарел)'
                : 'Привязка к файлу актуальна'}
            </span>
            {#if staleEntry && staleEntry.status === 'stale'}
              <button
                type="button"
                disabled={verifyingFile}
                onclick={() => handleVerifyFile(node.id)}
                class="shrink-0 rounded bg-amber-500/20 px-2 py-0.5 text-[10px] font-semibold text-amber-200 hover:bg-amber-500/30"
              >
                {verifyingFile ? '...' : 'Обновить хэш'}
              </button>
            {/if}
          </div>
          <p class="mt-1 truncate font-mono text-[10px] text-slate-400" title={node.filePath}>
            {node.filePath}
          </p>
        </div>
      {/if}

      {#if viewMode === 'read'}
        <div class="space-y-1.5">
          <div class="flex items-center justify-between">
            <span class="text-xs font-medium text-slate-300">Заметка (Markdown)</span>
            <button
              type="button"
              onclick={() => (viewMode = 'edit')}
              class="text-[10px] text-cyan-400 hover:text-cyan-200"
            >
              Редактировать
            </button>
          </div>
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <!-- svelte-ignore a11y_no_static_element_interactions -->
          <div
            onclick={handleMarkdownClick}
            ondblclick={() => (viewMode = 'edit')}
            class="rounded-xl border border-slate-800/90 bg-[#06080d]/85 p-3 leading-relaxed"
          >
            {@html renderedMarkdown}
          </div>
        </div>
      {:else}
        <label class="block space-y-1">
          <span class="text-xs font-medium text-slate-300">Содержимое памяти (Markdown)</span>
          <textarea
            rows={8}
            bind:value={draftContent}
            oninput={scheduleDraftSave}
            onblur={flushDraftNow}
            class="w-full resize-y rounded-lg border border-slate-700/80 bg-[#06080d] p-3 font-mono text-xs leading-relaxed text-slate-200 outline-none focus:border-cyan-400"
          ></textarea>
        </label>
      {/if}

      <!-- Synapses -->
      <div class="space-y-2">
        <div class="flex flex-wrap items-center justify-between gap-1.5">
          <span class="text-xs font-medium text-slate-300">Синапсы ({connectedEdges.length})</span>
          <div class="flex items-center gap-1">
            {#if linkableNodes.length > 0}
              <button
                type="button"
                onclick={() => brainStore.startCanvasLink(node.id, linkRelation)}
                class="rounded-md bg-cyan-500/15 px-2 py-0.5 text-[10px] font-medium text-cyan-300 ring-1 ring-cyan-500/30 transition hover:bg-cyan-500/25"
                title="Выберите второй узел на графе в один клик"
              >
                {brainStore.linkingFromNodeId === node.id ? 'Выберите узел...' : 'Связать кликом'}
              </button>
            {/if}
            <button
              type="button"
              onclick={() => brainStore.requestAddNeuronForm(true)}
              class="rounded-md bg-slate-800 px-2 py-0.5 text-[10px] font-medium text-slate-200 transition hover:bg-slate-700"
              title="Создать новый нейрон, сразу привязанный к этому"
            >
              + Связанный
            </button>
          </div>
        </div>

        {#if connectedEdges.length > 0}
          <ul class="space-y-1.5">
            {#each connectedEdges as item}
              <li
                class="flex items-center justify-between gap-2 rounded-lg border px-2.5 py-1.5 text-xs {item.edge.relation === 'contradicts'
                  ? 'border-rose-500/40 bg-rose-950/20'
                  : 'border-slate-800/90 bg-[#06080d]/70'}"
              >
                <button
                  type="button"
                  onclick={() => brainStore.selectNode(item.peerId)}
                  class="min-w-0 flex-1 truncate text-left text-slate-200 hover:text-cyan-300"
                >
                  <span
                    class="mr-1 {item.edge.relation === 'contradicts'
                      ? 'text-rose-400'
                      : 'text-cyan-400'}"
                  >
                    {item.direction}
                  </span>
                  {item.peerTitle}
                </button>
                <span class="shrink-0 font-mono text-[10px] text-slate-400">
                  {item.edge.relation} ({item.edge.weight.toFixed(2)})
                </span>
                <button
                  type="button"
                  onclick={() =>
                    brainStore.unlinkEdge(item.edge.sourceId, item.edge.targetId, item.edge.relation)}
                  class="shrink-0 rounded px-1 text-slate-500 hover:bg-rose-500/15 hover:text-rose-300"
                  title="Удалить связь"
                >
                  ×
                </button>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="text-xs text-slate-500">Нет активных синапсов.</p>
        {/if}

        {#if linkableNodes.length > 0}
          <div class="space-y-1.5 pt-1">
            <select
              bind:value={linkTargetId}
              class="w-full rounded-lg border border-slate-700/80 bg-[#06080d] px-2.5 py-1.5 text-xs text-slate-200 outline-none focus:border-cyan-400"
            >
              <option value="">Связать с нейроном...</option>
              {#each linkableNodes as candidate}
                <option value={candidate.id}>{candidate.title}</option>
              {/each}
            </select>
            <div class="flex items-center gap-1.5">
              <select
                bind:value={linkRelation}
                class="min-w-0 flex-1 rounded-lg border border-slate-700/80 bg-[#06080d] px-2.5 py-1.5 text-xs text-slate-300 outline-none focus:border-cyan-400"
              >
                {#each RELATIONS as rel}
                  <option value={rel.id}>{rel.label}</option>
                {/each}
              </select>
              <button
                type="button"
                onclick={handleAddLink}
                disabled={!linkTargetId}
                class="shrink-0 rounded-lg bg-slate-800 px-3 py-1.5 text-xs font-medium text-cyan-300 transition hover:bg-slate-700 disabled:opacity-40"
                title="Добавить связь"
              >
                + Связать
              </button>
            </div>
          </div>
        {/if}

        {#if quickLinkSuggestions.length > 0}
          <div class="flex flex-wrap items-center gap-1 pt-0.5">
            <span class="text-[10px] text-slate-500">Быстро связать:</span>
            {#each quickLinkSuggestions as candidate}
              <button
                type="button"
                onclick={() => brainStore.linkNodes(node.id, candidate.id, linkRelation)}
                class="max-w-36 truncate rounded-md border border-slate-800 bg-[#06080d] px-1.5 py-0.5 text-[10px] text-slate-300 transition hover:border-cyan-500/40 hover:text-cyan-200"
                title="Связать с «{candidate.title}» ({linkRelation})"
              >
                + {candidate.title}
              </button>
            {/each}
          </div>
        {/if}
      </div>

      <!-- Version / Contradiction Revisions History -->
      {#if revisions.length > 0}
        <div class="space-y-1.5 border-t border-slate-800/80 pt-3">
          <p class="text-xs font-medium text-rose-300">
            История уточнений и конфликтов ({revisions.length})
          </p>
          <ul class="space-y-1.5">
            {#each revisions as rev}
              <li class="rounded-lg border border-rose-500/30 bg-rose-950/15 p-2 text-[11px]">
                <p class="font-medium text-rose-200">{rev.reason}</p>
                <p class="mt-0.5 text-slate-400">
                  Исходный узел:
                  <button
                    type="button"
                    onclick={() => brainStore.selectNode(rev.nodeId)}
                    class="underline hover:text-cyan-300"
                  >
                    {rev.previousTitle}
                  </button>
                  →
                  <button
                    type="button"
                    onclick={() => brainStore.selectNode(rev.supersededById)}
                    class="underline hover:text-cyan-300"
                  >
                    {rev.supersededById}
                  </button>
                </p>
              </li>
            {/each}
          </ul>
        </div>
      {/if}
    </div>

    <div class="flex items-center gap-2 border-t border-slate-800/80 p-3">
      <button
        type="button"
        onclick={() => brainStore.reinforceNode(node.id)}
        class="flex-1 rounded-lg bg-cyan-500/15 px-3 py-2 text-xs font-semibold text-cyan-300 ring-1 ring-cyan-500/30 transition hover:bg-cyan-500/25"
      >
        Подкрепить
      </button>
      {#if !confirmDelete}
        <button
          type="button"
          onclick={() => (confirmDelete = true)}
          class="rounded-lg bg-rose-500/10 px-3 py-2 text-xs font-semibold text-rose-300 ring-1 ring-rose-500/30 transition hover:bg-rose-500/20"
        >
          Удалить
        </button>
      {:else}
        <button
          type="button"
          onclick={() => {
            confirmDelete = false;
            void brainStore.deleteNode(node.id);
          }}
          class="rounded-lg bg-rose-500 px-3 py-2 text-xs font-semibold text-white transition hover:bg-rose-400"
        >
          Точно?
        </button>
        <button
          type="button"
          onclick={() => (confirmDelete = false)}
          class="rounded-lg px-2 py-2 text-xs text-slate-400 hover:bg-slate-800"
        >
          Отмена
        </button>
      {/if}
    </div>
  {:else}
    <div class="flex h-full flex-col items-center justify-center p-6 text-center text-slate-400">
      <p class="text-sm font-medium text-slate-300">Нейрон не выбран</p>
      <p class="mt-1 text-xs text-slate-500">
        Кликните на узел в графе или выполните поиск ассоциаций в нижней панели.
      </p>
    </div>
  {/if}
</aside>
