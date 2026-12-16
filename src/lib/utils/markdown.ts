function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function formatInline(raw: string): string {
  // Split around inline code spans first so code content isn't parsed for bold/wikilinks
  const segments = raw.split(/(`[^`\n]+`)/g);
  return segments
    .map((segment) => {
      if (segment.startsWith('`') && segment.endsWith('`') && segment.length >= 2) {
        const inner = escapeHtml(segment.slice(1, -1));
        return `<code class="rounded bg-slate-800/90 px-1.5 py-0.5 font-mono text-[11px] text-cyan-200">${inner}</code>`;
      }

      let html = escapeHtml(segment);

      // Wikilinks: [[Target|Alias]] or [[Target]]
      html = html.replace(/\[\[([^\]\n]+)\]\]/g, (_match, innerRaw: string) => {
        const parts = innerRaw.split('|');
        const target = (parts[0] ?? '').trim();
        const label = (parts[1] ?? parts[0] ?? '').trim();
        if (!target) return _match;
        const safeTarget = target.replace(/&quot;/g, '');
        return `<button type="button" data-wikilink="${safeTarget}" class="inline-flex items-center gap-0.5 rounded bg-cyan-500/15 px-1.5 py-0.5 font-medium text-cyan-300 underline decoration-cyan-400/50 underline-offset-2 transition hover:bg-cyan-500/25 hover:text-cyan-100">[[${label}]]</button>`;
      });

      // Bold and italic
      html = html.replace(/\*\*([^*\n]+)\*\*/g, '<strong class="font-semibold text-slate-50">$1</strong>');
      html = html.replace(/(^|[^*])\*([^*\n]+)\*(?!\*)/g, '$1<em class="italic text-slate-200">$2</em>');

      // Inline #tags (after whitespace or start of string)
      html = html.replace(
        /(^|\s)(#[a-zA-Zа-яА-ЯёЁ0-9][a-zA-Zа-яА-ЯёЁ0-9_\-/]{1,40})/g,
        '$1<span class="inline-block rounded-md bg-indigo-500/15 px-1.5 py-0.5 font-mono text-[10px] text-indigo-300 ring-1 ring-indigo-500/25">$2</span>'
      );

      return html;
    })
    .join('');
}

/**
 * Renders safe, clean Markdown HTML for NodeInspector Read mode,
 * supporting headings, lists, blockquotes, fenced code blocks, inline code,
 * `#tags`, and interactive `[[wikilinks]]`.
 */
export function renderNoteMarkdown(markdown: string): string {
  const source = markdown.replace(/\r\n/g, '\n').trim();
  if (!source) {
    return '<p class="text-xs italic text-slate-500">Заметка пуста.</p>';
  }

  const lines = source.split('\n');
  const out: string[] = [];
  let inCodeFence = false;
  let codeLang = '';
  let codeLines: string[] = [];
  let listMode: 'ul' | 'ol' | null = null;

  const closeList = (): void => {
    if (listMode === 'ul') {
      out.push('</ul>');
    } else if (listMode === 'ol') {
      out.push('</ol>');
    }
    listMode = null;
  };

  for (const line of lines) {
    const trimmed = line.trim();

    if (trimmed.startsWith('```')) {
      if (!inCodeFence) {
        closeList();
        inCodeFence = true;
        codeLang = trimmed.slice(3).trim();
        codeLines = [];
      } else {
        const langBadge = codeLang
          ? `<div class="border-b border-slate-800/80 px-2.5 py-1 font-mono text-[10px] uppercase tracking-wider text-slate-400">${escapeHtml(codeLang)}</div>`
          : '';
        out.push(
          `<div class="my-2 overflow-hidden rounded-lg border border-slate-800 bg-[#05070b]">${langBadge}<pre class="overflow-x-auto p-2.5 font-mono text-[11px] leading-relaxed text-emerald-200"><code>${escapeHtml(codeLines.join('\n'))}</code></pre></div>`
        );
        inCodeFence = false;
        codeLang = '';
        codeLines = [];
      }
      continue;
    }

    if (inCodeFence) {
      codeLines.push(line);
      continue;
    }

    if (!trimmed) {
      closeList();
      continue;
    }

    if (/^-{3,}$/.test(trimmed) || /^\*{3,}$/.test(trimmed)) {
      closeList();
      out.push('<hr class="my-2.5 border-slate-800" />');
      continue;
    }

    const headingMatch = /^(#{1,4})\s+(.+)$/.exec(trimmed);
    if (headingMatch) {
      closeList();
      const level = headingMatch[1]?.length ?? 1;
      const text = formatInline(headingMatch[2] ?? '');
      const cls =
        level === 1
          ? 'mt-2 mb-1 text-sm font-bold text-slate-50'
          : level === 2
            ? 'mt-2 mb-1 text-[13px] font-semibold text-cyan-200'
            : 'mt-1.5 mb-0.5 text-xs font-semibold text-slate-200';
      out.push(`<h${level} class="${cls}">${text}</h${level}>`);
      continue;
    }

    if (trimmed.startsWith('> ')) {
      closeList();
      out.push(
        `<blockquote class="my-1.5 border-l-2 border-cyan-500/60 bg-cyan-500/5 px-2.5 py-1 text-xs text-slate-300">${formatInline(trimmed.slice(2))}</blockquote>`
      );
      continue;
    }

    const ulMatch = /^[-*+]\s+(.+)$/.exec(trimmed);
    if (ulMatch) {
      if (listMode === 'ol') closeList();
      if (listMode !== 'ul') {
        out.push('<ul class="my-1.5 list-disc space-y-1 pl-4 text-xs text-slate-200">');
        listMode = 'ul';
      }
      out.push(`<li>${formatInline(ulMatch[1] ?? '')}</li>`);
      continue;
    }

    const olMatch = /^\d+\.\s+(.+)$/.exec(trimmed);
    if (olMatch) {
      if (listMode === 'ul') closeList();
      if (listMode !== 'ol') {
        out.push('<ol class="my-1.5 list-decimal space-y-1 pl-4 text-xs text-slate-200">');
        listMode = 'ol';
      }
      out.push(`<li>${formatInline(olMatch[1] ?? '')}</li>`);
      continue;
    }

    closeList();
    out.push(`<p class="my-1 text-xs leading-relaxed text-slate-200">${formatInline(trimmed)}</p>`);
  }

  closeList();
  if (inCodeFence && codeLines.length > 0) {
    out.push(
      `<div class="my-2 overflow-hidden rounded-lg border border-slate-800 bg-[#05070b]"><pre class="overflow-x-auto p-2.5 font-mono text-[11px] leading-relaxed text-emerald-200"><code>${escapeHtml(codeLines.join('\n'))}</code></pre></div>`
    );
  }

  return out.join('\n');
}
