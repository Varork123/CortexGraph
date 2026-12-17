<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';
  import BrainHealthModal from './BrainHealthModal.svelte';
  import CartridgeModal from './CartridgeModal.svelte';
  import McpModal from './McpModal.svelte';

  let showToolsMenu = $state(false);
  let toolsMenuEl = $state<HTMLDivElement | null>(null);

  const metrics = $derived(brainStore.metrics);
  const contradictionCount = $derived(brainStore.contradictionCount);
  const healthAlerts = $derived(
    contradictionCount + brainStore.layerCounts.at_risk + brainStore.layerCounts.stale
  );

  async function handleSleep(): Promise<void> {
    showToolsMenu = false;
    await brainStore.runSleepPhase();
  }

  function handleWindowPointerDown(event: PointerEvent): void {
    if (!showToolsMenu) return;
    const target = event.target as Node | null;
    if (toolsMenuEl && target && !toolsMenuEl.contains(target)) {
      showToolsMenu = false;
    }
  }

  function handleWindowKeyDown(event: KeyboardEvent): void {
    if (event.key === 'Escape' && showToolsMenu) {
      showToolsMenu = false;
    }
  }
</script>

<svelte:window onpointerdown={handleWindowPointerDown} onkeydown={handleWindowKeyDown} />

<header
  class="relative z-30 flex items-center justify-between gap-3 border-b border-slate-800/80 bg-[#0c101a]/95 px-4 py-2 text-slate-100 backdrop-blur-md"
>
  <div class="flex min-w-0 items-center gap-3">
    <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-cyan-500/15 ring-1 ring-cyan-400/40">
      <span class="h-2.5 w-2.5 rounded-full bg-cyan-400 shadow-[0_0_12px_#22d3ee]"></span>
    </div>
    <div class="min-w-0">
      <div class="flex items-center gap-2">
        <h1 class="text-sm font-semibold tracking-tight text-slate-100">CortexGraph</h1>
        <span
          class="flex items-center gap-1.5 rounded-full px-2 py-0.5 font-mono text-[10px] {brainStore.isBackendConnected
            ? 'bg-emerald-500/10 text-emerald-300 ring-1 ring-emerald-500/25'
            : 'bg-amber-500/10 text-amber-300 ring-1 ring-amber-500/25'}"
          title={brainStore.isBackendConnected
            ? 'Локальный движок SQLite + Named Pipe IPC активен'
            : 'Предпросмотр UI без Tauri backend'}
        >
          <span
            class="h-1.5 w-1.5 rounded-full {brainStore.isBackendConnected
              ? 'bg-emerald-400'
              : 'bg-amber-400'}"
          ></span>
          {brainStore.isBackendConnected ? 'IPC' : 'Превью'}
        </span>
        <button
          type="button"
          onclick={() => brainStore.openCartridgesModal()}
          class="flex max-w-44 items-center gap-1 rounded-full bg-cyan-500/10 px-2.5 py-0.5 font-mono text-[10px] text-cyan-300 ring-1 ring-cyan-500/30 transition hover:bg-cyan-500/20"
          title="Управление профилями и картриджами .brain"
        >
          <span class="truncate">{brainStore.activeBrainName}</span>
          <span class="shrink-0 text-cyan-400/80">▾</span>
        </button>
      </div>
      <p class="truncate text-[11px] text-slate-400">
        Активных: {metrics.activeNodes} · Архив: {metrics.archivedNodes} · Память:
        {Math.round(metrics.avgRetention * 100)}%
        {#if contradictionCount > 0}
          <button
            type="button"
            onclick={() => brainStore.openHealthModal()}
            class="ml-1.5 text-rose-400 transition hover:text-rose-300 hover:underline"
            title="Открыть диагностику противоречий в окне «Здоровье мозга»"
          >
            · Противоречий: {contradictionCount}
          </button>
        {/if}
      </p>
    </div>
  </div>

  <!-- Compact Primary Controls + Secondary Tools Popover -->
  <div class="flex shrink-0 items-center gap-2">
    <div class="hidden items-center gap-2.5 rounded-xl border border-slate-800/90 bg-[#06080d]/75 px-3 py-1 lg:flex">
      <div class="text-right">
        <p class="text-[9px] tracking-wide text-slate-400 uppercase">Сэкономлено</p>
        <p class="font-mono text-[11px] font-semibold text-emerald-400">
          {metrics.tokensSaved.toLocaleString('ru-RU')} ток.
        </p>
      </div>
      <div class="h-5 w-px bg-slate-800"></div>
      <div class="text-right">
        <p class="text-[9px] tracking-wide text-slate-400 uppercase">RAM</p>
        <p class="font-mono text-[11px] font-semibold text-cyan-300">
          {metrics.ramUsageMb.toFixed(1)} MB
        </p>
      </div>
    </div>

    <button
      type="button"
      onclick={() => brainStore.toggleCommandPalette(true)}
      class="flex items-center gap-1.5 rounded-xl border border-slate-700/80 bg-slate-900/85 px-2.5 py-1.5 text-[11px] font-medium text-slate-200 transition hover:border-cyan-500/40 hover:bg-slate-800"
      title="Командная палитра и быстрый поиск (Ctrl+K)"
    >
      <span class="hidden sm:inline">Поиск</span>
      <kbd class="rounded border border-slate-700 bg-[#06080d] px-1 py-0.5 font-mono text-[9px] text-cyan-300">
        Ctrl+K
      </kbd>
    </button>

    <button
      type="button"
      onclick={() => brainStore.openHealthModal()}
      class="flex items-center gap-1.5 rounded-xl border px-2.5 py-1.5 text-[11px] font-semibold transition {healthAlerts > 0
        ? 'border-amber-500/40 bg-amber-500/10 text-amber-200 hover:bg-amber-500/20'
        : 'border-slate-700/80 bg-slate-900/85 text-slate-200 hover:border-emerald-500/40 hover:bg-slate-800'}"
      title="Здоровье мозга: противоречия, риск забывания, свежесть файлов и снимки отката"
    >
      <span
        class="h-2 w-2 rounded-full {healthAlerts > 0 ? 'bg-amber-400' : 'bg-emerald-400'}"
      ></span>
      <span>Здоровье</span>
      {#if healthAlerts > 0}
        <span class="rounded-full bg-amber-500/25 px-1.5 font-mono text-[10px] text-amber-200">
          {healthAlerts}
        </span>
      {/if}
    </button>

    <button
      type="button"
      onclick={() => brainStore.openMcpModal()}
      class="flex items-center gap-1.5 rounded-xl border px-2.5 py-1.5 text-[11px] font-semibold transition {brainStore.mcpConnectedCount > 0
        ? 'border-emerald-500/35 bg-emerald-500/10 text-emerald-200 hover:bg-emerald-500/20'
        : 'border-cyan-500/30 bg-cyan-500/10 text-cyan-200 hover:bg-cyan-500/20'}"
      title="Подключение MCP-клиентов (Claude Code, Cursor, VS Code, Antigravity)"
    >
      <span
        class="h-2 w-2 rounded-full {brainStore.mcpConnectedCount > 0
          ? 'bg-emerald-400'
          : 'bg-amber-400'}"
      ></span>
      <span>MCP</span>
      {#if brainStore.mcpSummary}
        <span class="font-mono text-[10px] opacity-90">
          {brainStore.mcpConnectedCount}/{brainStore.mcpSummary.clients.length}
        </span>
      {/if}
    </button>

    <button
      type="button"
      onclick={handleSleep}
      disabled={brainStore.isSleeping}
      class="rounded-xl bg-indigo-500/20 px-3 py-1.5 text-[11px] font-semibold text-indigo-200 ring-1 ring-indigo-400/35 transition hover:bg-indigo-500/30 disabled:opacity-50"
      title="Консолидация памяти: снимок отката, слияние дублей и архивация слабых узлов"
    >
      {brainStore.isSleeping ? 'Сон...' : 'Фаза сна'}
    </button>

    <div bind:this={toolsMenuEl} class="relative">
      <button
        type="button"
        onclick={() => (showToolsMenu = !showToolsMenu)}
        class="flex items-center gap-1.5 rounded-xl border px-2.5 py-1.5 text-[11px] font-medium transition {showToolsMenu || metrics.idleDaysSimulation > 0
          ? 'border-cyan-500/45 bg-cyan-500/10 text-cyan-200'
          : 'border-slate-700/80 bg-slate-900/85 text-slate-300 hover:border-slate-600 hover:bg-slate-800'}"
        title="Дополнительные инструменты: симуляция простоя, картриджи, скан и гид"
      >
        <span>Ещё</span>
        {#if metrics.idleDaysSimulation > 0}
          <span class="rounded bg-cyan-500/25 px-1 font-mono text-[10px] text-cyan-200">
            {metrics.idleDaysSimulation}д
          </span>
        {/if}
        <span class="text-[10px] opacity-75">▾</span>
      </button>

      {#if showToolsMenu}
        <div
          class="absolute right-0 top-full z-40 mt-2 w-72 rounded-2xl border border-slate-700/80 bg-[#0c101a]/98 p-3 shadow-2xl backdrop-blur-xl space-y-2.5"
        >
          <div class="rounded-xl border border-slate-800 bg-[#06080d]/85 p-2.5 space-y-1.5">
            <div class="flex items-center justify-between text-[11px]">
              <span class="font-medium text-slate-200">Симуляция простоя</span>
              <div class="flex items-center gap-2">
                <span class="font-mono text-cyan-300">{metrics.idleDaysSimulation} дн.</span>
                {#if metrics.idleDaysSimulation > 0}
                  <button
                    type="button"
                    onclick={() => void brainStore.setIdleDays(0)}
                    class="rounded px-1 text-[10px] text-slate-400 hover:bg-slate-800 hover:text-slate-100"
                  >
                    Сброс
                  </button>
                {/if}
              </div>
            </div>
            <input
              type="range"
              min="0"
              max="60"
              step="1"
              value={metrics.idleDaysSimulation}
              oninput={(e) => void brainStore.setIdleDays(Number(e.currentTarget.value))}
              class="h-1.5 w-full cursor-pointer accent-cyan-400"
            />
            <p class="text-[10px] text-slate-500">
              Проверка кривой забывания Эббингауза без перезаписи закреплённых узлов
            </p>
          </div>

          <div class="space-y-1">
            <button
              type="button"
              onclick={() => {
                showToolsMenu = false;
                brainStore.openCartridgesModal();
              }}
              class="flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left text-xs text-slate-200 transition hover:bg-slate-800/90"
            >
              <span>Картриджи и шаблоны (.brain)</span>
              <span class="font-mono text-[10px] text-cyan-300">▾</span>
            </button>
            <button
              type="button"
              onclick={() => {
                showToolsMenu = false;
                void brainStore.scanProjectStructure();
              }}
              disabled={brainStore.isScanningProject}
              class="flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left text-xs text-slate-200 transition hover:bg-slate-800/90 disabled:opacity-50"
            >
              <span>{brainStore.isScanningProject ? 'Сканирование проекта...' : 'Сканировать проект (Паспорт)'}</span>
              <span class="font-mono text-[10px] text-slate-400">scan</span>
            </button>
            <button
              type="button"
              onclick={() => {
                showToolsMenu = false;
                brainStore.openOnboarding();
              }}
              class="flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-left text-xs text-slate-300 transition hover:bg-slate-800/90"
            >
              <span>Гид для новичков</span>
              <span class="font-mono text-[10px] text-slate-400">?</span>
            </button>
          </div>

          {#if brainStore.cartridgeStatus || brainStore.lastSleepReport}
            <div class="border-t border-slate-800 pt-2 text-[10px] text-slate-400">
              {#if brainStore.cartridgeStatus}
                <p class="truncate text-emerald-300">{brainStore.cartridgeStatus}</p>
              {/if}
              {#if brainStore.lastSleepReport}
                <p class="mt-0.5 font-mono">
                  Последний сон: склеено {brainStore.lastSleepReport.mergedDuplicates}, архив +{brainStore.lastSleepReport.archivedNodes}
                </p>
              {/if}
            </div>
          {/if}
        </div>
      {/if}
    </div>
  </div>
</header>

<CartridgeModal
  open={brainStore.showCartridgeModal}
  onclose={() => brainStore.closeCartridgesModal()}
/>
<McpModal
  open={brainStore.showMcpModal}
  onclose={() => brainStore.closeMcpModal()}
/>
<BrainHealthModal
  open={brainStore.showHealthModal}
  onclose={() => brainStore.closeHealthModal()}
/>
