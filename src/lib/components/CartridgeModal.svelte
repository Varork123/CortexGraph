<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';

  interface Props {
    open: boolean;
    onclose: () => void;
  }

  let { open, onclose }: Props = $props();
  let newName = $state('');
  let selectedTemplate = $state('blank');
  let busy = $state(false);
  let confirmReset = $state<'none' | 'blank' | 'starter'>('none');
  let errorMsg = $state('');
  let actionReportMsg = $state('');

  const templates = $derived(brainStore.cartridgeTemplates);

  async function handleImportObsidian(): Promise<void> {
    busy = true;
    errorMsg = '';
    actionReportMsg = '';
    try {
      const report = await brainStore.importObsidianVault();
      if (report) {
        actionReportMsg = `Импортировано ${report.importedNodes} заметок, создано ${report.createdLinks} связей (пропущено дублей: ${report.skippedNodes}, всего .md: ${report.totalFiles}, ${report.durationMs} мс)`;
      }
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function handleScanProject(): Promise<void> {
    busy = true;
    errorMsg = '';
    actionReportMsg = '';
    try {
      const report = await brainStore.scanProjectStructure();
      if (report) {
        const touched = report.committedNodeIds.length + report.updatedNodeIds.length;
        actionReportMsg = `Паспорт проекта «${report.projectName}» записан (файлов: ${report.totalFilesScanned}, создано/обновлено узлов: ${touched})`;
      }
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function handleBindProject(cartridgePath: string): Promise<void> {
    busy = true;
    errorMsg = '';
    try {
      const { open: openDialog } = await import('@tauri-apps/plugin-dialog');
      const selected = await openDialog({
        directory: true,
        multiple: false,
        title: 'Выберите папку проекта для авто-выбора этого .brain в MCP',
      });
      if (!selected || Array.isArray(selected)) return;
      await brainStore.bindCartridgeProject(cartridgePath, selected);
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function handleUnbindProject(cartridgePath: string): Promise<void> {
    busy = true;
    errorMsg = '';
    try {
      await brainStore.bindCartridgeProject(cartridgePath, null);
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  $effect(() => {
    if (open) {
      errorMsg = '';
      actionReportMsg = '';
      confirmReset = 'none';
      void Promise.all([
        brainStore.refreshCartridges(),
        brainStore.refreshCartridgeTemplates(),
      ]);
    }
  });

  function formatBytes(bytes: number): string {
    if (bytes <= 0) return '0 КБ';
    if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} КБ`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} МБ`;
  }

  async function handleCreate(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!newName.trim()) return;
    busy = true;
    errorMsg = '';
    actionReportMsg = '';
    try {
      await brainStore.createCartridge(
        newName.trim(),
        selectedTemplate === 'demo',
        selectedTemplate
      );
      newName = '';
      selectedTemplate = 'blank';
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function handleSwitch(path: string): Promise<void> {
    busy = true;
    errorMsg = '';
    try {
      await brainStore.switchCartridge(path);
    } catch (err) {
      errorMsg = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }

  async function handleReset(seedStarter: boolean): Promise<void> {
    busy = true;
    errorMsg = '';
    try {
      await brainStore.resetActiveBrain(seedStarter);
      confirmReset = 'none';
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
    aria-label="Управление картриджами .brain"
  >
    <div
      class="flex max-h-[88vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-slate-700/80 bg-[#0c101a] text-slate-100 shadow-2xl"
    >
      <div class="flex items-center justify-between border-b border-slate-800 px-5 py-4">
        <div>
          <h2 class="text-sm font-semibold text-slate-100">Картриджи и профили (.brain)</h2>
          <p class="mt-0.5 text-xs text-slate-400">
            Изолированные базы знаний по проектам, шаблоны сценариев, авто-сканер кода и экспорт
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

        {#if actionReportMsg}
          <p class="rounded-lg border border-emerald-500/40 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-200">
            {actionReportMsg}
          </p>
        {/if}

        <!-- Create New Cartridge with Scenario Templates -->
        <form
          onsubmit={handleCreate}
          class="space-y-3 rounded-xl border border-slate-800 bg-[#06080d] p-3.5"
        >
          <div class="flex items-center justify-between gap-2">
            <p class="text-[11px] font-semibold tracking-wider text-cyan-400 uppercase">
              Новый картридж по шаблону
            </p>
            <span class="text-[10px] text-slate-400">Выберите стартовый сценарий</span>
          </div>

          <div class="grid gap-1.5 sm:grid-cols-2">
            {#each templates as tpl}
              <button
                type="button"
                onclick={() => (selectedTemplate = tpl.id)}
                class="flex flex-col rounded-lg border p-2 text-left transition {selectedTemplate === tpl.id
                  ? 'border-cyan-400/60 bg-cyan-500/10'
                  : 'border-slate-800/90 bg-[#0c101a]/70 hover:border-slate-700'}"
              >
                <div class="flex w-full items-center justify-between gap-2">
                  <span class="text-[11px] font-semibold text-slate-100">{tpl.title}</span>
                  <span class="shrink-0 rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-cyan-300">
                    {tpl.badge}
                  </span>
                </div>
                <p class="mt-0.5 text-[10px] leading-snug text-slate-400">{tpl.description}</p>
              </button>
            {/each}
          </div>

          <div class="flex flex-wrap items-center gap-2 pt-0.5">
            <input
              type="text"
              bind:value={newName}
              placeholder="Имя профиля (напр. my-saas-api или roblox-tycoon)..."
              class="min-w-0 flex-1 rounded-lg border border-slate-700/80 bg-[#0c101a] px-3 py-1.5 text-xs text-slate-100 outline-none focus:border-cyan-400"
            />
            <button
              type="submit"
              disabled={busy || !newName.trim()}
              class="rounded-lg bg-cyan-500 px-3.5 py-1.5 text-xs font-semibold text-slate-950 transition hover:bg-cyan-400 disabled:opacity-40"
            >
              Создать и открыть
            </button>
          </div>
        </form>

        <!-- Recent / Saved Cartridges -->
        <div class="space-y-2">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <p class="text-xs font-medium text-slate-300">Сохранённые профили</p>
            <div class="flex flex-wrap items-center gap-1.5">
              <button
                type="button"
                disabled={busy || brainStore.isScanningProject}
                onclick={handleScanProject}
                class="rounded-lg border border-cyan-500/40 bg-cyan-500/15 px-2.5 py-1 text-[11px] font-medium text-cyan-200 transition hover:bg-cyan-500/25 disabled:opacity-40"
                title="Просканировать структуру проекта и записать паспорт в активный .brain"
              >
                {brainStore.isScanningProject ? 'Сканирование...' : 'Скан проекта'}
              </button>
              <button
                type="button"
                disabled={busy}
                onclick={handleImportObsidian}
                class="rounded-lg border border-indigo-500/40 bg-indigo-500/15 px-2.5 py-1 text-[11px] font-medium text-indigo-200 transition hover:bg-indigo-500/25 disabled:opacity-40"
                title="Односторонний импорт папки .md заметок из Obsidian в активный .brain"
              >
                Импорт из Obsidian (.md)
              </button>
              <button
                type="button"
                onclick={() => brainStore.importCartridge()}
                class="rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-200 hover:bg-slate-800"
              >
                Открыть файл...
              </button>
              <button
                type="button"
                onclick={() => brainStore.exportCartridge()}
                class="rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-200 hover:bg-slate-800"
              >
                Экспорт (.brain)
              </button>
            </div>
          </div>

          {#if brainStore.cartridgeRegistry && brainStore.cartridgeRegistry.cartridges.length > 0}
            <div class="space-y-1.5">
              {#each brainStore.cartridgeRegistry.cartridges as item}
                <div
                  class="flex items-center justify-between gap-3 rounded-xl border px-3.5 py-2.5 {item.isActive
                    ? 'border-cyan-500/40 bg-cyan-500/10'
                    : 'border-slate-800/90 bg-[#06080d]/70'}"
                >
                  <div class="min-w-0 flex-1">
                    <div class="flex items-center gap-2">
                      <span class="font-mono text-xs font-semibold text-slate-100">
                        {item.name}
                      </span>
                      {#if item.isActive}
                        <span
                          class="rounded-full bg-cyan-500/20 px-2 py-0.5 text-[10px] font-medium text-cyan-300"
                        >
                          Активен
                        </span>
                      {/if}
                      {#if item.isDefault}
                        <span class="rounded-full bg-slate-800 px-2 py-0.5 text-[10px] text-slate-400">
                          Базовый
                        </span>
                      {/if}
                    </div>
                    <p class="mt-0.5 truncate font-mono text-[10px] text-slate-400" title={item.path}>
                      {item.path}
                    </p>
                    {#if item.projectPath}
                      <p class="mt-0.5 truncate font-mono text-[10px] text-emerald-300/90" title={item.projectPath}>
                        Проект: {item.projectPath}
                      </p>
                    {/if}
                  </div>

                  <div class="flex shrink-0 items-center gap-2">
                    <div class="text-right font-mono text-[11px] text-slate-400">
                      <span class="text-slate-200">{item.nodeCount}</span> узл. · {formatBytes(item.sizeBytes)}
                    </div>
                    {#if item.projectPath}
                      <button
                        type="button"
                        disabled={busy}
                        onclick={() => handleUnbindProject(item.path)}
                        class="rounded-lg border border-slate-700 bg-slate-900 px-2 py-1 text-[10px] text-slate-300 hover:bg-slate-800"
                        title="Отвязать папку проекта"
                      >
                        Отвязать папку
                      </button>
                    {:else}
                      <button
                        type="button"
                        disabled={busy || !item.exists}
                        onclick={() => handleBindProject(item.path)}
                        class="rounded-lg border border-slate-700 bg-slate-900 px-2 py-1 text-[10px] text-slate-300 hover:bg-slate-800 disabled:opacity-40"
                        title="Привязать папку проекта, чтобы MCP автоматически использовал этот мозг"
                      >
                        Папка...
                      </button>
                    {/if}
                    {#if !item.isActive}
                      <button
                        type="button"
                        disabled={busy || !item.exists}
                        onclick={() => handleSwitch(item.path)}
                        class="rounded-lg bg-indigo-500/20 px-3 py-1 text-[11px] font-semibold text-indigo-200 ring-1 ring-indigo-400/35 hover:bg-indigo-500/30 disabled:opacity-40"
                      >
                        Переключить
                      </button>
                    {/if}
                  </div>
                </div>
              {/each}
            </div>
          {:else}
            <p class="rounded-xl border border-slate-800 bg-[#06080d]/60 p-3 text-xs text-slate-400">
              Активный картридж: <span class="font-mono text-cyan-300">{brainStore.activeBrainName}</span>
            </p>
          {/if}
        </div>

        <!-- Reset Active Brain -->
        <div class="rounded-xl border border-rose-500/25 bg-rose-950/10 p-3.5 space-y-2.5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div>
              <p class="text-xs font-semibold text-rose-200">
                Сброс текущего мозга ({brainStore.activeBrainName})
              </p>
              <p class="text-[11px] text-slate-400">
                Очистит все узлы, синапсы, векторы и счётчики активного файла.
              </p>
            </div>
            {#if confirmReset === 'none'}
              <div class="flex items-center gap-2">
                <button
                  type="button"
                  onclick={() => (confirmReset = 'blank')}
                  class="rounded-lg border border-rose-500/35 bg-rose-500/10 px-2.5 py-1 text-[11px] font-medium text-rose-200 hover:bg-rose-500/20"
                >
                  Очистить полностью
                </button>
                <button
                  type="button"
                  onclick={() => (confirmReset = 'starter')}
                  class="rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] font-medium text-slate-200 hover:bg-slate-800"
                >
                  Сбросить к демо
                </button>
              </div>
            {:else}
              <div class="flex items-center gap-2">
                <span class="text-[11px] text-rose-300">Подтвердить?</span>
                <button
                  type="button"
                  disabled={busy}
                  onclick={() => handleReset(confirmReset === 'starter')}
                  class="rounded-lg bg-rose-500 px-3 py-1 text-[11px] font-semibold text-white hover:bg-rose-400"
                >
                  Да, сбросить
                </button>
                <button
                  type="button"
                  onclick={() => (confirmReset = 'none')}
                  class="rounded-lg px-2 py-1 text-[11px] text-slate-400 hover:bg-slate-800"
                >
                  Отмена
                </button>
              </div>
            {/if}
          </div>
        </div>
      </div>
    </div>
  </div>
{/if}
