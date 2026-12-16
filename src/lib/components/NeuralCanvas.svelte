<script lang="ts">
  import { brainStore } from '../stores/brainStore.svelte';
  import type { GraphNodeSim, LayerFilter, MemoryNode, NodeType } from '../types/graph';

  const MAX_CANVAS_LABEL_CHARS = 36;

  const LAYER_FILTERS: Array<{ id: LayerFilter; label: string }> = [
    { id: 'all', label: 'Все' },
    { id: 'core', label: 'Ядро' },
    { id: 'semantic', label: 'Семантика' },
    { id: 'episodic', label: 'Эпизоды' },
    { id: 'archive', label: 'Архив' },
    { id: 'conflicts', label: 'Конфликты' },
    { id: 'at_risk', label: 'Под угрозой' },
  ];

  const LAYER_LABELS: Record<NodeType, string> = {
    core: 'Ядро',
    semantic: 'Семантика',
    episodic: 'Эпизоды',
    archive: 'Архив',
  };

  let bulkTargetType = $state<NodeType>('semantic');
  let confirmBulkDelete = $state(false);
  let marqueeActive = $state(false);
  let marqueeStartSX = 0;
  let marqueeStartSY = 0;
  let marqueeCurrSX = 0;
  let marqueeCurrSY = 0;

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

  // Camera state (world space centered around width/2, height/2)
  let camX = 0;
  let camY = 0;
  let camZoom = 1;
  let targetCamX = 0;
  let targetCamY = 0;
  let targetCamZoom = 1;
  let zoomDisplay = $state(100);
  let simAwake = $state(true);

  const simMap = new Map<string, GraphNodeSim>();
  const labelWidthCache = new Map<string, { title: string; width: number }>();

  function truncateLabel(title: string, maxLen = MAX_CANVAS_LABEL_CHARS): string {
    const trimmed = title.trim();
    if (trimmed.length <= maxLen) return trimmed;
    return `${trimmed.slice(0, maxLen - 3).trimEnd()}...`;
  }

  function estimateLabelWidth(node: MemoryNode): number {
    const cached = labelWidthCache.get(node.id);
    if (cached && cached.title === node.title) {
      return cached.width;
    }
    const display = truncateLabel(node.title);
    const ctx = canvasEl?.getContext('2d');
    let measured = display.length * 6.5;
    if (ctx) {
      ctx.font = '500 11px ui-sans-serif, system-ui, sans-serif';
      measured = ctx.measureText(display).width;
    }
    const padded = Math.max(64, measured + 16);
    labelWidthCache.set(node.id, { title: node.title, width: padded });
    return padded;
  }

  let draggingId: string | null = null;
  let dragOffsetX = 0;
  let dragOffsetY = 0;
  let panning = $state(false);
  let panStartX = 0;
  let panStartY = 0;
  let panOriginCamX = 0;
  let panOriginCamY = 0;
  let pointerMoved = false;
  let settledFrames = 0;
  let rafId = 0;
  let lastSeenCameraNonce = 0;
  let lastSeenFocusNonce = 0;

  function screenToWorld(sx: number, sy: number): { x: number; y: number } {
    return {
      x: (sx - width / 2 - camX) / camZoom + width / 2,
      y: (sy - height / 2 - camY) / camZoom + height / 2,
    };
  }

  function scheduleDraw(): void {
    if (rafId !== 0 || !canvasEl) return;
    rafId = requestAnimationFrame(loop);
  }

  function wakePhysics(): void {
    simAwake = true;
    settledFrames = 0;
    scheduleDraw();
  }

  function resetCamera(): void {
    targetCamX = 0;
    targetCamY = 0;
    targetCamZoom = 1;
    scheduleDraw();
  }

  function fitCamera(): void {
    const visible = brainStore.visibleNodes;
    if (visible.length === 0) {
      resetCamera();
      return;
    }
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const n of visible) {
      const sim = simMap.get(n.id);
      if (!sim) continue;
      minX = Math.min(minX, sim.x - sim.radius - 115);
      maxX = Math.max(maxX, sim.x + sim.radius + 115);
      minY = Math.min(minY, sim.y - sim.radius - 40);
      maxY = Math.max(maxY, sim.y + sim.radius + 48);
    }
    if (!Number.isFinite(minX)) {
      resetCamera();
      return;
    }
    const spanW = Math.max(120, maxX - minX);
    const spanH = Math.max(120, maxY - minY);
    const fitZoom = Math.max(0.28, Math.min(2.0, Math.min((width - 100) / spanW, (height - 170) / spanH)));
    const midX = (minX + maxX) / 2;
    const midY = (minY + maxY) / 2;
    targetCamZoom = fitZoom;
    targetCamX = (width / 2 - midX) * fitZoom;
    targetCamY = (height / 2 - midY) * fitZoom;
    scheduleDraw();
  }

  function focusNodesInView(nodeIds: string[]): void {
    if (nodeIds.length === 0) return;
    ensureSimNodes(brainStore.nodes);

    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    let anyOutside = false;

    for (const id of nodeIds) {
      const sim = simMap.get(id);
      if (!sim) continue;
      minX = Math.min(minX, sim.x - sim.radius - 110);
      maxX = Math.max(maxX, sim.x + sim.radius + 110);
      minY = Math.min(minY, sim.y - sim.radius - 45);
      maxY = Math.max(maxY, sim.y + sim.radius + 55);

      const sx = (sim.x - width / 2) * targetCamZoom + width / 2 + targetCamX;
      const sy = (sim.y - height / 2) * targetCamZoom + height / 2 + targetCamY;
      if (sx < 70 || sx > width - 70 || sy < 70 || sy > height - 120) {
        anyOutside = true;
      }
    }

    if (!anyOutside || !Number.isFinite(minX)) {
      scheduleDraw();
      return;
    }

    const spanW = Math.max(220, maxX - minX);
    const spanH = Math.max(180, maxY - minY);
    const nextZoom = Math.max(0.45, Math.min(1.45, Math.min((width - 140) / spanW, (height - 200) / spanH)));
    const midX = (minX + maxX) / 2;
    const midY = (minY + maxY) / 2;
    targetCamZoom = nextZoom;
    targetCamX = (width / 2 - midX) * nextZoom;
    targetCamY = (height / 2 - midY) * nextZoom;
    scheduleDraw();
  }

  function zoomBy(factor: number): void {
    const nextZoom = Math.max(0.25, Math.min(3.2, targetCamZoom * factor));
    const sx = width / 2;
    const sy = height / 2;
    const wx = (sx - width / 2 - targetCamX) / targetCamZoom + width / 2;
    const wy = (sy - height / 2 - targetCamY) / targetCamZoom + height / 2;
    targetCamZoom = nextZoom;
    targetCamX = sx - width / 2 - (wx - width / 2) * nextZoom;
    targetCamY = sy - height / 2 - (wy - height / 2) * nextZoom;
    scheduleDraw();
  }

  function ensureSimNodes(nodes: MemoryNode[]): void {
    const activeIds = new Set(nodes.map((n) => n.id));
    for (const key of simMap.keys()) {
      if (!activeIds.has(key)) {
        simMap.delete(key);
        labelWidthCache.delete(key);
      }
    }

    const cx = width / 2;
    const cy = height / 2;
    const ringScale = nodes.length > 12 ? 1.35 : 1.0;
    nodes.forEach((node, idx) => {
      if (!simMap.has(node.id)) {
        const angle = (idx / Math.max(1, nodes.length)) * Math.PI * 2;
        const radiusDist = (node.nodeType === 'core' ? 130 : 225 + (idx % 4) * 46) * ringScale;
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

  function stepPhysics(visibleIds: Set<string>): boolean {
    const nodes = brainStore.nodes;
    const edges = brainStore.edges;
    ensureSimNodes(nodes);

    const sims: GraphNodeSim[] = [];
    const nodeHalfW = new Map<string, number>();
    for (const node of brainStore.visibleNodes) {
      if (!visibleIds.has(node.id)) continue;
      const sim = simMap.get(node.id);
      if (sim) {
        sims.push(sim);
        nodeHalfW.set(node.id, Math.max(sim.radius + 16, estimateLabelWidth(node) * 0.5 + 8));
      }
    }

    const cx = width / 2;
    const cy = height / 2;
    const highlighted = new Set(brainStore.highlightedNodeIds);
    const searchMatched = new Set(brainStore.searchMatchedIds);
    let anyActivating = false;

    if (simAwake) {
      // Pairwise Coulomb repulsion + label-box collision avoidance across visible nodes
      for (let i = 0; i < sims.length; i += 1) {
        const a = sims[i];
        if (!a) continue;
        const aHalfW = nodeHalfW.get(a.id) ?? 64;
        const aHalfH = a.radius + 20;
        for (let j = i + 1; j < sims.length; j += 1) {
          const b = sims[j];
          if (!b) continue;
          const bHalfW = nodeHalfW.get(b.id) ?? 64;
          const bHalfH = b.radius + 20;

          const dx = b.x - a.x;
          const dy = b.y - a.y;
          const distSq = dx * dx + dy * dy + 0.01;
          const dist = Math.sqrt(distSq);
          const force = Math.min(18, 24000 / distSq);
          let fx = (dx / dist) * force;
          let fy = (dy / dist) * force;

          // Label-aware bounding-box separation so 15-30 node titles stay legible
          const minDx = aHalfW + bHalfW + 12;
          const minDy = aHalfH + bHalfH + 10;
          const absDx = Math.abs(dx);
          const absDy = Math.abs(dy);
          if (absDx < minDx && absDy < minDy) {
            const overlapX = minDx - absDx;
            const overlapY = minDy - absDy;
            if (absDx < 1 && absDy < 1) {
              fx += 1.5;
              fy += 1.5;
            } else if (overlapY * 1.35 < overlapX) {
              const dirY = dy >= 0 ? 1 : -1;
              fy += dirY * Math.min(overlapY, 24) * 0.14;
            } else {
              const dirX = dx >= 0 ? 1 : -1;
              fx += dirX * Math.min(overlapX, 28) * 0.11;
            }
          }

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
        const targetLength = 240 - edge.weight * 55;
        const stretch = (dist - targetLength) * (0.011 + edge.weight * 0.008);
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
    }

    let maxSpeedSq = 0;
    for (const sim of sims) {
      const isActive = highlighted.has(sim.id) || searchMatched.has(sim.id);
      const targetAct = isActive ? 1 : 0;
      if (Math.abs(targetAct - sim.activation) > 0.005) {
        sim.activation += (targetAct - sim.activation) * 0.14;
        anyActivating = true;
      } else {
        sim.activation = targetAct;
      }

      if (!simAwake) continue;

      if (sim.id === draggingId) {
        sim.vx = 0;
        sim.vy = 0;
        continue;
      }

      sim.vx += (cx - sim.x) * 0.0022;
      sim.vy += (cy - sim.y) * 0.0022;
      sim.vx *= 0.85;
      sim.vy *= 0.85;
      sim.x = Math.max(cx - 3200, Math.min(cx + 3200, sim.x + sim.vx));
      sim.y = Math.max(cy - 3200, Math.min(cy + 3200, sim.y + sim.vy));

      const speedSq = sim.vx * sim.vx + sim.vy * sim.vy;
      if (speedSq > maxSpeedSq) {
        maxSpeedSq = speedSq;
      }
    }

    if (simAwake && !draggingId) {
      if (maxSpeedSq < 0.003) {
        settledFrames += 1;
        if (settledFrames > 24) {
          simAwake = false;
          for (const sim of sims) {
            sim.vx = 0;
            sim.vy = 0;
          }
        }
      } else {
        settledFrames = 0;
      }
    }

    return simAwake || anyActivating;
  }

  function stepCamera(): boolean {
    const dx = targetCamX - camX;
    const dy = targetCamY - camY;
    const dz = targetCamZoom - camZoom;
    if (Math.abs(dx) < 0.15 && Math.abs(dy) < 0.15 && Math.abs(dz) < 0.0005) {
      camX = targetCamX;
      camY = targetCamY;
      camZoom = targetCamZoom;
      zoomDisplay = Math.round(camZoom * 100);
      return false;
    }
    camX += dx * 0.24;
    camY += dy * 0.24;
    camZoom += dz * 0.24;
    zoomDisplay = Math.round(camZoom * 100);
    return true;
  }

  function renderFrame(now: number): boolean {
    const canvas = canvasEl;
    if (!canvas) return false;
    const ctx = canvas.getContext('2d');
    if (!ctx) return false;

    const visibleNodes = brainStore.visibleNodes;
    const visibleIds = new Set(visibleNodes.map((n) => n.id));

    const physicsActive = stepPhysics(visibleIds);
    const cameraActive = stepCamera();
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

    // Subtle parallax neural background grid
    ctx.strokeStyle = 'rgba(148, 163, 184, 0.04)';
    ctx.lineWidth = 1;
    const gridStep = Math.max(20, 48 * camZoom);
    const offsetX = (((width / 2 + camX) % gridStep) + gridStep) % gridStep;
    const offsetY = (((height / 2 + camY) % gridStep) + gridStep) % gridStep;
    for (let x = offsetX; x < width; x += gridStep) {
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, height);
      ctx.stroke();
    }
    for (let y = offsetY; y < height; y += gridStep) {
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(width, y);
      ctx.stroke();
    }

    // Apply camera pan & zoom transform in world space
    ctx.translate(width / 2 + camX, height / 2 + camY);
    ctx.scale(camZoom, camZoom);
    ctx.translate(-width / 2, -height / 2);

    const selectedId = brainStore.selectedNodeId;
    const selectedSet = new Set(brainStore.selectedNodeIds);
    const highlighted = new Set(brainStore.highlightedNodeIds);
    const activatedEdgeKeys = new Set(brainStore.highlightedEdgeKeys);
    const contradictions = brainStore.conflictNodeSet;
    const staleNodes = brainStore.staleNodeSet;
    const searchMatched = new Set(brainStore.searchMatchedIds);
    const hasSearchQuery = brainStore.canvasSearch.trim().length > 0;
    const hasRecallHighlight = highlighted.size > 0;

    // Draw synapses between visible nodes
    for (const edge of brainStore.edges) {
      if (!visibleIds.has(edge.sourceId) || !visibleIds.has(edge.targetId)) continue;
      const a = simMap.get(edge.sourceId);
      const b = simMap.get(edge.targetId);
      if (!a || !b) continue;

      const isContradiction = edge.relation === 'contradicts';
      const isFixes = edge.relation === 'fixes';
      const isPartOf = edge.relation === 'part_of';
      const fwdKey = `${edge.sourceId}->${edge.targetId}`;
      const revKey = `${edge.targetId}->${edge.sourceId}`;
      const isDirectRecallEdge =
        (highlighted.has(edge.sourceId) && highlighted.has(edge.targetId)) ||
        (activatedEdgeKeys.has(fwdKey) &&
          (highlighted.has(edge.sourceId) || highlighted.has(edge.targetId))) ||
        (activatedEdgeKeys.has(revKey) &&
          (highlighted.has(edge.sourceId) || highlighted.has(edge.targetId)));
      const isBothMatched = highlighted.has(edge.sourceId) && highlighted.has(edge.targetId);
      const isActive =
        edge.sourceId === selectedId ||
        edge.targetId === selectedId ||
        isDirectRecallEdge;

      ctx.save();
      if (hasRecallHighlight && !isDirectRecallEdge && !isActive) {
        ctx.globalAlpha = 0.28;
      }
      if (isDirectRecallEdge && !isContradiction) {
        ctx.beginPath();
        ctx.moveTo(a.x, a.y);
        ctx.lineTo(b.x, b.y);
        ctx.lineWidth = isBothMatched ? 5.5 : 4;
        ctx.strokeStyle = isBothMatched
          ? 'rgba(34, 211, 238, 0.28)'
          : 'rgba(34, 211, 238, 0.16)';
        ctx.stroke();
      }
      ctx.beginPath();
      if (isContradiction) {
        ctx.setLineDash([5, 4]);
      }
      ctx.moveTo(a.x, a.y);
      ctx.lineTo(b.x, b.y);
      ctx.lineWidth = isContradiction
        ? 1.6
        : isDirectRecallEdge
          ? isBothMatched
            ? 2.6 + edge.weight * 1.4
            : 1.9 + edge.weight * 1.1
          : isActive
            ? 1.4 + edge.weight * 1.8
            : 0.7 + edge.weight * 1.1;
      ctx.strokeStyle = isContradiction
        ? 'rgba(244, 63, 94, 0.72)'
        : isDirectRecallEdge
          ? isBothMatched
            ? 'rgba(34, 211, 238, 0.95)'
            : 'rgba(56, 189, 248, 0.75)'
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
      const isSelected = node.id === selectedId || selectedSet.has(node.id);
      const isMultiSelected = selectedSet.size > 1 && selectedSet.has(node.id);
      const isHovered = node.id === hoveredNodeId;
      const isMatched = highlighted.has(node.id);
      const isSearchHit = searchMatched.has(node.id);
      const isContradiction = contradictions.has(node.id);
      const isStale = staleNodes.has(node.id);

      let opacity = Math.max(0.24, Math.min(1, 0.25 + node.retention * 0.75));
      if (hasSearchQuery && !isSearchHit && !isSelected) {
        opacity *= 0.28;
      } else if (hasRecallHighlight && !isMatched && !isSelected) {
        opacity *= 0.42;
      }

      const r = sim.radius + (isSelected ? 3 : isHovered ? 2 : 0) + sim.activation * 3;

      ctx.save();
      ctx.globalAlpha = opacity;

      if (isContradiction) {
        ctx.beginPath();
        ctx.arc(sim.x, sim.y, r + 11, 0, Math.PI * 2);
        ctx.fillStyle = 'rgba(244, 63, 94, 0.30)';
        ctx.fill();
      } else if (isStale) {
        ctx.beginPath();
        ctx.arc(sim.x, sim.y, r + 10, 0, Math.PI * 2);
        ctx.fillStyle = 'rgba(245, 158, 11, 0.30)';
        ctx.fill();
      } else if (isSearchHit) {
        ctx.beginPath();
        ctx.arc(sim.x, sim.y, r + 10, 0, Math.PI * 2);
        ctx.fillStyle = 'rgba(251, 191, 36, 0.36)';
        ctx.fill();
      } else if (isMatched) {
        ctx.beginPath();
        ctx.arc(sim.x, sim.y, r + 11, 0, Math.PI * 2);
        ctx.fillStyle = 'rgba(34, 211, 238, 0.32)';
        ctx.fill();
      } else if (isSelected || node.nodeType === 'core') {
        ctx.beginPath();
        ctx.arc(sim.x, sim.y, r + 9, 0, Math.PI * 2);
        ctx.fillStyle = palette.glow;
        ctx.fill();
      }

      ctx.beginPath();
      ctx.arc(sim.x, sim.y, r, 0, Math.PI * 2);
      ctx.fillStyle = palette.fill;
      ctx.fill();

      if (isMultiSelected) {
        ctx.save();
        ctx.setLineDash([4, 3]);
        ctx.lineWidth = 2.2;
        ctx.strokeStyle = '#38bdf8';
        ctx.beginPath();
        ctx.arc(sim.x, sim.y, r + 5, 0, Math.PI * 2);
        ctx.stroke();
        ctx.restore();
      }

      if (isContradiction) {
        ctx.lineWidth = 2.2;
        ctx.strokeStyle = '#fb7185';
        ctx.stroke();
      } else if (isStale) {
        ctx.lineWidth = 2.0;
        ctx.strokeStyle = '#fbbf24';
        ctx.stroke();
      } else if (isSearchHit) {
        ctx.lineWidth = 2.2;
        ctx.strokeStyle = '#fbbf24';
        ctx.stroke();
      } else if (isMatched) {
        ctx.lineWidth = isSelected ? 2.8 : 2.2;
        ctx.strokeStyle = isSelected ? '#f8fafc' : '#22d3ee';
        ctx.stroke();
      } else if (isSelected || node.pinned) {
        ctx.lineWidth = isSelected ? 2.4 : 1.5;
        ctx.strokeStyle = isSelected ? '#f8fafc' : palette.ring;
        ctx.stroke();
      }

      ctx.restore();
    }

    // Draw node labels in two passes (regular first, selected/hovered last) with backdrop pills
    for (let pass = 0; pass < 2; pass += 1) {
      for (const node of visibleNodes) {
        const isSelected = node.id === selectedId || selectedSet.has(node.id);
        const isHovered = node.id === hoveredNodeId;
        const isPriority = isSelected || isHovered;
        if ((pass === 0 && isPriority) || (pass === 1 && !isPriority)) {
          continue;
        }

        const sim = simMap.get(node.id);
        if (!sim) continue;

        const isMatched = highlighted.has(node.id);
        const isSearchHit = searchMatched.has(node.id);
        const isContradiction = contradictions.has(node.id);

        let opacity = Math.max(0.24, Math.min(1, 0.25 + node.retention * 0.75));
        if (hasSearchQuery && !isSearchHit && !isSelected && !isHovered) {
          opacity *= 0.28;
        } else if (hasRecallHighlight && !isMatched && !isSelected && !isHovered) {
          opacity *= 0.42;
        }

        const r = sim.radius + (isSelected ? 3 : isHovered ? 2 : 0) + sim.activation * 3;
        const labelText = isHovered ? node.title : truncateLabel(node.title);

        ctx.save();
        ctx.globalAlpha = isHovered ? 1 : opacity;
        ctx.font =
          isSelected || isHovered
            ? '600 12px ui-sans-serif, system-ui, sans-serif'
            : '500 11px ui-sans-serif, system-ui, sans-serif';
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';

        const textWidth = ctx.measureText(labelText).width;
        const padX = 7;
        const boxH = isSelected || isHovered ? 20 : 18;
        const boxW = textWidth + padX * 2;
        const labelCenterY = sim.y + r + 14;
        const boxX = sim.x - boxW / 2;
        const boxY = labelCenterY - boxH / 2;

        ctx.beginPath();
        ctx.roundRect(boxX, boxY, boxW, boxH, 5);
        ctx.fillStyle = isHovered
          ? 'rgba(6, 8, 13, 0.94)'
          : isSelected
            ? 'rgba(6, 8, 13, 0.90)'
            : 'rgba(6, 8, 13, 0.80)';
        ctx.fill();

        if (isHovered || isSelected || isContradiction || isSearchHit || isMatched) {
          ctx.lineWidth = 1;
          ctx.strokeStyle = isContradiction
            ? 'rgba(251, 113, 133, 0.55)'
            : isSearchHit
              ? 'rgba(251, 191, 36, 0.55)'
              : isMatched
                ? 'rgba(34, 211, 238, 0.72)'
                : isSelected
                  ? 'rgba(248, 250, 252, 0.35)'
                  : 'rgba(34, 211, 238, 0.5)';
          ctx.stroke();
        }

        ctx.fillStyle =
          isSelected || isHovered || isSearchHit || isMatched ? '#f8fafc' : 'rgba(226, 232, 240, 0.90)';
        ctx.fillText(labelText, sim.x, labelCenterY);
        ctx.restore();
      }
    }

    ctx.restore();

    if (marqueeActive) {
      const mx = Math.min(marqueeStartSX, marqueeCurrSX);
      const my = Math.min(marqueeStartSY, marqueeCurrSY);
      const mw = Math.abs(marqueeCurrSX - marqueeStartSX);
      const mh = Math.abs(marqueeCurrSY - marqueeStartSY);
      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.fillStyle = 'rgba(34, 211, 238, 0.12)';
      ctx.strokeStyle = 'rgba(34, 211, 238, 0.85)';
      ctx.lineWidth = 1.5;
      ctx.setLineDash([5, 3]);
      ctx.fillRect(mx, my, mw, mh);
      ctx.strokeRect(mx, my, mw, mh);
      ctx.restore();
    }

    return (
      physicsActive ||
      cameraActive ||
      brainStore.pulses.length > 0 ||
      draggingId !== null ||
      panning ||
      marqueeActive
    );
  }

  function loop(now: number): void {
    rafId = 0;
    const keepAnimating = renderFrame(now);
    if (keepAnimating) {
      rafId = requestAnimationFrame(loop);
    }
  }

  function findVisibleNodeAt(wx: number, wy: number): GraphNodeSim | null {
    const visible = brainStore.visibleNodes;
    const pad = 8 / Math.max(0.4, camZoom);
    for (let i = visible.length - 1; i >= 0; i -= 1) {
      const node = visible[i];
      if (!node) continue;
      const sim = simMap.get(node.id);
      if (!sim) continue;
      const dx = wx - sim.x;
      const dy = wy - sim.y;
      if (dx * dx + dy * dy <= (sim.radius + pad) * (sim.radius + pad)) {
        return sim;
      }
    }
    return null;
  }

  function getCanvasCoords(event: PointerEvent | WheelEvent): { x: number; y: number } {
    const rect = canvasEl?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return {
      x: event.clientX - rect.left,
      y: event.clientY - rect.top,
    };
  }

  function handlePointerDown(event: PointerEvent): void {
    const { x: sx, y: sy } = getCanvasCoords(event);
    const { x: wx, y: wy } = screenToWorld(sx, sy);
    pointerX = wx;
    pointerY = wy;
    const hit = findVisibleNodeAt(wx, wy);
    pointerMoved = false;
    if (hit) {
      draggingId = hit.id;
      dragOffsetX = hit.x - wx;
      dragOffsetY = hit.y - wy;
      canvasEl?.setPointerCapture(event.pointerId);
      wakePhysics();
    } else if (brainStore.linkingFromNodeId) {
      brainStore.cancelCanvasLink();
      scheduleDraw();
    } else if (event.shiftKey || brainStore.multiSelectMode) {
      marqueeActive = true;
      marqueeStartSX = sx;
      marqueeStartSY = sy;
      marqueeCurrSX = sx;
      marqueeCurrSY = sy;
      canvasEl?.setPointerCapture(event.pointerId);
      scheduleDraw();
    } else {
      panning = true;
      panStartX = sx;
      panStartY = sy;
      panOriginCamX = targetCamX;
      panOriginCamY = targetCamY;
      canvasEl?.setPointerCapture(event.pointerId);
      scheduleDraw();
    }
  }

  function handlePointerMove(event: PointerEvent): void {
    const { x: sx, y: sy } = getCanvasCoords(event);
    const { x: wx, y: wy } = screenToWorld(sx, sy);
    pointerX = wx;
    pointerY = wy;
    if (draggingId) {
      const sim = simMap.get(draggingId);
      if (sim) {
        pointerMoved = true;
        sim.x = wx + dragOffsetX;
        sim.y = wy + dragOffsetY;
        wakePhysics();
      }
      return;
    }

    if (marqueeActive) {
      marqueeCurrSX = sx;
      marqueeCurrSY = sy;
      if (Math.abs(sx - marqueeStartSX) > 4 || Math.abs(sy - marqueeStartSY) > 4) {
        pointerMoved = true;
      }
      scheduleDraw();
      return;
    }

    if (panning) {
      const dx = sx - panStartX;
      const dy = sy - panStartY;
      if (Math.abs(dx) > 3 || Math.abs(dy) > 3) {
        pointerMoved = true;
      }
      camX = panOriginCamX + dx;
      camY = panOriginCamY + dy;
      targetCamX = camX;
      targetCamY = camY;
      scheduleDraw();
      return;
    }

    const hit = findVisibleNodeAt(wx, wy);
    const nextHover = hit ? hit.id : null;
    if (nextHover !== hoveredNodeId) {
      hoveredNodeId = nextHover;
      scheduleDraw();
    } else if (brainStore.linkingFromNodeId) {
      scheduleDraw();
    }
  }

  function handlePointerUp(event: PointerEvent): void {
    if (draggingId) {
      if (!pointerMoved) {
        if (brainStore.linkingFromNodeId && draggingId !== brainStore.linkingFromNodeId) {
          void brainStore.completeCanvasLink(draggingId);
        } else if (event.shiftKey || event.ctrlKey || event.metaKey || brainStore.multiSelectMode) {
          brainStore.toggleNodeSelection(draggingId);
        } else {
          brainStore.selectNode(draggingId);
        }
      }
      draggingId = null;
      if (canvasEl?.hasPointerCapture(event.pointerId)) {
        canvasEl.releasePointerCapture(event.pointerId);
      }
      scheduleDraw();
      return;
    }

    if (marqueeActive) {
      marqueeActive = false;
      if (pointerMoved) {
        const w1 = screenToWorld(Math.min(marqueeStartSX, marqueeCurrSX), Math.min(marqueeStartSY, marqueeCurrSY));
        const w2 = screenToWorld(Math.max(marqueeStartSX, marqueeCurrSX), Math.max(marqueeStartSY, marqueeCurrSY));
        const picked: string[] = [];
        for (const node of brainStore.visibleNodes) {
          const sim = simMap.get(node.id);
          if (!sim) continue;
          if (sim.x >= w1.x && sim.x <= w2.x && sim.y >= w1.y && sim.y <= w2.y) {
            picked.push(node.id);
          }
        }
        if (picked.length > 0) {
          if (event.ctrlKey || event.metaKey) {
            brainStore.setSelectedNodeIds([...brainStore.selectedNodeIds, ...picked]);
          } else {
            brainStore.setSelectedNodeIds(picked);
          }
        }
      } else {
        brainStore.clearMultiSelection();
      }
      if (canvasEl?.hasPointerCapture(event.pointerId)) {
        canvasEl.releasePointerCapture(event.pointerId);
      }
      scheduleDraw();
      return;
    }

    if (panning) {
      panning = false;
      if (!pointerMoved) {
        brainStore.selectNode(null);
      }
      if (canvasEl?.hasPointerCapture(event.pointerId)) {
        canvasEl.releasePointerCapture(event.pointerId);
      }
      scheduleDraw();
    }
  }

  function handleWheel(event: WheelEvent): void {
    event.preventDefault();
    const { x: sx, y: sy } = getCanvasCoords(event);
    const factor = event.deltaY < 0 ? 1.12 : 0.89;
    const nextZoom = Math.max(0.25, Math.min(3.2, targetCamZoom * factor));
    const wx = (sx - width / 2 - targetCamX) / targetCamZoom + width / 2;
    const wy = (sy - height / 2 - targetCamY) / targetCamZoom + height / 2;
    targetCamZoom = nextZoom;
    targetCamX = sx - width / 2 - (wx - width / 2) * nextZoom;
    targetCamY = sy - height / 2 - (wy - height / 2) * nextZoom;
    scheduleDraw();
  }

  $effect(() => {
    void brainStore.nodes.length;
    void brainStore.edges.length;
    void brainStore.layerFilter;
    wakePhysics();
  });

  $effect(() => {
    void brainStore.selectedNodeId;
    void brainStore.selectedNodeIds.length;
    void brainStore.canvasSearch;
    void brainStore.highlightedNodeIds.length;
    void brainStore.highlightedEdgeKeys.length;
    void brainStore.pulses.length;
    void brainStore.linkingFromNodeId;
    confirmBulkDelete = false;
    scheduleDraw();
  });

  $effect(() => {
    const nonce = brainStore.focusNodesNonce;
    if (nonce > lastSeenFocusNonce) {
      lastSeenFocusNonce = nonce;
      focusNodesInView(brainStore.focusTargetIds);
    }
  });

  $effect(() => {
    const nonce = brainStore.cameraResetNonce;
    if (nonce > lastSeenCameraNonce) {
      lastSeenCameraNonce = nonce;
      resetCamera();
    }
  });

  $effect(() => {
    const container = containerEl;
    if (!container) return;

    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      width = Math.max(320, Math.floor(entry.contentRect.width));
      height = Math.max(240, Math.floor(entry.contentRect.height));
      scheduleDraw();
    });
    observer.observe(container);

    scheduleDraw();

    const onKeyDown = (e: KeyboardEvent): void => {
      if (e.key === 'Escape' && brainStore.linkingFromNodeId) {
        brainStore.cancelCanvasLink();
        scheduleDraw();
      }
    };
    window.addEventListener('keydown', onKeyDown);

    return () => {
      window.removeEventListener('keydown', onKeyDown);
      observer.disconnect();
      if (rafId !== 0) {
        cancelAnimationFrame(rafId);
        rafId = 0;
      }
    };
  });
</script>

<div bind:this={containerEl} class="relative h-full w-full overflow-hidden bg-[#06080d]">
  <canvas
    bind:this={canvasEl}
    class="block h-full w-full touch-none {hoveredNodeId
      ? 'cursor-pointer'
      : panning
        ? 'cursor-grabbing'
        : 'cursor-grab'}"
    onpointerdown={handlePointerDown}
    onpointermove={handlePointerMove}
    onpointerup={handlePointerUp}
    onpointercancel={handlePointerUp}
    onwheel={handleWheel}
  ></canvas>

  <!-- Top-left Layer Filters + Live Node Highlight Search + Layer Legend -->
  <div class="pointer-events-none absolute left-4 top-3 z-10 flex max-w-[calc(100%-18rem)] flex-col items-start gap-2">
    <div
      class="pointer-events-auto flex flex-wrap items-center gap-1.5 rounded-xl border border-slate-800/90 bg-[#0c101a]/88 p-1.5 backdrop-blur-md"
    >
      <div class="flex flex-wrap items-center gap-1">
        {#each LAYER_FILTERS as filter}
          <button
            type="button"
            onclick={() => brainStore.setLayerFilter(filter.id)}
            class="rounded-lg px-2 py-1 text-[11px] font-medium transition {brainStore.layerFilter === filter.id
              ? filter.id === 'conflicts'
                ? 'bg-rose-500/25 text-rose-200 ring-1 ring-rose-400/45'
                : filter.id === 'at_risk'
                  ? 'bg-amber-500/20 text-amber-200 ring-1 ring-amber-400/45'
                  : 'bg-cyan-500/20 text-cyan-200 ring-1 ring-cyan-400/40'
              : 'text-slate-400 hover:bg-slate-800/80 hover:text-slate-200'}"
          >
            {filter.label}
            <span class="ml-0.5 font-mono text-[10px] opacity-75">
              {brainStore.layerCounts[filter.id]}
            </span>
          </button>
        {/each}
        {#if brainStore.layerCounts.stale > 0 || brainStore.layerFilter === 'stale'}
          <button
            type="button"
            onclick={() => brainStore.setLayerFilter('stale')}
            class="rounded-lg px-2 py-1 text-[11px] font-medium transition {brainStore.layerFilter === 'stale'
              ? 'bg-amber-500/25 text-amber-200 ring-1 ring-amber-400/45'
              : 'text-amber-300/85 hover:bg-slate-800/80 hover:text-amber-200'}"
            title="Узлы, привязанные к изменённым файлам проекта"
          >
            Файлы
            <span class="ml-0.5 font-mono text-[10px] opacity-80">
              {brainStore.layerCounts.stale}
            </span>
          </button>
        {/if}
      </div>

      <div class="h-4 w-px bg-slate-800"></div>

      <div class="flex items-center gap-1.5 px-1">
        <input
          type="text"
          value={brainStore.canvasSearch}
          oninput={(e) => brainStore.setCanvasSearch(e.currentTarget.value)}
          placeholder="Фильтр / подсветка..."
          class="w-32 bg-transparent text-[11px] text-slate-100 placeholder:text-slate-500 outline-none"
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

      <div class="h-4 w-px bg-slate-800"></div>

      <button
        type="button"
        onclick={() => brainStore.setMultiSelectMode(!brainStore.multiSelectMode)}
        class="rounded-lg px-2 py-1 text-[11px] font-medium transition {brainStore.multiSelectMode
          ? 'bg-sky-500/25 text-sky-200 ring-1 ring-sky-400/45'
          : 'text-slate-400 hover:bg-slate-800/80 hover:text-slate-200'}"
        title="Мультивыбор: клик или рамка (Shift+перетаскивание работает всегда)"
      >
        Выбор ({brainStore.selectedNodeIds.length})
      </button>
    </div>

    <!-- Compact Legend (kept clear of bottom ThoughtBar) -->
    <div
      class="flex flex-wrap items-center gap-3 rounded-xl border border-slate-800/80 bg-[#0c101a]/80 px-3 py-1.5 text-[11px] text-slate-300 backdrop-blur-md"
    >
      <span class="flex items-center gap-1.5">
        <span class="h-2.5 w-2.5 rounded-full bg-cyan-400"></span>
        Ядро
      </span>
      <span class="flex items-center gap-1.5">
        <span class="h-2.5 w-2.5 rounded-full bg-indigo-500"></span>
        Семантика
      </span>
      <span class="flex items-center gap-1.5">
        <span class="h-2.5 w-2.5 rounded-full bg-emerald-500"></span>
        Эпизоды
      </span>
      <span class="flex items-center gap-1.5">
        <span class="h-2.5 w-2.5 rounded-full bg-slate-500"></span>
        Архив
      </span>
      <span class="text-[10px] text-slate-500">· Shift+рамка: мультивыбор</span>
    </div>
  </div>

  <!-- Bulk Actions Bar when multiple nodes are selected (or multi-select mode active) -->
  {#if brainStore.selectedNodeIds.length > 1 || (brainStore.multiSelectMode && brainStore.selectedNodeIds.length >= 1)}
    <div
      class="absolute left-1/2 top-24 z-20 flex -translate-x-1/2 flex-wrap items-center gap-1.5 rounded-2xl border border-sky-500/45 bg-[#0c101a]/95 px-3 py-2 text-xs text-slate-100 shadow-2xl backdrop-blur-xl"
    >
      <span class="rounded-md bg-sky-500/20 px-2 py-0.5 font-mono text-[11px] font-semibold text-sky-200">
        Выбрано: {brainStore.selectedNodeIds.length}
      </span>
      <button
        type="button"
        onclick={() => brainStore.selectAllVisible()}
        class="rounded-lg px-2 py-1 text-[11px] text-slate-300 hover:bg-slate-800"
      >
        Все видимые
      </button>
      <div class="h-4 w-px bg-slate-800"></div>
      <button
        type="button"
        onclick={() => void brainStore.bulkUpdateSelected(undefined, true)}
        class="rounded-lg bg-cyan-500/15 px-2.5 py-1 text-[11px] font-medium text-cyan-200 hover:bg-cyan-500/25"
      >
        Закрепить
      </button>
      <button
        type="button"
        onclick={() => void brainStore.bulkUpdateSelected(undefined, false)}
        class="rounded-lg bg-slate-800 px-2.5 py-1 text-[11px] font-medium text-slate-200 hover:bg-slate-700"
      >
        Открепить
      </button>
      <button
        type="button"
        onclick={() => void brainStore.bulkReinforceSelected()}
        class="rounded-lg bg-emerald-500/15 px-2.5 py-1 text-[11px] font-medium text-emerald-200 hover:bg-emerald-500/25"
      >
        Подкрепить
      </button>
      <div class="flex items-center gap-1">
        <select
          bind:value={bulkTargetType}
          class="rounded-lg border border-slate-700 bg-[#06080d] px-2 py-1 text-[11px] text-slate-200 outline-none"
        >
          <option value="core">{LAYER_LABELS.core}</option>
          <option value="semantic">{LAYER_LABELS.semantic}</option>
          <option value="episodic">{LAYER_LABELS.episodic}</option>
          <option value="archive">{LAYER_LABELS.archive}</option>
        </select>
        <button
          type="button"
          onclick={() => void brainStore.bulkUpdateSelected(bulkTargetType, undefined)}
          class="rounded-lg bg-indigo-500/20 px-2.5 py-1 text-[11px] font-medium text-indigo-200 hover:bg-indigo-500/30"
        >
          В слой
        </button>
      </div>
      {#if !confirmBulkDelete}
        <button
          type="button"
          onclick={() => (confirmBulkDelete = true)}
          class="rounded-lg bg-rose-500/15 px-2.5 py-1 text-[11px] font-medium text-rose-200 hover:bg-rose-500/25"
        >
          Удалить
        </button>
      {:else}
        <button
          type="button"
          onclick={() => {
            confirmBulkDelete = false;
            void brainStore.bulkDeleteSelected();
          }}
          class="rounded-lg bg-rose-500 px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-rose-400"
        >
          Точно удалить ({brainStore.selectedNodeIds.length})?
        </button>
      {/if}
      <button
        type="button"
        onclick={() => {
          confirmBulkDelete = false;
          brainStore.clearMultiSelection();
        }}
        class="rounded-lg px-2 py-1 text-[11px] text-slate-400 hover:bg-slate-800 hover:text-slate-100"
        title="Снять выделение"
      >
        ×
      </button>
    </div>
  {/if}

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
            В этом фильтре пока нет нейронов
          </p>
          <p class="text-xs text-slate-400">
            Всего в активном мозге {brainStore.nodes.length} узл. Переключите фильтр на «Все», чтобы увидеть весь граф.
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
            Трасса Recall
          </span>
          <span
            class="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-slate-300 uppercase"
          >
            {trace.source === 'mcp' ? 'MCP' : 'UI'}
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
          <button
            type="button"
            onclick={() => brainStore.clearRecallHighlight()}
            class="rounded px-1.5 py-0.5 text-[10px] text-slate-400 hover:bg-slate-800 hover:text-slate-100"
            title="Скрыть trace и сбросить подсветку"
          >
            ×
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

  <!-- Top-right Camera Zoom / Pan / Sleep Indicator -->
  <div
    class="absolute right-4 top-3 z-10 flex items-center gap-1 rounded-xl border border-slate-800/90 bg-[#0c101a]/88 px-2 py-1 text-[11px] text-slate-300 backdrop-blur-md"
  >
    <span
      class="mr-1 flex items-center gap-1 font-mono text-[10px] {simAwake
        ? 'text-cyan-300'
        : 'text-slate-500'}"
      title={simAwake ? 'Физика графа активна' : 'Физика в спящем режиме (CPU 0%)'}
    >
      <span class="h-1.5 w-1.5 rounded-full {simAwake ? 'bg-cyan-400' : 'bg-slate-600'}"></span>
      {simAwake ? 'активен' : 'покой'}
    </span>
    <div class="h-3.5 w-px bg-slate-800"></div>
    <button
      type="button"
      onclick={() => zoomBy(0.85)}
      class="rounded px-1.5 py-0.5 text-slate-300 hover:bg-slate-800 hover:text-white"
      title="Отдалить"
    >
      −
    </button>
    <span class="w-10 text-center font-mono text-[10px] text-slate-200">{zoomDisplay}%</span>
    <button
      type="button"
      onclick={() => zoomBy(1.18)}
      class="rounded px-1.5 py-0.5 text-slate-300 hover:bg-slate-800 hover:text-white"
      title="Приблизить"
    >
      +
    </button>
    <button
      type="button"
      onclick={fitCamera}
      class="rounded px-1.5 py-0.5 text-[10px] text-slate-300 hover:bg-slate-800 hover:text-cyan-200"
      title="Уместить весь граф в экран"
    >
      Вместить
    </button>
    <button
      type="button"
      onclick={resetCamera}
      class="rounded px-1.5 py-0.5 text-[10px] text-slate-300 hover:bg-slate-800 hover:text-cyan-200"
      title="Сбросить камеру (100%)"
    >
      Сброс
    </button>
  </div>

</div>
