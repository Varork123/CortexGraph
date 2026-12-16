<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';
  import type { GraphNodeSim, LayerFilter, MemoryNode, NodeType } from '../types/graph';

  const LAYER_FILTERS: Array<{ id: LayerFilter; label: string }> = [
    { id: 'all', label: 'all' },
    { id: 'core', label: 'core' },
    { id: 'semantic', label: 'semantic' },
    { id: 'episodic', label: 'episodic' },
    { id: 'archive', label: 'archive' },
  ];

  const NODE_COLORS: Record<NodeType, { fill: string; glow: string; ring: string }> = {
    core: {
      fill: '#22d3ee',
      glow: 'rgba(34, 211, 238, 0.45)',
      ring: '#67e8f9',
    },
    semantic: {
      fill: '#6366f1',
      glow: 'rgba(99, 102, 241, 0.4)',
      ring: '#a5b4fc',
    },
    episodic: {
      fill: '#10b981',
      glow: 'rgba(16, 185, 129, 0.35)',
      ring: '#6ee7b7',
    },
    archive: {
      fill: '#64748b',
      glow: 'rgba(100, 116, 139, 0.2)',
      ring: '#94a3b8',
    },
  };

  let containerEl = $state<HTMLDivElement | null>(null);
  let canvasEl = $state<HTMLCanvasElement | null>(null);
  let width = $state(900);
  let height = $state(640);
  let hoveredNodeId = $state<string | null>(null);
  let pointerX = $state<number>(0);
  let pointerY = $state<number>(0);
  let traceExpanded = $state(true);

  const simMap = new Map<string, GraphNodeSim>();

  let draggingId: string | null = null;
  let dragOffsetX = 0;
  let dragOffsetY = 0;
  let pointerMoved = false;

  function ensureSimNodes(nodes: MemoryNode[]): void {
    const activeIds = new Set(nodes.map((n) => n.id));
    for (const key of simMap.keys()) {
      if (!activeIds.has(key)) {
        simMap.delete(key);
      }
    }

    const cx = width / 2;
    const cy = height / 2;
    nodes.forEach((node, idx) => {
      if (!simMap.has(node.id)) {
        const angle = (idx / Math.max(1, nodes.length)) * Math.PI * 2;
        const radiusDist = node.nodeType === 'core' ? 95 : 175 + (idx % 3) * 35;
        simMap.set(node.id, {
          id: node.id,
          x: cx + Math.cos(angle) * radiusDist,
          y: cy + Math.sin(angle) * radiusDist,
          vx: 0,
          vy: 0,
          radius: node.nodeType === 'core' ? 17 : node.nodeType === 'archive' ? 10 : 13,
          activation: 0,
        });
      } else {
        const existing = simMap.get(node.id);
        if (existing) {
          existing.radius = node.nodeType === 'core' ? 17 : node.nodeType === 'archive' ? 10 : 13;
        }
      }
    });
  }

  function stepPhysics(visibleIds: Set<string>): void {
    const nodes = brainStore.nodes;
    const edges = brainStore.edges;
    ensureSimNodes(nodes);

    const sims: GraphNodeSim[] = [];
    for (const id of visibleIds) {
      const sim = simMap.get(id);
      if (sim) sims.push(sim);
    }

    const cx = width / 2;
    const cy = height / 2;

    // Pairwise Coulomb repulsion across visible nodes
    for (let i = 0; i < sims.length; i += 1) {
      const a = sims[i];
      if (!a) continue;
      for (let j = i + 1; j < sims.length; j += 1) {
        const b = sims[j];
        if (!b) continue;
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const distSq = dx * dx + dy * dy + 0.01;
        const dist = Math.sqrt(distSq);
        const force = 5200 / distSq;
        const fx = (dx / dist) * force;
        const fy = (dy / dist) * force;
        if (a.id !== draggingId) {
          a.vx -= fx;
          a.vy -= fy;
        }
        if (b.id !== draggingId) {
          b.vx += fx;
          b.vy += fy;
        }
      }
    }

    // Hooke spring attraction along visible synapses
    for (const edge of edges) {
      if (!visibleIds.has(edge.sourceId) || !visibleIds.has(edge.targetId)) continue;
      const a = simMap.get(edge.sourceId);
      const b = simMap.get(edge.targetId);
      if (!a || !b) continue;
      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const dist = Math.sqrt(dx * dx + dy * dy) || 1;
      const targetLength = 155 - edge.weight * 40;
      const stretch = (dist - targetLength) * (0.014 + edge.weight * 0.01);
      const fx = (dx / dist) * stretch;
      const fy = (dy / dist) * stretch;

      if (a.id !== draggingId) {
        a.vx += fx;
        a.vy += fy;
      }
      if (b.id !== draggingId) {
        b.vx -= fx;
        b.vy -= fy;
      }
    }

    const highlighted = new Set(brainStore.highlightedNodeIds);
    const searchMatched = new Set(brainStore.searchMatchedIds);
    for (const sim of sims) {
      const isActive = highlighted.has(sim.id) || searchMatched.has(sim.id);
      sim.activation += ((isActive ? 1 : 0) - sim.activation) * 0.14;

      if (sim.id === draggingId) {
        sim.vx = 0;
        sim.vy = 0;
        continue;
      }

      sim.vx += (cx - sim.x) * 0.0045;
      sim.vy += (cy - sim.y) * 0.0045;
      sim.vx *= 0.86;
      sim.vy *= 0.86;
      sim.x = Math.max(40, Math.min(width - 40, sim.x + sim.vx));
      sim.y = Math.max(40, Math.min(height - 40, sim.y + sim.vy));
    }
  }

  function renderFrame(now: number): void {
    const canvas = canvasEl;
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    const visibleNodes = brainStore.visibleNodes;
    const visibleIds = new Set(visibleNodes.map((n) => n.id));

    stepPhysics(visibleIds);
    brainStore.pruneExpiredPulses(now);

    const dpr = window.devicePixelRatio || 1;
    const targetW = Math.floor(width * dpr);
    const targetH = Math.floor(height * dpr);
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }

    ctx.save();
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, width, height);

    // Subtle neural background grid
    ctx.strokeStyle = 'rgba(148, 163, 184, 0.04)';
    ctx.lineWidth = 1;
    const step = 48;
    for (let x = 0; x < width; x += step) {
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, height);
      ctx.stroke();
    }
    for (let y = 0; y < height; y += step) {
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(width, y);
      ctx.stroke();
    }

    const selectedId = brainStore.selectedNodeId;
    const highlighted = new Set(brainStore.highlightedNodeIds);
    const contradictions = new Set(brainStore.contradictionNodeIds);
    const searchMatched = new Set(brainStore.searchMatchedIds);
    const hasSearchQuery = brainStore.canvasSearch.trim().length > 0;

    // Draw synapses between visible nodes
    for (const edge of brainStore.edges) {
      if (!visibleIds.has(edge.sourceId) || !visibleIds.has(edge.targetId)) continue;
      const a = simMap.get(edge.sourceId);
      const b = simMap.get(edge.targetId);
      if (!a || !b) continue;

      const isContradiction = edge.relation === 'contradicts';
      const isFixes = edge.relation === 'fixes';
      const isPartOf = edge.relation === 'part_of';
      const isActive =
        edge.sourceId === selectedId ||
        edge.targetId === selectedId ||
        (highlighted.has(edge.sourceId) && highlighted.has(edge.targetId));

      ctx.save();
      ctx.beginPath();
      if (isContradiction) {
        ctx.setLineDash([5, 4]);
      }
      ctx.moveTo(a.x, a.y);
      ctx.lineTo(b.x, b.y);
      ctx.lineWidth = isContradiction
        ? 1.6
        : isActive
          ? 1.4 + edge.weight * 1.8
          : 0.7 + edge.weight * 1.1;
      ctx.strokeStyle = isContradiction
        ? 'rgba(244, 63, 94, 0.72)'
        : isFixes
          ? isActive
            ? `rgba(16, 185, 129, ${0.45 + edge.weight * 0.45})`
            : `rgba(16, 185, 129, ${0.2 + edge.weight * 0.25})`
          : isPartOf
            ? isActive
              ? `rgba(167, 139, 250, ${0.45 + edge.weight * 0.45})`
              : `rgba(167, 139, 250, ${0.18 + edge.weight * 0.25})`
            : isActive
              ? `rgba(56, 189, 248, ${0.35 + edge.weight * 0.45})`
              : `rgba(148, 163, 184, ${0.12 + edge.weight * 0.22})`;
      ctx.stroke();
      ctx.restore();
    }

    // Draw interactive canvas linking preview line
    if (brainStore.linkingFromNodeId) {
      const srcSim = simMap.get(brainStore.linkingFromNodeId);
      if (srcSim) {
        const hoverSim = hoveredNodeId ? simMap.get(hoveredNodeId) : null;
        const tx = hoverSim ? hoverSim.x : pointerX;
        const ty = hoverSim ? hoverSim.y : pointerY;
        ctx.save();
        ctx.beginPath();
        ctx.setLineDash([6, 4]);
        ctx.moveTo(srcSim.x, srcSim.y);
        ctx.lineTo(tx, ty);
        ctx.lineWidth = 2;
        ctx.strokeStyle = 'rgba(34, 211, 238, 0.8)';
        ctx.stroke();
        ctx.beginPath();
        ctx.arc(srcSim.x, srcSim.y, srcSim.radius + 9, 0, Math.PI * 2);
        ctx.stroke();
        ctx.restore();
      }
    }

    // Draw traveling synapse pulses
    for (const pulse of brainStore.pulses) {
      if (!visibleIds.has(pulse.sourceId) || !visibleIds.has(pulse.targetId)) continue;
      const a = simMap.get(pulse.sourceId);
      const b = simMap.get(pulse.targetId);
      if (!a || !b) continue;

      const px = a.x + (b.x - a.x) * pulse.progress;
      const py = a.y + (b.y - a.y) * pulse.progress;
      const alpha = Math.sin(pulse.progress * Math.PI) * pulse.intensity;

      ctx.beginPath();
      ctx.arc(px, py, 4.5, 0, Math.PI * 2);
      ctx.fillStyle = `rgba(34, 211, 238, ${alpha})`;
      ctx.shadowColor = '#22d3ee';
      ctx.shadowBlur = 14;
      ctx.fill();
      ctx.shadowBlur = 0;
    }

    // Draw visible neuron nodes
    for (const node of visibleNodes) {
      const sim = simMap.get(node.id);
      if (!sim) continue;

      const palette = NODE_COLORS[node.nodeType];
      const isSelected = node.id === selectedId;
      const isHovered = node.id === hoveredNodeId;
      const isMatched = highlighted.has(node.id);
      const isSearchHit = searchMatched.has(node.id);
      const isContradiction = contradictions.has(node.id);

      let opacity = Math.max(0.24, Math.min(1, 0.25 + node.retention * 0.75));
      if (hasSearchQuery && !isSearchHit && !isSelected) {
        opacity *= 0.28;
      }

      const r = sim.radius + (isSelected ? 3 : isHovered ? 2 : 0) + sim.activation * 3;

      ctx.save();
      ctx.globalAlpha = opacity;

      if (isContradiction) {
        const pulseScale = 0.5 + 0.5 * Math.sin(now / 180);
        ctx.beginPath();
        ctx.arc(sim.x, sim.y, r + 10 + pulseScale * 4, 0, Math.PI * 2);
        ctx.fillStyle = 'rgba(244, 63, 94, 0.34)';
        ctx.fill();
      } else if (isSearchHit) {
        ctx.beginPath();
        ctx.arc(sim.x, sim.y, r + 10, 0, Math.PI * 2);
        ctx.fillStyle = 'rgba(251, 191, 36, 0.36)';
        ctx.fill();
      } else if (isSelected || isMatched || node.nodeType === 'core') {
        ctx.beginPath();
        ctx.arc(sim.x, sim.y, r + 9, 0, Math.PI * 2);
        ctx.fillStyle = palette.glow;
        ctx.fill();
      }

      ctx.beginPath();
      ctx.arc(sim.x, sim.y, r, 0, Math.PI * 2);
      ctx.fillStyle = palette.fill;
      ctx.fill();

      if (isContradiction) {
        ctx.lineWidth = 2.2;
        ctx.strokeStyle = '#fb7185';
        ctx.stroke();
      } else if (isSearchHit) {
        ctx.lineWidth = 2.2;
        ctx.strokeStyle = '#fbbf24';
        ctx.stroke();
      } else if (isSelected || node.pinned) {
        ctx.lineWidth = isSelected ? 2.4 : 1.5;
        ctx.strokeStyle = isSelected ? '#f8fafc' : palette.ring;
        ctx.stroke();
      }

      ctx.font = isSelected
        ? '600 12px ui-sans-serif, system-ui, sans-serif'
        : '500 11px ui-sans-serif, system-ui, sans-serif';
      ctx.textAlign = 'center';
      ctx.fillStyle = isSelected || isHovered || isSearchHit ? '#f8fafc' : 'rgba(226, 232, 240, 0.85)';
      ctx.fillText(node.title, sim.x, sim.y + r + 15);

      ctx.restore();
    }

    ctx.restore();
  }

  function findVisibleNodeAt(x: number, y: number): GraphNodeSim | null {
    const visible = brainStore.visibleNodes;
    for (let i = visible.length - 1; i >= 0; i -= 1) {
      const node = visible[i];
      if (!node) continue;
      const sim = simMap.get(node.id);
      if (!sim) continue;
      const dx = x - sim.x;
      const dy = y - sim.y;
      if (dx * dx + dy * dy <= (sim.radius + 8) * (sim.radius + 8)) {
        return sim;
      }
    }
    return null;
  }

  function getCanvasCoords(event: PointerEvent): { x: number; y: number } {
    const rect = canvasEl?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return {
      x: event.clientX - rect.left,
      y: event.clientY - rect.top,
    };
  }

  function handlePointerDown(event: PointerEvent): void {
    const { x, y } = getCanvasCoords(event);
    pointerX = x;
    pointerY = y;
    const hit = findVisibleNodeAt(x, y);
    pointerMoved = false;
    if (hit) {
      draggingId = hit.id;
      dragOffsetX = hit.x - x;
      dragOffsetY = hit.y - y;
      canvasEl?.setPointerCapture(event.pointerId);
    } else if (brainStore.linkingFromNodeId) {
      brainStore.cancelCanvasLink();
    } else {
      brainStore.selectNode(null);
    }
  }

  function handlePointerMove(event: PointerEvent): void {
    const { x, y } = getCanvasCoords(event);
    pointerX = x;
    pointerY = y;
    if (draggingId) {
      const sim = simMap.get(draggingId);
      if (sim) {
        pointerMoved = true;
        sim.x = Math.max(32, Math.min(width - 32, x + dragOffsetX));
        sim.y = Math.max(32, Math.min(height - 32, y + dragOffsetY));
      }
      return;
    }

    const hit = findVisibleNodeAt(x, y);
    hoveredNodeId = hit ? hit.id : null;
  }

  function handlePointerUp(event: PointerEvent): void {
    if (draggingId) {
      if (!pointerMoved) {
        if (brainStore.linkingFromNodeId && draggingId !== brainStore.linkingFromNodeId) {
          void brainStore.completeCanvasLink(draggingId);
        } else {
          brainStore.selectNode(draggingId);
        }
      }
      draggingId = null;
      if (canvasEl?.hasPointerCapture(event.pointerId)) {
        canvasEl.releasePointerCapture(event.pointerId);
      }
    }
  }

  $effect(() => {
    const container = containerEl;
    if (!container) return;

    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      width = Math.max(320, Math.floor(entry.contentRect.width));
      height = Math.max(240, Math.floor(entry.contentRect.height));
    });
    observer.observe(container);

    let rafId = 0;
    const loop = (now: number): void => {
      renderFrame(now);
      rafId = requestAnimationFrame(loop);
    };
    rafId = requestAnimationFrame(loop);

    const onKeyDown = (e: KeyboardEvent): void => {
      if (e.key === 'Escape' && brainStore.linkingFromNodeId) {
        brainStore.cancelCanvasLink();
      }
    };
    window.addEventListener('keydown', onKeyDown);

    return () => {
      window.removeEventListener('keydown', onKeyDown);
      observer.disconnect();
      cancelAnimationFrame(rafId);
    };
  });
</script>

<div bind:this={containerEl} class="relative h-full w-full overflow-hidden bg-[#06080d]">
  <canvas
    bind:this={canvasEl}
    class="block h-full w-full touch-none {hoveredNodeId ? 'cursor-pointer' : 'cursor-default'}"
    onpointerdown={handlePointerDown}
    onpointermove={handlePointerMove}
    onpointerup={handlePointerUp}
    onpointercancel={handlePointerUp}
  ></canvas>

  <!-- Top-left Layer Filters + Live Node Highlight Search -->
  <div
    class="absolute left-4 top-3 z-10 flex flex-wrap items-center gap-2 rounded-xl border border-slate-800/90 bg-[#0c101a]/88 p-1.5 backdrop-blur-md"
  >
    <div class="flex items-center gap-1">
      {#each LAYER_FILTERS as filter}
        <button
          type="button"
          onclick={() => brainStore.setLayerFilter(filter.id)}
          class="rounded-lg px-2 py-1 text-[11px] font-medium transition {brainStore.layerFilter === filter.id
            ? 'bg-cyan-500/20 text-cyan-200 ring-1 ring-cyan-400/40'
            : 'text-slate-400 hover:bg-slate-800/80 hover:text-slate-200'}"
        >
          {filter.label}
          <span class="ml-0.5 font-mono text-[10px] opacity-70">
            {brainStore.layerCounts[filter.id]}
          </span>
        </button>
      {/each}
    </div>

    <div class="h-4 w-px bg-slate-800"></div>

    <div class="flex items-center gap-1.5 px-1">
      <input
        type="text"
        value={brainStore.canvasSearch}
        oninput={(e) => brainStore.setCanvasSearch(e.currentTarget.value)}
        placeholder="Фильтр / подсветка..."
        class="w-36 bg-transparent text-[11px] text-slate-100 placeholder:text-slate-500 outline-none"
      />
      {#if brainStore.canvasSearch.trim().length > 0}
        <span class="font-mono text-[10px] text-amber-300">
          {brainStore.searchMatchedIds.length}
        </span>
        <button
          type="button"
          onclick={() => brainStore.setCanvasSearch('')}
          class="rounded px-1 text-[11px] text-slate-400 hover:bg-slate-800 hover:text-slate-100"
          title="Очистить подсветку"
        >
          ×
        </button>
      {/if}
    </div>
  </div>

  {#if brainStore.linkingFromNodeId}
    <div
      class="absolute left-1/2 top-16 z-20 flex -translate-x-1/2 items-center gap-2.5 rounded-xl border border-cyan-400/50 bg-[#0c101a]/95 px-3.5 py-2 text-xs text-cyan-100 shadow-xl backdrop-blur-md"
    >
      <span class="h-2 w-2 animate-pulse rounded-full bg-cyan-400"></span>
      <span>
        Кликните второй нейрон на графе для связи
        <code class="rounded bg-slate-800 px-1 py-0.5 font-mono text-[11px] text-cyan-300">
          {brainStore.linkingRelation}
        </code>
      </span>
      <button
        type="button"
        onclick={() => brainStore.cancelCanvasLink()}
        class="rounded-md bg-slate-800 px-2 py-0.5 text-[11px] text-slate-300 hover:bg-slate-700"
      >
        Отмена (Esc)
      </button>
    </div>
  {/if}

  {#if brainStore.visibleNodes.length === 0}
    <div class="pointer-events-none absolute inset-0 z-10 flex items-center justify-center p-6">
      <div
        class="pointer-events-auto max-w-md rounded-2xl border border-slate-800 bg-[#0c101a]/92 p-5 text-center shadow-2xl backdrop-blur-md space-y-3"
      >
        {#if brainStore.nodes.length > 0}
          <p class="text-sm font-semibold text-slate-100">
            В слое «{brainStore.layerFilter}» пока нет нейронов
          </p>
          <p class="text-xs text-slate-400">
            Всего в активном мозге {brainStore.nodes.length} узл. Переключите фильтр на all, чтобы увидеть весь граф.
          </p>
          <button
            type="button"
            onclick={() => brainStore.setLayerFilter('all')}
            class="rounded-xl bg-cyan-500 px-4 py-1.5 text-xs font-semibold text-slate-950 transition hover:bg-cyan-400"
          >
            Показать все ({brainStore.nodes.length})
          </button>
        {:else}
          <p class="text-sm font-semibold text-slate-100">
            База {brainStore.activeBrainName} пока пуста
          </p>
          <p class="text-xs text-slate-400">
            Создайте первый нейрон вручную или загрузите стартовый граф знаний CortexGraph.
          </p>
          <div class="flex flex-wrap items-center justify-center gap-2 pt-1">
            <button
              type="button"
              onclick={() => brainStore.resetActiveBrain(true)}
              class="rounded-xl bg-cyan-500 px-3.5 py-1.5 text-xs font-semibold text-slate-950 transition hover:bg-cyan-400"
            >
              Загрузить стартовый граф
            </button>
            <button
              type="button"
              onclick={() => brainStore.requestAddNeuronForm(false)}
              class="rounded-xl border border-slate-700 bg-slate-900 px-3.5 py-1.5 text-xs font-semibold text-slate-200 transition hover:bg-slate-800"
            >
              + Создать нейрон
            </button>
          </div>
        {/if}
      </div>
    </div>
  {/if}

  <!-- Thought Debugger / Recall Trace Overlay -->
  {#if brainStore.lastRecallTrace}
    {@const trace = brainStore.lastRecallTrace}
    <div
      class="absolute left-4 bottom-24 z-10 w-80 overflow-hidden rounded-xl border border-slate-800/90 bg-[#0c101a]/90 text-xs backdrop-blur-md shadow-xl"
    >
      <div class="flex items-center justify-between border-b border-slate-800/80 px-3 py-2">
        <div class="flex items-center gap-2 min-w-0">
          <span class="text-[10px] font-semibold tracking-wider text-cyan-400 uppercase">
            Recall trace
          </span>
          <span
            class="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-slate-300 uppercase"
          >
            {trace.source}
          </span>
          <span class="font-mono text-[10px] text-emerald-400">
            +{trace.estimatedTokensSaved} ток.
          </span>
        </div>
        <div class="flex items-center gap-1">
          <button
            type="button"
            onclick={() => brainStore.replayTracePulses()}
            class="rounded px-1.5 py-0.5 text-[10px] text-cyan-300 hover:bg-slate-800"
            title="Повторить импульсы"
          >
            Импульс
          </button>
          <button
            type="button"
            onclick={() => (traceExpanded = !traceExpanded)}
            class="rounded px-1.5 py-0.5 text-[10px] text-slate-400 hover:bg-slate-800"
          >
            {traceExpanded ? '−' : '+'}
          </button>
        </div>
      </div>

      {#if traceExpanded}
        <div class="max-h-52 space-y-2 overflow-y-auto p-2.5">
          <p class="truncate font-mono text-[11px] text-slate-300" title={trace.query}>
            "{trace.query}"
          </p>

          <div class="space-y-1">
            {#each trace.hits as hit}
              <button
                type="button"
                onclick={() => brainStore.selectNode(hit.id)}
                class="flex w-full items-center justify-between gap-2 rounded-lg bg-[#06080d]/80 px-2 py-1 text-left transition hover:bg-slate-800/70"
              >
                <span class="truncate text-[11px] text-slate-200">{hit.title}</span>
                <span class="shrink-0 font-mono text-[10px] text-cyan-300">
                  hop {hit.hop} · {hit.score.toFixed(3)}
                </span>
              </button>
            {/each}
          </div>

          {#if trace.edges.length > 0}
            <div class="border-t border-slate-800/70 pt-1.5 space-y-1">
              <p class="text-[10px] text-slate-400">Пройденные синапсы ({trace.edges.length}):</p>
              {#each trace.edges.slice(0, 4) as edge}
                <p class="truncate font-mono text-[10px] text-slate-400">
                  {edge.sourceTitle} → {edge.targetTitle}
                  <span class="text-slate-500">({edge.relation})</span>
                </p>
              {/each}
            </div>
          {/if}
        </div>
      {/if}
    </div>
  {/if}

  <!-- Compact Legend -->
  <div
    class="pointer-events-none absolute left-4 bottom-4 flex flex-wrap items-center gap-3 rounded-xl border border-slate-800/80 bg-[#0c101a]/80 px-3 py-1.5 text-[11px] text-slate-300 backdrop-blur-md"
  >
    <span class="flex items-center gap-1.5">
      <span class="h-2.5 w-2.5 rounded-full bg-cyan-400"></span>
      core
    </span>
    <span class="flex items-center gap-1.5">
      <span class="h-2.5 w-2.5 rounded-full bg-indigo-500"></span>
      semantic
    </span>
    <span class="flex items-center gap-1.5">
      <span class="h-2.5 w-2.5 rounded-full bg-emerald-500"></span>
      episodic
    </span>
    <span class="flex items-center gap-1.5">
      <span class="h-2.5 w-2.5 rounded-full bg-slate-500"></span>
      archive
    </span>
  </div>
</div>
