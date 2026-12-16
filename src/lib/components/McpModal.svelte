<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';

  interface Props {
    open: boolean;
    onclose: () => void;
  }

  let { open, onclose }: Props = $props();
  let busyClientId = $state<string | null>(null);
  let installingAll = $state(false);
  let copiedId = $state<string | null>(null);
  let errorMessage = $state<string>('');
  let noticeMessage = $state<string>('');

  $effect(() => {
    if (open) {
      errorMessage = '';
      noticeMessage = '';
      void brainStore.refreshMcpStatus();
    }
  });

  async function handleInstallOne(clientId: string): Promise<void> {
    busyClientId = clientId;
    errorMessage = '';
    noticeMessage = '';
    try {
      const updated = await brainStore.installMcpClient(clientId);
      if (updated?.createdFromScratch) {
        noticeMessage = `Конфиг для ${updated.name} был создан с нуля (ранее файл отсутствовал). Перезапустите клиент при необходимости.`;
      }
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      busyClientId = null;
    }
  }

  async function handleUninstallOne(clientId: string): Promise<void> {
    busyClientId = clientId;
    errorMessage = '';
    noticeMessage = '';
    try {
      const updated = await brainStore.uninstallMcpClient(clientId);
      if (updated) {
        noticeMessage = `Запись cortexgraph удалена из конфига ${updated.name}.`;
      }
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      busyClientId = null;
    }
  }

  async function handleInstallAll(): Promise<void> {
    installingAll = true;
    errorMessage = '';
    noticeMessage = '';
    try {
      await brainStore.installAllMcpClients();
      noticeMessage = 'Конфигурации MCP обновлены для всех поддерживаемых клиентов.';
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      installingAll = false;
    }
  }

  async function handleCopySnippet(clientId: string, jsonText: string): Promise<void> {
    try {
      await navigator.clipboard.writeText(jsonText);
      copiedId = clientId;
      setTimeout(() => {
        if (copiedId === clientId) copiedId = null;
      }, 1800);
    } catch {
      errorMessage = 'Не удалось скопировать JSON в буфер обмена.';
    }
  }
</script>

{#if open}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm"
    role="dialog"
    aria-modal="true"
    aria-label="Подключение MCP-агентов"
  >
    <div
      class="flex max-h-[88vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-slate-700/80 bg-[#0c101a] text-slate-100 shadow-2xl"
    >
      <div class="flex items-center justify-between border-b border-slate-800 px-5 py-4">
        <div>
          <h2 class="text-sm font-semibold text-slate-100">Подключение ИИ-агентов (MCP)</h2>
          <p class="mt-0.5 text-xs text-slate-400">
            Безопасное слияние JSON-конфигов без перезаписи других серверов · честная проверка пути и бинарника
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

      <div class="flex-1 space-y-3 overflow-y-auto p-5">
        {#if brainStore.mcpSummary}
          {@const summary = brainStore.mcpSummary}
          <div class="space-y-2 rounded-xl border border-slate-800 bg-[#06080d] px-3.5 py-3">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="min-w-0 flex-1">
                <div class="flex items-center gap-2">
                  <p class="text-[10px] tracking-wider text-slate-400 uppercase">
                    Исполняемый файл MCP
                  </p>
                  {#if summary.isDebugBinary}
                    <span class="rounded-full bg-amber-500/15 px-2 py-0.5 text-[10px] font-medium text-amber-300 ring-1 ring-amber-500/30">
                      debug-сборка
                    </span>
                  {:else}
                    <span class="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-medium text-emerald-300 ring-1 ring-emerald-500/30">
                      release
                    </span>
                  {/if}
                </div>
                <p class="mt-0.5 truncate font-mono text-xs text-cyan-300" title="{summary.binaryPath} --mcp-stdio">
                  {summary.binaryPath} --mcp-stdio
                </p>
              </div>
              <button
                type="button"
                onclick={handleInstallAll}
                disabled={installingAll}
                class="shrink-0 rounded-lg bg-cyan-500 px-3.5 py-1.5 text-xs font-semibold text-slate-950 transition hover:bg-cyan-400 disabled:opacity-50"
              >
                {installingAll ? 'Установка...' : 'Установить / обновить все'}
              </button>
            </div>

            <div class="grid gap-1.5 border-t border-slate-800/80 pt-2 text-[11px]">
              <div class="flex items-center justify-between gap-2">
                <span class="shrink-0 text-slate-400">Активный мозг (.brain):</span>
                <span class="truncate font-mono text-slate-200" title={summary.activeBrainPath || brainStore.activeBrainPath}>
                  {summary.activeBrainPath || brainStore.activeBrainPath || 'default.brain'}
                </span>
              </div>
              <div class="flex items-center justify-between gap-2">
                <span class="shrink-0 text-slate-400">Привязка проекта/папки:</span>
                <span class="truncate font-mono {summary.activeProjectPath ? 'text-emerald-300' : 'text-slate-500'}">
                  {summary.activeProjectPath ?? 'не задана (используется активный профиль)'}
                </span>
              </div>
            </div>
          </div>

          {#if summary.isDebugBinary}
            <p class="rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-200">
              Внимание: используется debug-бинарник, так как release-сборка не найдена. Для надёжной работы агентов соберите release (`cargo build --release`).
            </p>
          {/if}

          {#if noticeMessage}
            <p class="rounded-lg border border-cyan-500/40 bg-cyan-500/10 px-3 py-2 text-xs text-cyan-200">
              {noticeMessage}
            </p>
          {/if}

          {#if errorMessage}
            <p class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
              {errorMessage}
            </p>
          {/if}

          <div class="space-y-2">
            {#each summary.clients as client}
              <div
                class="flex flex-wrap items-center justify-between gap-3 rounded-xl border px-3.5 py-3 {client.connected
                  ? 'border-emerald-500/25 bg-[#06080d]/85'
                  : 'border-slate-800/90 bg-[#06080d]/70'}"
              >
                <div class="min-w-0 flex-1">
                  <div class="flex flex-wrap items-center gap-1.5">
                    <span class="text-xs font-semibold text-slate-100">{client.name}</span>
                    {#if client.connected}
                      <span
                        class="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-medium text-emerald-300 ring-1 ring-emerald-500/30"
                      >
                        Подключён
                      </span>
                    {:else if client.installed && !client.configuredBinaryExists}
                      <span
                        class="rounded-full bg-rose-500/15 px-2 py-0.5 text-[10px] font-medium text-rose-300 ring-1 ring-rose-500/30"
                      >
                        Бинарник не найден
                      </span>
                    {:else if client.installed && !client.upToDate}
                      <span
                        class="rounded-full bg-amber-500/15 px-2 py-0.5 text-[10px] font-medium text-amber-300 ring-1 ring-amber-500/30"
                      >
                        Требуется обновление пути
                      </span>
                    {:else}
                      <span
                        class="rounded-full bg-slate-800 px-2 py-0.5 text-[10px] text-slate-400"
                      >
                        Не подключён
                      </span>
                    {/if}

                    {#if client.installed && client.configuredIsDebug}
                      <span class="rounded-full bg-amber-500/10 px-2 py-0.5 text-[10px] text-amber-300">
                        debug-путь
                      </span>
                    {/if}

                    {#if client.installed && client.createdFromScratch}
                      <span
                        class="rounded-full bg-slate-800 px-2 py-0.5 text-[10px] text-slate-300"
                        title="В конфиге присутствует только cortexgraph без других серверов"
                      >
                        создан с нуля
                      </span>
                    {:else if !client.configExists && !client.clientDirExists}
                      <span class="rounded-full bg-slate-900 px-2 py-0.5 text-[10px] text-slate-500">
                        клиент не обнаружен
                      </span>
                    {/if}
                  </div>
                  <p class="mt-1 truncate font-mono text-[11px] text-slate-400" title={client.configPath}>
                    {client.configPath}
                  </p>
                  {#if client.configuredCommand && !client.upToDate}
                    <p class="mt-0.5 truncate font-mono text-[10px] text-amber-300/90" title={client.configuredCommand}>
                      В конфиге: {client.configuredCommand}
                    </p>
                  {/if}
                </div>

                <div class="flex shrink-0 flex-wrap items-center gap-1.5">
                  <button
                    type="button"
                    onclick={() => handleCopySnippet(client.id, client.snippetJson)}
                    class="rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-300 transition hover:bg-slate-800"
                  >
                    {copiedId === client.id ? 'Скопировано' : 'JSON'}
                  </button>
                  {#if client.installed}
                    <button
                      type="button"
                      onclick={() => handleUninstallOne(client.id)}
                      disabled={busyClientId === client.id}
                      class="rounded-lg border border-rose-500/35 bg-rose-500/10 px-2.5 py-1 text-[11px] font-medium text-rose-200 transition hover:bg-rose-500/20 disabled:opacity-50"
                      title="Удалить запись cortexgraph из конфига клиента"
                    >
                      Отключить
                    </button>
                  {/if}
                  <button
                    type="button"
                    onclick={() => handleInstallOne(client.id)}
                    disabled={busyClientId === client.id}
                    class="rounded-lg bg-indigo-500/20 px-3 py-1 text-[11px] font-semibold text-indigo-200 ring-1 ring-indigo-400/35 transition hover:bg-indigo-500/30 disabled:opacity-50"
                  >
                    {busyClientId === client.id
                      ? 'Запись...'
                      : client.connected
                        ? 'Перезаписать'
                        : client.installed
                          ? 'Обновить'
                          : 'Подключить'}
                  </button>
                </div>
              </div>
            {/each}
          </div>
        {:else}
          <p class="py-6 text-center text-xs text-slate-400">
            Авто-установка MCP-конфигов доступна в desktop-режиме Tauri.
          </p>
        {/if}
      </div>
    </div>
  </div>
{/if}
