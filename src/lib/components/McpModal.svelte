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

  $effect(() => {
    if (open) {
      errorMessage = '';
      void brainStore.refreshMcpStatus();
    }
  });

  async function handleInstallOne(clientId: string): Promise<void> {
    busyClientId = clientId;
    errorMessage = '';
    try {
      await brainStore.installMcpClient(clientId);
    } catch (err) {
      errorMessage = err instanceof Error ? err.message : String(err);
    } finally {
      busyClientId = null;
    }
  }

  async function handleInstallAll(): Promise<void> {
    installingAll = true;
    errorMessage = '';
    try {
      await brainStore.installAllMcpClients();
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
      class="flex max-h-[85vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-slate-700/80 bg-[#0c101a] text-slate-100 shadow-2xl"
    >
      <div class="flex items-center justify-between border-b border-slate-800 px-5 py-4">
        <div>
          <h2 class="text-sm font-semibold text-slate-100">Подключение ИИ-агентов (MCP)</h2>
          <p class="mt-0.5 text-xs text-slate-400">
            Безопасное слияние JSON-конфигов без перезаписи существующих серверов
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
          <div
            class="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-800 bg-[#06080d] px-3.5 py-2.5"
          >
            <div class="min-w-0 flex-1">
              <p class="text-[10px] tracking-wider text-slate-400 uppercase">Исполняемый файл</p>
              <p class="truncate font-mono text-xs text-cyan-300">
                {brainStore.mcpSummary.binaryPath} --mcp-stdio
              </p>
            </div>
            <button
              type="button"
              onclick={handleInstallAll}
              disabled={installingAll}
              class="shrink-0 rounded-lg bg-cyan-500 px-3.5 py-1.5 text-xs font-semibold text-slate-950 transition hover:bg-cyan-400 disabled:opacity-50"
            >
              {installingAll ? 'Установка...' : 'Установить в 1 клик'}
            </button>
          </div>

          {#if errorMessage}
            <p class="rounded-lg border border-rose-500/40 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
              {errorMessage}
            </p>
          {/if}

          <div class="space-y-2">
            {#each brainStore.mcpSummary.clients as client}
              <div
                class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-800/90 bg-[#06080d]/70 px-3.5 py-3"
              >
                <div class="min-w-0 flex-1">
                  <div class="flex items-center gap-2">
                    <span class="text-xs font-semibold text-slate-100">{client.name}</span>
                    {#if client.installed}
                      <span
                        class="rounded-full bg-emerald-500/15 px-2 py-0.5 text-[10px] font-medium text-emerald-300 ring-1 ring-emerald-500/30"
                      >
                        {client.upToDate ? 'Подключён' : 'Путь обновлён?'}
                      </span>
                    {:else}
                      <span
                        class="rounded-full bg-slate-800 px-2 py-0.5 text-[10px] text-slate-400"
                      >
                        Не настроен
                      </span>
                    {/if}
                  </div>
                  <p class="mt-1 truncate font-mono text-[11px] text-slate-400">
                    {client.configPath}
                  </p>
                </div>

                <div class="flex shrink-0 items-center gap-2">
                  <button
                    type="button"
                    onclick={() => handleCopySnippet(client.id, client.snippetJson)}
                    class="rounded-lg border border-slate-700 bg-slate-900 px-2.5 py-1 text-[11px] text-slate-300 transition hover:bg-slate-800"
                  >
                    {copiedId === client.id ? 'Скопировано' : 'Копировать JSON'}
                  </button>
                  <button
                    type="button"
                    onclick={() => handleInstallOne(client.id)}
                    disabled={busyClientId === client.id}
                    class="rounded-lg bg-indigo-500/20 px-3 py-1 text-[11px] font-semibold text-indigo-200 ring-1 ring-indigo-400/35 transition hover:bg-indigo-500/30 disabled:opacity-50"
                  >
                    {busyClientId === client.id
                      ? 'Запись...'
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
