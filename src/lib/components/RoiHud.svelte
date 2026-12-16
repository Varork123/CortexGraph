<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';
  import BrainHealthModal from './BrainHealthModal.svelte';
  import CartridgeModal from './CartridgeModal.svelte';
  import McpModal from './McpModal.svelte';

  const metrics = $derived(brainStore.metrics);
  const healthAlerts = $derived(
    brainStore.layerCounts.conflicts +
      brainStore.layerCounts.at_risk +
      brainStore.layerCounts.stale
  );

  async function handleSleep(): Promise<void> {
    await brainStore.runSleepPhase();
  }
</script>

<header
  class="flex flex-wrap items-center justify-between gap-3 border-b border-slate-800/80 bg-[#0c101a]/95 px-4 py-2.5 text-slate-100 backdrop-blur-md"
>
  <div class="flex items-center gap-3">
    <div class="flex h-8 w-8 items-center justify-center rounded-lg bg-cyan-500/15 ring-1 ring-cyan-400/40">
      <span class="h-2.5 w-2.5 rounded-full bg-cyan-400 shadow-[0_0_12px_#22d3ee]"></span>
    </div>
    <div>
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
          {brainStore.isBackendConnected ? 'IPC активен' : 'Предпросмотр'}
        </span>
        <button
          type="button"
          onclick={() => brainStore.openCartridgesModal()}
          class="flex items-center gap-1 rounded-full bg-cyan-500/10 px-2.5 py-0.5 font-mono text-[10px] text-cyan-300 ring-1 ring-cyan-500/30 transition hover:bg-cyan-500/20"
          title="Управление профилями и картриджами .brain"
        >
          <span>{brainStore.activeBrainName}</span>
          <span class="text-cyan-400/80">▾</span>
        </button>
      </div>
      <p class="text-[11px] text-slate-400">
        Активных: {metrics.activeNodes} · Архив: {metrics.archivedNodes} · Ср. удержанность:
        {Math.round(metrics.avgRetention * 100)}%
        {#if brainStore.layerCounts.conflicts > 0}
          <span class="ml-2 text-rose-400">
            · Конфликтов: {brainStore.layerCounts.conflicts}
          </span>
        {/if}
      </p>
    </div>
  </div>

  <!-- ROI Metrics + Cartridges + MCP Installer + Ebbinghaus Slider + Sleep Action -->
  <div class="flex flex-wrap items-center gap-2.5">
    <div class="flex items-center gap-3 rounded-xl border border-slate-800 bg-[#06080d]/80 px-3 py-1.5">
      <div class="text-right">
        <p class="text-[10px] tracking-wide text-slate-400 uppercase">Сэкономлено</p>
        <p class="font-mono text-xs font-semibold text-emerald-400">
          {metrics.tokensSaved.toLocaleString('ru-RU')} ток.
        </p>
      </div>
      <div class="h-6 w-px bg-slate-800"></div>
      <div class="text-right">
        <p class="text-[10px] tracking-wide text-slate-400 uppercase">RAM</p>
        <p class="font-mono text-xs font-semibold text-cyan-300">
          {metrics.ramUsageMb.toFixed(1)} MB
        </p>
      </div>
    </div>

    <label class="flex items-center gap-2 rounded-xl border border-slate-800 bg-[#06080d]/80 px-2.5 py-1.5">
      <span class="text-[11px] text-slate-300">Простой:</span>
      <input
        type="range"
        min="0"
        max="60"
        step="1"
        value={metrics.idleDaysSimulation}
        oninput={(e) => brainStore.setIdleDays(Number(e.currentTarget.value))}
        class="h-1.5 w-20 cursor-pointer accent-cyan-400"
      />
      <span class="w-10 text-right font-mono text-xs text-cyan-300">
        {metrics.idleDaysSimulation} дн.
      </span>
    </label>

    <button
      type="button"
      onclick={() => brainStore.toggleCommandPalette(true)}
      class="flex items-center gap-1.5 rounded-xl border border-slate-700/80 bg-slate-900/90 px-2.5 py-1.5 text-[11px] font-medium text-slate-200 transition hover:border-cyan-500/40 hover:bg-slate-800"
      title="Командная палитра (Ctrl+K)"
    >
      <span>Поиск / Команды</span>
      <kbd class="rounded border border-slate-700 bg-[#06080d] px-1 py-0.5 font-mono text-[9px] text-cyan-300">
        Ctrl+K
      </kbd>
    </button>

    <button
      type="button"
      onclick={() => brainStore.openHealthModal()}
      class="flex items-center gap-1.5 rounded-xl border px-2.5 py-1.5 text-[11px] font-semibold transition {healthAlerts > 0
        ? 'border-amber-500/40 bg-amber-500/10 text-amber-200 hover:bg-amber-500/20'
        : 'border-slate-700/80 bg-slate-900/90 text-slate-200 hover:border-emerald-500/40 hover:bg-slate-800'}"
      title="Здоровье мозга: противоречия, риск забывания, свежесть файлов и снимки отката"
    >
      <span
        class="h-2 w-2 rounded-full {healthAlerts > 0 ? 'bg-amber-400' : 'bg-emerald-400'}"
      ></span>
      <span>Здоровье</span>
      {#if healthAlerts > 0}
        <span class="rounded-full bg-amber-500/25 px-1.5 py-0.2 font-mono text-[10px] text-amber-200">
          {healthAlerts}
        </span>
      {/if}
    </button>

    <button
      type="button"
      onclick={() => brainStore.openCartridgesModal()}
      class="rounded-xl border border-slate-700/80 bg-slate-900/90 px-3 py-1.5 text-[11px] font-semibold text-slate-200 transition hover:bg-slate-800"
      title="Недавние картриджи, создание, сброс и экспорт/импорт .brain"
    >
      Картриджи .brain
    </button>

    <button
      type="button"
      onclick={() => brainStore.openMcpModal()}
      class="flex items-center gap-1.5 rounded-xl border px-3 py-1.5 text-xs font-semibold transition {brainStore.mcpConnectedCount > 0
        ? 'border-emerald-500/35 bg-emerald-500/10 text-emerald-200 hover:bg-emerald-500/20'
        : 'border-cyan-500/30 bg-cyan-500/10 text-cyan-200 hover:bg-cyan-500/20'}"
      title="Честная проверка конфигов MCP-клиентов и управление подключением"
    >
      <span
        class="h-2 w-2 rounded-full {brainStore.mcpConnectedCount > 0
          ? 'bg-emerald-400'
          : 'bg-amber-400'}"
      ></span>
      MCP-агенты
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
      class="rounded-xl bg-indigo-500/20 px-3 py-1.5 text-xs font-semibold text-indigo-200 ring-1 ring-indigo-400/35 transition hover:bg-indigo-500/30 disabled:opacity-50"
    >
      {brainStore.isSleeping ? 'Консолидация...' : 'Фаза сна'}
    </button>

    <button
      type="button"
      onclick={() => brainStore.openOnboarding()}
      class="rounded-xl border border-slate-700/80 bg-slate-900/90 px-2.5 py-1.5 text-[11px] font-medium text-slate-300 transition hover:border-cyan-500/40 hover:bg-slate-800 hover:text-cyan-200"
      title="Открыть интерактивный гид для новичков"
    >
      Гид для новичков
    </button>

    {#if brainStore.cartridgeStatus}
      <span class="hidden font-mono text-[11px] text-emerald-300 2xl:inline">
        {brainStore.cartridgeStatus}
      </span>
    {:else if brainStore.lastSleepReport}
      <span class="hidden font-mono text-[11px] text-slate-400 2xl:inline">
        Склеено: {brainStore.lastSleepReport.mergedDuplicates} · Архив +{brainStore.lastSleepReport.archivedNodes} ·
        Связей: {brainStore.lastSleepReport.relinkedEdges}/{brainStore.lastSleepReport.prunedEdges} ·
        ~{brainStore.lastSleepReport.tokensSavedEstimate} ток.
      </span>
    {/if}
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
