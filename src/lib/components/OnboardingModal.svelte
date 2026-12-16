<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';
  import type { LayerFilter } from '../types/graph';

  interface Props {
    open: boolean;
    onclose: () => void | Promise<void>;
  }

  interface StepMeta {
    id: string;
    badge: string;
    title: string;
    subtitle: string;
  }

  const STEPS: StepMeta[] = [
    {
      id: 'graph',
      badge: 'Шаг 1 · Граф и слои',
      title: 'Живой граф знаний и 4 когнитивных слоя',
      subtitle: 'Память устроена как сеть нейронов и синапсов с кривой забывания Эббингауза.',
    },
    {
      id: 'recall',
      badge: 'Шаг 2 · Recall и память',
      title: 'Гибридный поиск Recall экономит контекст',
      subtitle: 'Векторы + FTS5 + обход связей находят точные факты без чтения десятков файлов.',
    },
    {
      id: 'mcp',
      badge: 'Шаг 3 · MCP-агенты',
      title: 'Подключение ИИ-агентов в один клик',
      subtitle: 'Claude, Cursor, VS Code и Antigravity работают с тем же .brain в реальном времени.',
    },
    {
      id: 'cartridges',
      badge: 'Шаг 4 · Картриджи и Obsidian',
      title: 'Изолированные профили .brain и импорт .md',
      subtitle: 'Держите отдельный мозг на каждый проект и переносите заметки из Obsidian.',
    },
  ];

  const LAYER_PREVIEW: Array<{ id: LayerFilter; label: string; colorClass: string; desc: string }> = [
    { id: 'all', label: 'Все', colorClass: 'bg-slate-400', desc: 'Весь граф целиком' },
    { id: 'core', label: 'Ядро', colorClass: 'bg-cyan-400', desc: 'Закреплённые правила (не забываются)' },
    { id: 'semantic', label: 'Семантика', colorClass: 'bg-indigo-500', desc: 'Архитектура, конфиги и факты' },
    { id: 'episodic', label: 'Эпизоды', colorClass: 'bg-emerald-500', desc: 'Багфиксы и события сессий' },
  ];

  const SAMPLE_QUERIES = ['sqlite', 'mcp', 'забывания'];

  let { open, onclose }: Props = $props();
  let stepIndex = $state(0);
  let sampleProbeMsg = $state('');

  const currentStep = $derived(STEPS[stepIndex] ?? STEPS[0]!);
  const isLastStep = $derived(stepIndex >= STEPS.length - 1);

  $effect(() => {
    if (open) {
      stepIndex = 0;
      sampleProbeMsg = '';
    }
  });

  function handleKeyDown(event: KeyboardEvent): void {
    if (!open) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      void onclose();
    }
  }

  async function trySampleRecall(q: string): Promise<void> {
    const res = await brainStore.recallThoughts(q);
    sampleProbeMsg =
      res.matchedNodeIds.length > 0
        ? `Запрос «${q}» активировал ${res.matchedNodeIds.length} узл. (~${res.estimatedTokensSaved} ток.)`
        : `По запросу «${q}» совпадений не найдено в текущем картридже`;
  }

  async function openMcpFromGuide(): Promise<void> {
    await onclose();
    brainStore.openMcpModal();
  }

  async function openCartridgesFromGuide(): Promise<void> {
    await onclose();
    brainStore.openCartridgesModal();
  }
</script>

<svelte:window onkeydown={handleKeyDown} />

{#if open}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-sm"
    role="dialog"
    aria-modal="true"
    aria-label="Гид для новичков CortexGraph"
  >
    <div
      class="flex w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-slate-700/80 bg-[#0c101a] text-slate-100 shadow-2xl"
    >
      <!-- Header -->
      <div class="flex items-start justify-between gap-3 border-b border-slate-800 px-5 py-4">
        <div class="min-w-0">
          <div class="flex items-center gap-2">
            <span
              class="rounded-full bg-cyan-500/15 px-2.5 py-0.5 font-mono text-[10px] font-semibold text-cyan-300 ring-1 ring-cyan-500/30"
            >
              {currentStep.badge}
            </span>
            <span class="font-mono text-[10px] text-slate-500">
              {stepIndex + 1} / {STEPS.length}
            </span>
          </div>
          <h2 class="mt-2 text-base font-semibold text-slate-50">{currentStep.title}</h2>
          <p class="mt-0.5 text-xs text-slate-400">{currentStep.subtitle}</p>
        </div>
        <button
          type="button"
          onclick={() => void onclose()}
          class="shrink-0 rounded-lg px-2 py-1 text-xs text-slate-400 transition hover:bg-slate-800 hover:text-slate-100"
          title="Закрыть гид"
        >
          ×
        </button>
      </div>

      <!-- Step progress bar -->
      <div class="grid grid-cols-4 gap-1.5 bg-[#06080d]/70 px-5 py-2.5">
        {#each STEPS as step, idx}
          <button
            type="button"
            onclick={() => (stepIndex = idx)}
            class="h-1.5 rounded-full transition {idx <= stepIndex
              ? 'bg-cyan-400'
              : 'bg-slate-800 hover:bg-slate-700'}"
            title={step.title}
            aria-label={step.badge}
          ></button>
        {/each}
      </div>

      <!-- Body -->
      <div class="space-y-4 p-5 text-xs leading-relaxed text-slate-300">
        {#if stepIndex === 0}
          <p>
            Каждый <strong class="text-slate-100">нейрон</strong> хранит факт, решение или багфикс, а
            <strong class="text-slate-100">синапсы</strong> связывают похожие темы. Незакреплённые узлы со
            временем затухают по кривой Эббингауза и в <span class="text-indigo-300">«Фазе сна»</span>
            уходят в <code class="rounded bg-slate-800 px-1 py-0.5 font-mono text-[11px]">archive</code>.
          </p>

          <div class="grid gap-2 sm:grid-cols-2">
            {#each LAYER_PREVIEW as layer}
              <button
                type="button"
                onclick={() => brainStore.setLayerFilter(layer.id)}
                class="flex items-start gap-2.5 rounded-xl border p-2.5 text-left transition {brainStore.layerFilter === layer.id
                  ? 'border-cyan-500/50 bg-cyan-500/10'
                  : 'border-slate-800 bg-[#06080d]/80 hover:border-slate-700'}"
              >
                <span class="mt-1 h-2.5 w-2.5 shrink-0 rounded-full {layer.colorClass}"></span>
                <div class="min-w-0">
                  <p class="font-mono text-[11px] font-semibold text-slate-100">
                    {layer.label} ({brainStore.layerCounts[layer.id]})
                  </p>
                  <p class="mt-0.5 text-[11px] text-slate-400">{layer.desc}</p>
                </div>
              </button>
            {/each}
          </div>

          <p class="text-[11px] text-slate-400">
            Совет: колесо мыши приближает граф, перетаскивание фона двигает камеру, а кнопка
            <span class="text-slate-200">Вместить</span> умещает все узлы в экран.
          </p>
        {:else if stepIndex === 1}
          <p>
            Поле ввода внизу экрана и кнопка <strong class="text-cyan-300">Recall</strong> запускают
            гибридный поиск: векторное сходство + полнотекстовый <code class="rounded bg-slate-800 px-1 font-mono text-[11px]">FTS5</code> +
            1–2 шага по синапсам. Найденные узлы и рёбра подсвечиваются на графе, а в углу появляется
            отладчик <span class="text-cyan-300">Трасса Recall</span>.
          </p>

          <div class="rounded-xl border border-slate-800 bg-[#06080d]/85 p-3 space-y-2">
            <p class="text-[11px] font-medium text-slate-300">Попробуйте прямо сейчас:</p>
            <div class="flex flex-wrap gap-1.5">
              {#each SAMPLE_QUERIES as q}
                <button
                  type="button"
                  onclick={() => void trySampleRecall(q)}
                  class="rounded-lg border border-cyan-500/30 bg-cyan-500/10 px-2.5 py-1 font-mono text-[11px] text-cyan-200 transition hover:bg-cyan-500/20"
                >
                  Recall: {q}
                </button>
              {/each}
            </div>
            {#if sampleProbeMsg}
              <p class="text-[11px] text-emerald-300">{sampleProbeMsg}</p>
            {/if}
          </div>

          <p class="text-[11px] text-slate-400">
            Если ничего не найдено — нажмите <span class="text-amber-300">+ Сохранить как нейрон</span> или
            откройте <kbd class="rounded border border-slate-700 bg-slate-900 px-1 py-0.5 font-mono text-[10px]">Ctrl+K</kbd> для быстрого перехода.
          </p>
        {:else if stepIndex === 2}
          <p>
            CortexGraph работает как встроенный <strong class="text-slate-100">MCP-сервер</strong>
            (<code class="rounded bg-slate-800 px-1 font-mono text-[11px]">--mcp-stdio</code>). Когда
            агент вызывает <code class="rounded bg-slate-800 px-1 font-mono text-[11px]">memory_recall</code>
            или <code class="rounded bg-slate-800 px-1 font-mono text-[11px]">memory_commit</code>, вы видите
            живые импульсы на графе и реальную экономию токенов в верхнем HUD.
          </p>

          <div class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-800 bg-[#06080d]/85 p-3">
            <div>
              <p class="text-xs font-semibold text-slate-100">Статус MCP-клиентов</p>
              <p class="mt-0.5 text-[11px] text-slate-400">
                {#if brainStore.mcpSummary}
                  Подключено: <span class="font-mono text-emerald-300">{brainStore.mcpConnectedCount}/{brainStore.mcpSummary.clients.length}</span>
                  (Claude, Cursor, VS Code, Antigravity)
                {:else}
                  Безопасное слияние JSON-конфигов без перезаписи других серверов
                {/if}
              </p>
            </div>
            <button
              type="button"
              onclick={() => void openMcpFromGuide()}
              class="rounded-lg bg-indigo-500/20 px-3 py-1.5 text-[11px] font-semibold text-indigo-200 ring-1 ring-indigo-400/35 transition hover:bg-indigo-500/30"
            >
              Открыть MCP-агенты
            </button>
          </div>
        {:else}
          <p>
            Храните отдельные знания для каждого проекта в переносимых файлах
            <code class="rounded bg-slate-800 px-1 font-mono text-[11px]">.brain</code>. Привяжите папку
            проекта к картриджу — и MCP-агент сам выберет нужный мозг по рабочей директории.
          </p>
          <p>
            А если у вас уже есть заметки в <strong class="text-slate-100">Obsidian Vault</strong>,
            импортируйте папку <code class="rounded bg-slate-800 px-1 font-mono text-[11px]">.md</code> в
            один клик: YAML-теги и ссылки <code class="rounded bg-slate-800 px-1 font-mono text-[11px]">[[wikilinks]]</code>
            автоматически превратятся в нейроны и синапсы.
          </p>

          <div class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-800 bg-[#06080d]/85 p-3">
            <div>
              <p class="text-xs font-semibold text-slate-100">Активный профиль: {brainStore.activeBrainName}</p>
              <p class="mt-0.5 text-[11px] text-slate-400">
                Создание профилей, экспорт VACUUM INTO и импорт из Obsidian
              </p>
            </div>
            <button
              type="button"
              onclick={() => void openCartridgesFromGuide()}
              class="rounded-lg bg-cyan-500/15 px-3 py-1.5 text-[11px] font-semibold text-cyan-200 ring-1 ring-cyan-400/30 transition hover:bg-cyan-500/25"
            >
              Картриджи и Obsidian
            </button>
          </div>
        {/if}
      </div>

      <!-- Footer -->
      <div class="flex items-center justify-between border-t border-slate-800 bg-[#06080d]/60 px-5 py-3.5">
        <button
          type="button"
          onclick={() => void onclose()}
          class="rounded-lg px-2.5 py-1.5 text-xs text-slate-400 transition hover:bg-slate-800 hover:text-slate-200"
        >
          Пропустить
        </button>

        <div class="flex items-center gap-2">
          {#if stepIndex > 0}
            <button
              type="button"
              onclick={() => (stepIndex -= 1)}
              class="rounded-xl border border-slate-700 bg-slate-900 px-3 py-1.5 text-xs font-medium text-slate-200 transition hover:bg-slate-800"
            >
              Назад
            </button>
          {/if}

          {#if isLastStep}
            <button
              type="button"
              onclick={() => void onclose()}
              class="rounded-xl bg-cyan-500 px-4 py-1.5 text-xs font-semibold text-slate-950 transition hover:bg-cyan-400"
            >
              Начать работу
            </button>
          {:else}
            <button
              type="button"
              onclick={() => (stepIndex += 1)}
              class="rounded-xl bg-cyan-500 px-4 py-1.5 text-xs font-semibold text-slate-950 transition hover:bg-cyan-400"
            >
              Далее
            </button>
          {/if}
        </div>
      </div>
    </div>
  </div>
{/if}
