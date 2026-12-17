<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';

  interface Props {
    open: boolean;
    onclose: () => void;
  }

  let { open, onclose }: Props = $props();
  let busy = $state(false);
  let statusMsg = $state('');
  let errorMsg = $state('');
  let confirmRestorePath = $state<string | null>(null);

  const health = $derived(brainStore.brainHealth);
  const snapshots = $derived(brainStore.snapshots);

  $effect(() => {
    if (open) {
      statusMsg = '';
      errorMsg = '';
      confirmRestorePath = null;
      void brainStore.refreshBrainHealth();
    }
  });

  function formatBytes(bytes: number): string {
    if (bytes <= 0) return '0 КБ';
    if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} КБ`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} МБ`;
  }

  function formatDate(ms: number): string {
    if (!ms) return '—';
    try {
      return new Date(ms).toLocaleString('ru-RU', {
        day: '2-digit',
        month: '2-digit',
        hour: '2-digit',
        minute: '2-digit',
      });
    } catch {
      return String(ms);
    }
  }

  function formatReason(reason: string): string {
    switch (reason) {
      case 'auto-sleep':
        return 'Авто перед сном';
      case 'pre-restore':
        return 'Страховка перед откатом';
      case 'manual':
        return 'Ручной снимок';
      default:
        return reason;
    }
  }

  function jumpToFilter(filter: 'conflicts' | 'at_risk' | 'stale'): void {
    brainStore.setLayerFilter(filter);
    onclose();
  }

  async function handleCreateSnapshot(): Promise<void> {
    busy = true;
    errorMsg = '';
    statusMsg = '';
    try {
      const snap = await brainStore.createSnapshot('manual');
      if (snap) {
        statusMsg = `Создан снимок «${snap.id}» (${snap.nodeCount} узл.)`;
      }
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function handleRestoreSnapshot(path: string): Promise<void> {
    busy = true;
    errorMsg = '';
    statusMsg = '';
    try {
      await brainStore.restoreSnapshot(path);
      confirmRestorePath = null;
      statusMsg = 'Мозг восстановлен из снимка (предыдущее состояние сохранено в страховку).';
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function handleVerifyFile(nodeId: string): Promise<void> {
    busy = true;
    errorMsg = '';
    try {
      await brainStore.verifyNodeFile(nodeId);
      statusMsg = 'Хэш привязанного файла обновлён.';
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function handleScanProject(): Promise<void> {
    busy = true;
    errorMsg = '';
    statusMsg = '';
    try {
      const report = await brainStore.scanProjectStructure(
        health?.projectPath ?? undefined
      );
      if (report) {
        statusMsg = `Просканирован проект «${report.projectName}»: ${report.totalFilesScanned} ф., создано ${report.committedNodeIds.length}, обновлено ${report.updatedNodeIds.length} узл.`;
      }
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }
</script>

{#if open}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm"
    role="dialog"
    aria-modal="true"
    aria-label="Здоровье мозга и снимки .brain"
  >
    <div
      class="flex max-h-[88vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-slate-700/80 bg-[#0c101a] text-slate-100 shadow-2xl"
    >
      <div class="flex items-center justify-between border-b border-slate-800 px-5 py-4">
        <div>
          <h2 class="text-sm font-semibold text-slate-100">
            Здоровье мозга и снимки ({brainStore.activeBrainName})
          </h2>
          <p class="mt-0.5 text-xs text-slate-400">
            Диагностика памяти, свежесть привязанных файлов и безопасный откат состояния
          </p>
        </div>
        <button
          type="button"
          onclick={onclose}
          class="rounded-lg px-2.5 py-1 text-xs text-slate-400 hover:bg-slate-800 hover:text-slate-100"
        >
          Закрыть
        </button>
      </div>

      <div class="flex-1 space-y-4 overflow-y-auto p-5">
        {#if errorMsg}
          <p class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
            {errorMsg}
          </p>
        {/if}

        {#if statusMsg}
          <p class="rounded-lg border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-200">
            {statusMsg}
          </p>
        {/if}

        {#if health}
          <!-- Summary Metrics Grid -->
          <div class="grid grid-cols-2 gap-2.5 sm:grid-cols-3">
            <div class="rounded-xl border border-slate-800 bg-[#06080d]/85 p-3">
              <p class="text-[10px] tracking-wider text-slate-400 uppercase">Активные / Архив</p>
              <p class="mt-1 font-mono text-base font-semibold text-slate-100">
                {health.activeNodes} <span class="text-xs text-slate-500">/ {health.archivedNodes}</span>
              </p>
              <p class="mt-0.5 text-[11px] text-slate-400">
                Закреплено: {health.pinnedNodes} · Ср. память {Math.round(health.avgRetention * 100)}%
              </p>
            </div>

            <button
              type="button"
              onclick={() => jumpToFilter('at_risk')}
              class="rounded-xl border p-3 text-left transition {health.atRiskNodes > 0
                ? 'border-amber-500/40 bg-amber-950/20 hover:bg-amber-950/35'
                : 'border-slate-800 bg-[#06080d]/85 hover:border-slate-700'}"
            >
              <p class="text-[10px] tracking-wider text-slate-400 uppercase">Риск забывания</p>
              <p
                class="mt-1 font-mono text-base font-semibold {health.atRiskNodes > 0
                  ? 'text-amber-300'
                  : 'text-emerald-300'}"
              >
                {health.atRiskNodes}
              </p>
              <p class="mt-0.5 text-[11px] text-slate-400">
                {health.atRiskNodes > 0 ? 'Показать в графе →' : 'Все важные узлы свежие'}
              </p>
            </button>

            <button
              type="button"
              onclick={() => jumpToFilter('conflicts')}
              class="rounded-xl border p-3 text-left transition {health.contradictionEdges > 0
                ? 'border-rose-500/40 bg-rose-950/20 hover:bg-rose-950/35'
                : 'border-slate-800 bg-[#06080d]/85 hover:border-slate-700'}"
            >
              <p class="text-[10px] tracking-wider text-slate-400 uppercase">Противоречия</p>
              <p
                class="mt-1 font-mono text-base font-semibold {health.contradictionEdges > 0
                  ? 'text-rose-300'
                  : 'text-emerald-300'}"
              >
                {health.contradictionEdges}
              </p>
              <p class="mt-0.5 text-[11px] text-slate-400">
                {health.contradictionEdges > 0
                  ? `Узлов в конфликте: ${health.contradictionNodes} · Показать →`
                  : 'Конфликтов не найдено'}
              </p>
            </button>

            <button
              type="button"
              onclick={() => jumpToFilter('stale')}
              class="rounded-xl border p-3 text-left transition {health.staleFilesCount + health.missingFilesCount > 0
                ? 'border-amber-500/40 bg-amber-950/20 hover:bg-amber-950/35'
                : 'border-slate-800 bg-[#06080d]/85 hover:border-slate-700'}"
            >
              <p class="text-[10px] tracking-wider text-slate-400 uppercase">Файлы проекта</p>
              <p
                class="mt-1 font-mono text-base font-semibold {health.staleFilesCount + health.missingFilesCount > 0
                  ? 'text-amber-300'
                  : 'text-cyan-300'}"
              >
                {health.staleFilesCount + health.missingFilesCount}
                <span class="text-xs font-normal text-slate-500">из {health.groundedNodes}</span>
              </p>
              <p class="mt-0.5 text-[11px] text-slate-400">
                {health.staleFilesCount + health.missingFilesCount > 0
                  ? 'Изменены или удалены →'
                  : 'Привязки актуальны'}
              </p>
            </button>

            <div class="rounded-xl border border-slate-800 bg-[#06080d]/85 p-3">
              <p class="text-[10px] tracking-wider text-slate-400 uppercase">Экономия токенов</p>
              <p class="mt-1 font-mono text-base font-semibold text-emerald-400">
                {health.tokensSaved.toLocaleString('ru-RU')}
              </p>
              <p class="mt-0.5 text-[11px] text-slate-400">
                Запросов Recall: {health.recallsCount}
              </p>
            </div>

            <div class="rounded-xl border border-slate-800 bg-[#06080d]/85 p-3">
              <p class="text-[10px] tracking-wider text-slate-400 uppercase">Точки отката</p>
              <p class="mt-1 font-mono text-base font-semibold text-indigo-300">
                {snapshots.length}
              </p>
              <p class="mt-0.5 text-[11px] text-slate-400">
                Авто-снимок перед сном
              </p>
            </div>
          </div>

          <!-- Project Grounding & Stale Files -->
          <div class="rounded-xl border border-slate-800 bg-[#06080d]/80 p-3.5 space-y-2.5">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="min-w-0">
                <p class="text-xs font-semibold text-slate-200">Привязка к кодовой базе и свежесть</p>
                <p class="truncate font-mono text-[11px] text-slate-400">
                  {health.projectPath ?? 'Папка проекта не привязана (можно выбрать при сканировании)'}
                </p>
              </div>
              <button
                type="button"
                disabled={busy || brainStore.isScanningProject}
                onclick={handleScanProject}
                class="shrink-0 rounded-lg bg-cyan-500/15 px-3 py-1.5 text-[11px] font-semibold text-cyan-200 ring-1 ring-cyan-500/35 transition hover:bg-cyan-500/25 disabled:opacity-40"
              >
                {brainStore.isScanningProject
                  ? 'Сканирование...'
                  : health.projectPath
                    ? 'Пересканировать проект'
                    : 'Сканировать проект...'}
              </button>
            </div>

            {#if health.staleFiles.length > 0}
              <ul class="space-y-1.5 border-t border-slate-800/80 pt-2">
                {#each health.staleFiles as item}
                  <li class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-amber-500/30 bg-amber-950/15 px-2.5 py-1.5 text-xs">
                    <div class="min-w-0 flex-1">
                      <button
                        type="button"
                        onclick={() => {
                          brainStore.selectNode(item.nodeId);
                          onclose();
                        }}
                        class="truncate font-medium text-amber-200 hover:underline"
                      >
                        {item.nodeTitle}
                      </button>
                      <p class="truncate font-mono text-[10px] text-slate-400">
                        {item.filePath} · {item.status === 'missing' ? 'файл не найден' : 'файл изменён на диске'}
                      </p>
                    </div>
                    {#if item.status === 'stale'}
                      <button
                        type="button"
                        disabled={busy}
                        onclick={() => handleVerifyFile(item.nodeId)}
                        class="shrink-0 rounded-md bg-slate-800 px-2 py-1 text-[10px] font-medium text-cyan-300 hover:bg-slate-700"
                      >
                        Подтвердить
                      </button>
                    {/if}
                  </li>
                {/each}
              </ul>
            {/if}
          </div>
        {/if}

        <!-- Snapshots & Rollback -->
        <div class="rounded-xl border border-slate-800 bg-[#06080d]/80 p-3.5 space-y-2.5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div>
              <p class="text-xs font-semibold text-slate-200">Снимки и откат (.brain)</p>
              <p class="text-[11px] text-slate-400">
                Перед каждой «Фазой сна» автоматически сохраняется точка восстановления
              </p>
            </div>
            <button
              type="button"
              disabled={busy || !brainStore.isBackendConnected}
              onclick={handleCreateSnapshot}
              class="rounded-lg bg-indigo-500/20 px-3 py-1.5 text-[11px] font-semibold text-indigo-200 ring-1 ring-indigo-400/35 transition hover:bg-indigo-500/30 disabled:opacity-40"
            >
              + Создать снимок
            </button>
          </div>

          {#if snapshots.length > 0}
            <ul class="space-y-1.5">
              {#each snapshots as snap}
                <li class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-slate-800/90 bg-[#0c101a]/80 px-3 py-2 text-xs">
                  <div class="min-w-0 flex-1">
                    <div class="flex items-center gap-2">
                      <span class="rounded bg-slate-800 px-1.5 py-0.5 text-[10px] font-medium text-cyan-300">
                        {formatReason(snap.reason)}
                      </span>
                      <span class="font-mono text-[11px] text-slate-300">
                        {formatDate(snap.createdAt)}
                      </span>
                    </div>
                    <p class="mt-0.5 font-mono text-[10px] text-slate-400">
                      {snap.nodeCount} узл. · {formatBytes(snap.sizeBytes)}
                    </p>
                  </div>

                  {#if confirmRestorePath === snap.path}
                    <div class="flex items-center gap-1.5">
                      <button
                        type="button"
                        disabled={busy}
                        onclick={() => handleRestoreSnapshot(snap.path)}
                        class="rounded-lg bg-amber-500 px-2.5 py-1 text-[11px] font-semibold text-slate-950 hover:bg-amber-400"
                      >
                        Подтвердить откат
                      </button>
                      <button
                        type="button"
                        onclick={() => (confirmRestorePath = null)}
                        class="rounded-lg px-2 py-1 text-[11px] text-slate-400 hover:bg-slate-800"
                      >
                        Отмена
                      </button>
                    </div>
                  {:else}
                    <button
                      type="button"
                      disabled={busy}
                      onclick={() => (confirmRestorePath = snap.path)}
                      class="rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] font-medium text-slate-200 transition hover:border-amber-400/50 hover:text-amber-200"
                    >
                      Откатить
                    </button>
                  {/if}
                </li>
              {/each}
            </ul>
          {:else}
            <p class="text-[11px] text-slate-500">
              Снимков пока нет. Нажмите «+ Создать снимок» или запустите «Фазу сна».
            </p>
          {/if}
        </div>
      </div>
    </div>
  </div>
{/if}
