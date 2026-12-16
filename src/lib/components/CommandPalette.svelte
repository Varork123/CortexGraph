<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';

  interface PaletteItem {
    id: string;
    group: 'action' | 'node' | 'cartridge';
    title: string;
    subtitle: string;
    badge: string;
    run: () => void | Promise<void>;
  }

  let query = $state('');
  let activeIndex = $state(0);
  let inputEl = $state<HTMLInputElement | null>(null);

  const open = $derived(brainStore.showCommandPalette);

  $effect(() => {
    if (open) {
      query = '';
      activeIndex = 0;
      void brainStore.refreshCartridges();
      requestAnimationFrame(() => {
        inputEl?.focus();
      });
    }
  });

  const items = $derived.by<PaletteItem[]>(() => {
    const q = query.trim().toLowerCase();
    const result: PaletteItem[] = [];

    const actions: PaletteItem[] = [
      {
        id: 'act-create-node',
        group: 'action',
        title: 'Создать новый нейрон',
        subtitle: 'Открыть форму создания памяти в ThoughtBar',
        badge: 'Создать',
        run: () => {
          brainStore.toggleCommandPalette(false);
          brainStore.requestAddNeuronForm(false);
        },
      },
      {
        id: 'act-health',
        group: 'action',
        title: 'Здоровье мозга и снимки отката (.brain)',
        subtitle: 'Риск забывания, противоречия, свежесть файлов и восстановление из снимка',
        badge: 'Здоровье',
        run: () => {
          brainStore.toggleCommandPalette(false);
          brainStore.openHealthModal();
        },
      },
      {
        id: 'act-scan-project',
        group: 'action',
        title: 'Сканировать структуру проекта (Паспорт)',
        subtitle: 'Создать/обновить паспорт проекта и модули с привязкой к файлам',
        badge: 'Сканер',
        run: async () => {
          brainStore.toggleCommandPalette(false);
          await brainStore.scanProjectStructure();
        },
      },
      {
        id: 'act-create-snapshot',
        group: 'action',
        title: 'Создать снимок активного .brain',
        subtitle: 'Сохранить точку восстановления перед изменениями',
        badge: 'Снимок',
        run: async () => {
          brainStore.toggleCommandPalette(false);
          await brainStore.createSnapshot('manual');
        },
      },
      {
        id: 'act-sleep',
        group: 'action',
        title: 'Запустить «Фазу сна»',
        subtitle: 'Авто-снимок, дедупликация, перенос синапсов и архивация слабых узлов',
        badge: 'Сон',
        run: async () => {
          brainStore.toggleCommandPalette(false);
          await brainStore.runSleepPhase();
        },
      },
      {
        id: 'act-multiselect',
        group: 'action',
        title: brainStore.multiSelectMode
          ? 'Выключить режим мультивыбора'
          : 'Включить режим мультивыбора узлов',
        subtitle: 'Выбор нескольких нейронов кликом или рамкой для массовых действий',
        badge: 'Выбор',
        run: () => {
          brainStore.toggleCommandPalette(false);
          brainStore.setMultiSelectMode(!brainStore.multiSelectMode);
        },
      },
      {
        id: 'act-reset-cam',
        group: 'action',
        title: 'Сбросить камеру графа',
        subtitle: 'Центрировать граф и сбросить масштаб на 100%',
        badge: 'Граф',
        run: () => {
          brainStore.toggleCommandPalette(false);
          brainStore.requestCameraReset();
        },
      },
      {
        id: 'act-cartridges',
        group: 'action',
        title: 'Картриджи .brain, шаблоны и импорт Obsidian',
        subtitle: 'Создать по шаблону, переключить или импортировать папку Markdown',
        badge: 'Базы',
        run: () => {
          brainStore.toggleCommandPalette(false);
          brainStore.openCartridgesModal();
        },
      },
      {
        id: 'act-mcp',
        group: 'action',
        title: 'Подключить MCP-агентов',
        subtitle: 'Claude Desktop, Claude Code, Cursor, VS Code, Antigravity',
        badge: 'MCP',
        run: () => {
          brainStore.toggleCommandPalette(false);
          brainStore.openMcpModal();
        },
      },
      {
        id: 'act-onboarding',
        group: 'action',
        title: 'Гид для новичков',
        subtitle: 'Интерактивное знакомство с графом, Recall, MCP и картриджами',
        badge: 'Гид',
        run: () => {
          brainStore.toggleCommandPalette(false);
          brainStore.openOnboarding();
        },
      },
    ];

    for (const act of actions) {
      if (!q || `${act.title} ${act.subtitle} ${act.badge}`.toLowerCase().includes(q)) {
        result.push(act);
      }
    }

    if (brainStore.cartridgeRegistry) {
      for (const c of brainStore.cartridgeRegistry.cartridges) {
        if (
          !q ||
          `${c.name} ${c.projectPath ?? ''} switch cartridge`.toLowerCase().includes(q)
        ) {
          result.push({
            id: `cart-${c.path}`,
            group: 'cartridge',
            title: `Переключить на ${c.name}`,
            subtitle: c.isActive
              ? 'Активный картридж'
              : c.projectPath
                ? `Проект: ${c.projectPath}`
                : `${c.nodeCount} узл.`,
            badge: c.isActive ? 'Активен' : '.brain',
            run: async () => {
              brainStore.toggleCommandPalette(false);
              if (!c.isActive && c.exists) {
                await brainStore.switchCartridge(c.path);
              }
            },
          });
        }
      }
    }

    const matchingNodes = brainStore.nodes.filter((n) =>
      !q ? true : `${n.title} ${n.content} ${n.nodeType} ${n.id}`.toLowerCase().includes(q)
    );
    for (const node of matchingNodes.slice(0, 12)) {
      result.push({
        id: `node-${node.id}`,
        group: 'node',
        title: node.title,
        subtitle: node.content.replace(/\s+/g, ' ').slice(0, 96),
        badge: node.nodeType,
        run: () => {
          brainStore.toggleCommandPalette(false);
          if (brainStore.layerFilter !== 'all' && brainStore.layerFilter !== node.nodeType) {
            brainStore.setLayerFilter('all');
          }
          brainStore.selectNode(node.id);
        },
      });
    }

    return result;
  });

  $effect(() => {
    if (activeIndex >= items.length) {
      activeIndex = Math.max(0, items.length - 1);
    }
  });

  function executeItem(item: PaletteItem | undefined): void {
    if (!item) return;
    void item.run();
  }

  function handleKeyDown(event: KeyboardEvent): void {
    if (!open) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      brainStore.toggleCommandPalette(false);
    } else if (event.key === 'ArrowDown') {
      event.preventDefault();
      if (items.length > 0) {
        activeIndex = (activeIndex + 1) % items.length;
      }
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      if (items.length > 0) {
        activeIndex = (activeIndex - 1 + items.length) % items.length;
      }
    } else if (event.key === 'Enter') {
      event.preventDefault();
      executeItem(items[activeIndex]);
    }
  }
</script>

{#if open}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="fixed inset-0 z-50 flex items-start justify-center bg-black/65 px-4 pt-20 backdrop-blur-sm"
    onkeydown={handleKeyDown}
    onclick={(e) => {
      if (e.target === e.currentTarget) {
        brainStore.toggleCommandPalette(false);
      }
    }}
  >
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Командная палитра CortexGraph"
      class="w-full max-w-xl overflow-hidden rounded-2xl border border-slate-700/80 bg-[#0c101a]/98 text-slate-100 shadow-2xl"
    >
      <div class="flex items-center gap-2.5 border-b border-slate-800 px-4 py-3">
        <span class="font-mono text-xs text-cyan-400">⌘K</span>
        <input
          bind:this={inputEl}
          type="text"
          bind:value={query}
          placeholder="Поиск нейронов, команд, «Фаза сна», переключение .brain..."
          class="min-w-0 flex-1 bg-transparent text-sm text-slate-100 placeholder:text-slate-500 outline-none"
        />
        <kbd class="rounded border border-slate-700 bg-slate-900 px-1.5 py-0.5 font-mono text-[10px] text-slate-400">
          Esc
        </kbd>
      </div>

      <div class="max-h-96 overflow-y-auto p-2">
        {#if items.length === 0}
          <p class="px-3 py-6 text-center text-xs text-slate-500">
            Совпадений не найдено.
          </p>
        {:else}
          <ul class="space-y-1">
            {#each items as item, idx}
              <li>
                <button
                  type="button"
                  onmouseenter={() => (activeIndex = idx)}
                  onclick={() => executeItem(item)}
                  class="flex w-full items-center justify-between gap-3 rounded-xl px-3 py-2 text-left transition {idx === activeIndex
                    ? 'bg-cyan-500/15 text-slate-50 ring-1 ring-cyan-500/40'
                    : 'text-slate-300 hover:bg-slate-800/70'}"
                >
                  <div class="min-w-0 flex-1">
                    <p class="truncate text-xs font-semibold">{item.title}</p>
                    <p class="mt-0.5 truncate text-[11px] text-slate-400">{item.subtitle}</p>
                  </div>
                  <span
                    class="shrink-0 rounded-md px-2 py-0.5 font-mono text-[10px] {item.group === 'action'
                      ? 'bg-indigo-500/20 text-indigo-300'
                      : item.group === 'cartridge'
                        ? 'bg-emerald-500/15 text-emerald-300'
                        : 'bg-slate-800 text-cyan-300'}"
                  >
                    {item.badge}
                  </span>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>

      <div class="flex items-center justify-between border-t border-slate-800/80 px-4 py-2 text-[10px] text-slate-500">
        <span>↑↓ выбор · Enter выполнить</span>
        <span>Ctrl+K / ⌘K</span>
      </div>
    </div>
  </div>
{/if}
