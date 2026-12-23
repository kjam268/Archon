'use strict';

const EXPECTED_TITLES = {
  bilan: 'Bilan',
  stock: 'Stock',
  achats: 'Achats',
  ventes: 'Ventes',
  frais: 'Frais',
  reglages: 'Réglages',
};

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

const state = {
  status: null,
  overview: null,
  currentRoute: 'dashboard',
  autoPollTimer: null,
};

// --- Safe DOM Helper (never injects untrusted spreadsheet values as HTML) ---
function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === null || v === undefined || v === false) continue;
    if (k === 'className') {
      node.className = v;
    } else if (k === 'text') {
      node.textContent = String(v);
    } else if (k.startsWith('on') && typeof v === 'function') {
      node.addEventListener(k.slice(2).toLowerCase(), v);
    } else if (k === 'dataset' && typeof v === 'object') {
      for (const [dk, dv] of Object.entries(v)) {
        if (dv !== undefined && dv !== null) node.dataset[dk] = String(dv);
      }
    } else if (v === true) {
      node.setAttribute(k, '');
    } else {
      node.setAttribute(k, String(v));
    }
  }
  for (const child of children.flat()) {
    if (child === null || child === undefined || child === false) continue;
    node.appendChild(
      typeof child === 'string' || typeof child === 'number'
        ? document.createTextNode(String(child))
        : child
    );
  }
  return node;
}

// --- API Wrapper ---
async function apiFetch(path, options = {}) {
  const headers = { ...(options.headers || {}) };
  if (options.body && typeof options.body === 'object') {
    headers['Content-Type'] = 'application/json';
    options.body = JSON.stringify(options.body);
  }
  const resp = await fetch(path, { ...options, headers });
  const text = await resp.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : null;
  } catch {
    data = { error: text || `HTTP ${resp.status}` };
  }
  if (!resp.ok) {
    const err = new Error(data?.error || `Request failed (HTTP ${resp.status})`);
    err.code = data?.code || 'HTTP_ERROR';
    err.status = resp.status;
    throw err;
  }
  return data;
}

// --- Theme ---
function initTheme() {
  const saved = localStorage.getItem('kk_theme');
  if (saved === 'dark' || saved === 'light') {
    document.documentElement.dataset.theme = saved;
  } else if (window.matchMedia('(prefers-color-scheme: dark)').matches) {
    document.documentElement.dataset.theme = 'dark';
  }
  document.getElementById('theme-toggle')?.addEventListener('click', () => {
    const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
    document.documentElement.dataset.theme = next;
    localStorage.setItem('kk_theme', next);
  });
}

// --- Sidebar Mobile Drawer ---
function initSidebarDrawer() {
  const sidebar = document.getElementById('sidebar');
  const backdrop = document.getElementById('sidebar-backdrop');
  const openBtn = document.getElementById('sidebar-open');
  const closeBtn = document.getElementById('sidebar-close');

  const close = () => {
    sidebar.classList.remove('open');
    backdrop.hidden = true;
  };
  const open = () => {
    sidebar.classList.add('open');
    backdrop.hidden = false;
  };

  openBtn?.addEventListener('click', open);
  closeBtn?.addEventListener('click', close);
  backdrop?.addEventListener('click', close);
  sidebar?.addEventListener('click', (e) => {
    if (e.target.closest('.nav-link')) close();
  });
}

// --- Banner ---
function setBanner(type, message, actionEl = null) {
  const banner = document.getElementById('global-banner');
  if (!message) {
    banner.hidden = true;
    banner.replaceChildren();
    return;
  }
  banner.className = `banner banner-${type}`;
  banner.hidden = false;
  banner.replaceChildren(el('span', { text: message }), actionEl);
}

// --- Formatting Helpers ---
function formatTimestamp(iso) {
  if (!iso) return t('sync.not_yet');
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(getDateLocale(), {
    year: 'numeric',
    month: 'short',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
}

function parseDateForSort(str) {
  if (!str) return 0;
  // DD/MM/YYYY
  const m = str.match(/^(\d{2})[/-](\d{2})[/-](\d{4})/);
  if (m) {
    return Date.UTC(Number(m[3]), Number(m[2]) - 1, Number(m[1]));
  }
  const t = Date.parse(str);
  return Number.isNaN(t) ? 0 : t;
}

// --- Status & Navigation Updates ---
async function refreshStatus() {
  try {
    state.status = await apiFetch('/api/status');
    renderTopbarStatus();
  } catch (err) {
    setBanner('error', t('sync.unreachable', { error: err.message }));
  }
}

function renderTopbarStatus() {
  const s = state.status;
  if (!s) return;

  const badge = document.getElementById('connection-badge');
  const badgeText = document.getElementById('connection-badge-text');
  const subtitle = document.getElementById('spreadsheet-subtitle');
  const lastSync = document.getElementById('last-sync-text');
  const autoSync = document.getElementById('auto-sync-text');
  const refreshBtn = document.getElementById('refresh-btn');
  const spinner = document.getElementById('refresh-spinner');

  subtitle.textContent = s.spreadsheet_title
    ? `${s.spreadsheet_title} · ${s.write_enabled ? t('mode.safe_write') : t('mode.readonly')}`
    : t('topbar.default_subtitle');

  const modeIcon = document.getElementById('mode-icon');
  const modeText = document.getElementById('mode-text');
  if (modeIcon && modeText) {
    if (s.write_enabled) {
      modeIcon.textContent = '✏️';
      modeText.textContent = t('mode.safe_write');
    } else if (s.authenticated) {
      modeIcon.textContent = '🔒';
      modeText.textContent = t('mode.readonly_reconnect');
    } else {
      modeIcon.textContent = '🔒';
      modeText.textContent = t('mode.not_connected');
    }
  }

  lastSync.textContent = s.sync.last_synced_at
    ? t('sync.last_synced', { time: formatTimestamp(s.sync.last_synced_at) })
    : t('sync.not_yet');
  autoSync.textContent = t('sync.auto', { secs: s.refresh_interval_secs });

  spinner.hidden = !s.sync.is_syncing;
  refreshBtn.disabled = s.sync.is_syncing || !s.authenticated || !s.spreadsheet_configured;

  if (!s.authenticated) {
    badge.className = 'status-badge status-disconnected';
    badgeText.textContent = t('status.disconnected');
  } else if (!s.spreadsheet_configured) {
    badge.className = 'status-badge status-stale';
    badgeText.textContent = t('status.no_spreadsheet');
  } else if (s.sync.is_stale || s.sync.last_error) {
    badge.className = 'status-badge status-stale';
    badgeText.textContent = s.sync.has_cached_data ? t('status.cached_stale') : t('status.sync_error');
  } else if (s.sync.has_cached_data) {
    badge.className = 'status-badge status-connected';
    badgeText.textContent = t('status.connected_live');
  } else {
    badge.className = 'status-badge status-stale';
    badgeText.textContent = t('status.ready_sync');
  }

  // Surface stale/sync error banner if cached data is outdated
  if (s.sync.last_error && s.sync.has_cached_data) {
    setBanner('warning', t('sync.stale_error', { error: s.sync.last_error }));
  } else if (s.sync.is_stale && s.sync.has_cached_data) {
    setBanner('warning', t('sync.stale_warning'));
  }
}

async function refreshSidebarOverview() {
  if (!state.status?.authenticated || !state.status?.spreadsheet_configured) return;
  try {
    state.overview = await apiFetch('/api/worksheets');
    for (const item of state.overview.expected) {
      const dot = document.querySelector(`[data-dot="${item.key}"]`);
      if (dot) {
        dot.className = `sheet-dot ${item.status}`;
        dot.title =
          item.status === 'missing'
            ? t('sync.missing_ws_dot', { name: translateSheetTitle(item.key) })
            : t('sync.linked_ws_dot', { name: item.resolved_name });
      }
    }

    const extraGroup = document.getElementById('extra-sheets-group');
    const extraList = document.getElementById('extra-nav-list');
    extraList.replaceChildren();
    if (state.overview.extra_worksheets.length > 0) {
      extraGroup.hidden = false;
      for (const title of state.overview.extra_worksheets) {
        const route = `sheet/${encodeURIComponent(title)}`;
        extraList.appendChild(
          el(
            'a',
            { href: `#${route}`, className: 'nav-link', dataset: { route } },
            el('span', { className: 'nav-icon', 'aria-hidden': 'true', text: '▫' }),
            el('span', { className: 'nav-label', text: title })
          )
        );
      }
    } else {
      extraGroup.hidden = true;
    }
    highlightActiveNav();
  } catch {
    // Handled by main view
  }
}

function highlightActiveNav() {
  const hash = (window.location.hash || '#dashboard').slice(1).split('?')[0];
  document.querySelectorAll('.nav-link').forEach((link) => {
    link.classList.toggle('active', link.dataset.route === hash);
  });
}

// --- Manual Refresh ---
async function triggerManualRefresh() {
  const btn = document.getElementById('refresh-btn');
  const spinner = document.getElementById('refresh-spinner');
  btn.disabled = true;
  spinner.hidden = false;
  setBanner(null);

  try {
    await apiFetch('/api/sync/refresh', { method: 'POST' });
    await refreshStatus();
    await refreshSidebarOverview();
    await renderCurrentRoute();
    setBanner('success', t('sync.refreshed_banner'));
    setTimeout(() => {
      if (document.getElementById('global-banner')?.classList.contains('banner-success')) {
        setBanner(null);
      }
    }, 3500);
  } catch (err) {
    await refreshStatus();
    setBanner('error', t('sync.refresh_failed', { error: err.message }));
  } finally {
    spinner.hidden = true;
    btn.disabled = false;
  }
}

// --- SVG Chart Renderer (Zero External Dependencies) ---
function renderChartCard(series) {
  const width = 560;
  const height = 240;
  const pad = { top: 20, right: 20, bottom: 52, left: 68 };
  const plotW = width - pad.left - pad.right;
  const plotH = height - pad.top - pad.bottom;

  const values = series.points.map((p) => p.value);
  const minVal = Math.min(0, ...values);
  const maxVal = Math.max(0, ...values, 1);
  const range = maxVal - minVal || 1;
  const yScale = (v) => pad.top + plotH - ((v - minVal) / range) * plotH;
  const zeroY = yScale(0);

  const svgNS = 'http://www.w3.org/2000/svg';
  const svgEl = (tag, attrs = {}, text = null) => {
    const n = document.createElementNS(svgNS, tag);
    for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
    if (text !== null) n.textContent = String(text);
    return n;
  };

  const svg = svgEl('svg', {
    viewBox: `0 0 ${width} ${height}`,
    class: 'chart-svg',
    role: 'img',
    'aria-label': series.title,
  });

  // Gridlines (4 ticks)
  for (let i = 0; i <= 4; i++) {
    const v = minVal + (range * i) / 4;
    const y = yScale(v);
    svg.appendChild(
      svgEl('line', {
        x1: pad.left,
        x2: width - pad.right,
        y1: y,
        y2: y,
        stroke: 'currentColor',
        'stroke-opacity': '0.12',
      })
    );
    const labelText = formatCompactNumber(v, series.unit);
    svg.appendChild(
      svgEl(
        'text',
        {
          x: pad.left - 8,
          y: y + 4,
          'text-anchor': 'end',
          fill: 'currentColor',
          'fill-opacity': '0.6',
          'font-size': '11',
        },
        labelText
      )
    );
  }

  // Zero baseline
  svg.appendChild(
    svgEl('line', {
      x1: pad.left,
      x2: width - pad.right,
      y1: zeroY,
      y2: zeroY,
      stroke: 'currentColor',
      'stroke-opacity': '0.35',
    })
  );

  const count = series.points.length;
  const step = plotW / Math.max(count, 1);

  if (series.chart_type === 'line') {
    const coords = series.points.map((p, idx) => ({
      x: pad.left + step * idx + step / 2,
      y: yScale(p.value),
      p,
    }));
    const d = coords.map((c, i) => `${i === 0 ? 'M' : 'L'} ${c.x} ${c.y}`).join(' ');
    svg.appendChild(
      svgEl('path', {
        d,
        fill: 'none',
        stroke: '#2563eb',
        'stroke-width': '2.5',
        'stroke-linejoin': 'round',
        'stroke-linecap': 'round',
      })
    );
    for (const c of coords) {
      const circle = svgEl('circle', {
        cx: c.x,
        cy: c.y,
        r: '4',
        fill: c.p.value < 0 ? '#dc2626' : '#2563eb',
      });
      circle.appendChild(svgEl('title', {}, `${c.p.label}: ${c.p.formatted}`));
      svg.appendChild(circle);
    }
  } else {
    const barW = Math.max(10, Math.min(42, step * 0.62));
    series.points.forEach((p, idx) => {
      const x = pad.left + step * idx + (step - barW) / 2;
      const yVal = yScale(p.value);
      const y = Math.min(zeroY, yVal);
      const h = Math.max(2, Math.abs(zeroY - yVal));
      const rect = svgEl('rect', {
        x,
        y,
        width: barW,
        height: h,
        rx: '4',
        fill: p.value < 0 ? '#dc2626' : '#2563eb',
        'fill-opacity': '0.88',
      });
      rect.appendChild(svgEl('title', {}, `${p.label}: ${p.formatted}`));
      svg.appendChild(rect);
    });
  }

  // X-axis labels (thin out if many points)
  const labelStride = count > 10 ? Math.ceil(count / 8) : 1;
  series.points.forEach((p, idx) => {
    if (idx % labelStride !== 0 && idx !== count - 1) return;
    const x = pad.left + step * idx + step / 2;
    const shortLabel = p.label.length > 13 ? `${p.label.slice(0, 12)}…` : p.label;
    svg.appendChild(
      svgEl(
        'text',
        {
          x,
          y: height - 18,
          'text-anchor': 'middle',
          fill: 'currentColor',
          'fill-opacity': '0.65',
          'font-size': '11',
        },
        shortLabel
      )
    );
  });

  return el(
    'section',
    { className: 'card' },
    el(
      'div',
      { className: 'card-header' },
      el(
        'div',
        {},
        el('h3', { className: 'card-title', text: translateDomainLabel(series.title) }),
        el('p', { className: 'card-subtitle', text: translateDomainLabel(series.subtitle) })
      )
    ),
    el('div', { className: 'chart-svg-wrap' }, svg)
  );
}

function formatCompactNumber(v, unit) {
  const abs = Math.abs(v);
  let numStr;
  if (abs >= 1_000_000) numStr = `${(v / 1_000_000).toFixed(1)}M`;
  else if (abs >= 1_000) numStr = `${(v / 1_000).toFixed(1)}k`;
  else numStr = Number.isInteger(v) ? String(v) : v.toFixed(1);
  return unit ? `${numStr} ${unit}` : numStr;
}

// --- Link Button Formatter (Cardmarket, TCGplayer, eBay, etc.) ---
function formatUrlLinkButton(rawText) {
  const trimmed = (rawText || '').trim();
  if (!/^https?:\/\/\S+$/i.test(trimmed)) return null;
  let host = '';
  try {
    host = new URL(trimmed).hostname.toLowerCase();
  } catch {
    return null;
  }

  let label = 'Link';
  let variant = 'link-other';
  if (host.includes('cardmarket.com')) {
    label = 'Cardmarket';
    variant = 'link-cardmarket';
  } else if (host.includes('tcgplayer.com')) {
    label = 'TCGplayer';
    variant = 'link-tcgplayer';
  } else if (host.includes('ebay.')) {
    label = 'eBay';
  } else if (host.includes('vinted.')) {
    label = 'Vinted';
  } else {
    const clean = host.replace(/^www\./, '').split('.')[0] || 'Link';
    label = clean.charAt(0).toUpperCase() + clean.slice(1);
  }

  return el('a', {
    href: trimmed,
    target: '_blank',
    rel: 'noopener noreferrer',
    className: `btn-card-link ${variant}`,
    title: `Open on ${label}: ${trimmed}`,
    text: `${label} ↗`,
  });
}

// --- Sortable, Filterable, Responsive Table (with Safe Write Mode support) ---
function normalizeHeaderName(name) {
  return (name || '')
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .trim();
}

function getTodayFormatted() {
  const now = new Date();
  const dd = String(now.getDate()).padStart(2, '0');
  const mm = String(now.getMonth() + 1).padStart(2, '0');
  const yyyy = now.getFullYear();
  return `${dd}/${mm}/${yyyy}`;
}

function computeNextSequentialLot(rows, colIdx) {
  let maxNum = 0;
  let bestPrefix = 'L';
  let bestWidth = 3;
  let matchCount = 0;

  for (const r of rows) {
    const val = (r[colIdx]?.formatted || '').trim();
    const m = val.match(/^([A-Za-z]+)(\d+)$/);
    if (m) {
      matchCount++;
      const num = parseInt(m[2], 10);
      if (num >= maxNum) {
        maxNum = num;
        bestPrefix = m[1];
        bestWidth = Math.max(bestWidth, m[2].length);
      }
    }
  }
  if (matchCount === 0) return null;
  return `${bestPrefix}${String(maxNum + 1).padStart(bestWidth, '0')}`;
}

function getColumnDropdownOptions(col, rows, sheetKey) {
  const norm = normalizeHeaderName(col.name);
  // Never turn free-text product/note/cost/date columns into dropdowns
  if (
    ['number', 'currency', 'percentage', 'date'].includes(col.col_type) ||
    norm.includes('date') ||
    norm.includes('produit') ||
    norm.includes('inventaire') ||
    norm.includes('notes') ||
    norm.includes('commentaire') ||
    norm.includes('montant') ||
    norm.includes('prix') ||
    norm.includes('cout') ||
    norm.includes('gain') ||
    norm.includes('revente')
  ) {
    return null;
  }

  // On Achats, "Lot" is sequential (L509 -> L510), not a dropdown; on Ventes/Frais it IS a dropdown!
  if (norm === 'lot' && normalizeHeaderName(sheetKey) === 'achats') {
    return null;
  }

  const alwaysDropdown = [
    'plateforme',
    'payeur',
    'grading',
    'societe',
    'type',
    'motif',
    'language',
    'langue',
    'statut',
    'status',
    'categorie',
    'lot',
    'lot facultatif',
    'note',
  ].some((k) => norm === k || norm.startsWith(`${k} `));

  const counts = new Map();
  for (const r of rows) {
    const v = (r[col.index]?.formatted || '').trim();
    if (!v) continue;
    counts.set(v, (counts.get(v) || 0) + 1);
  }

  const uniqueVals = [...counts.keys()].sort(collator.compare);
  if (uniqueVals.length === 0) return null;

  const hasRepeats = [...counts.values()].some((c) => c >= 2);
  if (alwaysDropdown || (uniqueVals.length >= 2 && uniqueVals.length <= 25 && hasRepeats)) {
    return uniqueVals;
  }
  return null;
}

function computePrefillValue(col, rows, sheetKey) {
  const norm = normalizeHeaderName(col.name);

  // Sequential Lot number (e.g. L509 -> L510) on Achats
  if (norm === 'lot' && normalizeHeaderName(sheetKey) === 'achats') {
    const nextLot = computeNextSequentialLot(rows, col.index);
    if (nextLot) return { value: nextLot, hint: t('prefill.auto_inc') };
  }

  // Date / Date achat -> Today (DD/MM/YYYY)
  if (col.col_type === 'date' || norm === 'date' || norm.startsWith('date ')) {
    return { value: getTodayFormatted(), hint: t('prefill.today') };
  }

  // Quantité -> default 1
  if (norm === 'quantite' || norm === 'qte' || norm === 'qty') {
    return { value: '1', hint: t('prefill.default') };
  }

  return null;
}

function openRowEditorModal({
  mode,
  sheetKey,
  sheetTitle,
  columns,
  allRows,
  formulaColumns,
  row,
  sheetRow,
  onSaved,
}) {
  const existing = document.getElementById('row-editor-dialog');
  if (existing) existing.remove();

  const formulaColSet = new Set(formulaColumns || []);
  const errorBox = el('div');
  const fieldTrackers = [];
  const visibleFields = [];

  for (const col of columns) {
    const cell = row ? row[col.index] : null;
    const isFormula = mode === 'edit' ? Boolean(cell?.is_formula) : formulaColSet.has(col.index);
    const initialVal = mode === 'edit' ? (cell?.formatted || '') : '';
    const isUnnamedEmpty =
      /^Column \d+$/.test(col.name) && initialVal === '' && mode === 'add';

    // 1. Completely omit locked formula fields (and empty unnamed placeholder columns on Add)
    if (isFormula || isUnnamedEmpty) {
      fieldTrackers.push({
        colIndex: col.index,
        isFormula,
        initialVal,
        getValue: () => (mode === 'add' ? '' : initialVal),
      });
      continue;
    }

    // 3. Smart pre-fill for Add mode (e.g. next Lot number, today's date, qty = 1)
    const prefill = mode === 'add' ? computePrefillValue(col, allRows || [], sheetKey) : null;
    const startVal = mode === 'add' ? (prefill?.value || '') : initialVal;

    // 2. Dropdown select where appropriate (with "+ Custom value..." option)
    const dropdownOptions = getColumnDropdownOptions(col, allRows || [], sheetKey);
    let controlNode;
    let getValue;

    if (dropdownOptions) {
      const CUSTOM_SENTINEL = '__custom__';
      const inOptions = startVal !== '' && dropdownOptions.includes(startVal);

      const selectEl = el(
        'select',
        { className: 'select' },
        el('option', { value: '', text: t('modal.select_col', { col: col.name }) }),
        ...dropdownOptions.map((opt) =>
          el('option', { value: opt, text: opt, selected: startVal === opt })
        ),
        el('option', {
          value: CUSTOM_SENTINEL,
          text: t('modal.custom_opt'),
          selected: startVal !== '' && !inOptions,
        })
      );

      const customInput = el('input', {
        type: 'text',
        className: 'input field-custom-input',
        value: !inOptions ? startVal : '',
        placeholder: t('modal.custom_ph', { col: col.name }),
        hidden: inOptions || startVal === '',
      });

      selectEl.addEventListener('change', () => {
        const isCustom = selectEl.value === CUSTOM_SENTINEL;
        customInput.hidden = !isCustom;
        if (isCustom) customInput.focus();
      });

      controlNode = el('div', {}, selectEl, customInput);
      getValue = () =>
        selectEl.value === CUSTOM_SENTINEL ? customInput.value : selectEl.value;
    } else {
      const inputEl = el('input', {
        type: 'text',
        className: 'input',
        value: startVal,
        placeholder: t('modal.enter_ph', { col: col.name }),
      });
      controlNode = inputEl;
      getValue = () => inputEl.value;
    }

    fieldTrackers.push({
      colIndex: col.index,
      isFormula: false,
      initialVal,
      getValue,
    });

    visibleFields.push(
      el(
        'div',
        { className: 'field' },
        el(
          'label',
          {},
          col.name,
          prefill
            ? el('span', { className: 'prefill-hint', text: `(${prefill.hint})` })
            : null
        ),
        controlNode
      )
    );
  }

  const submitBtn = el('button', {
    type: 'submit',
    className: 'btn btn-primary',
    text: mode === 'add' ? t('modal.row_add_btn') : t('modal.row_save_btn'),
  });

  const form = el(
    'form',
    {
      className: 'form-grid',
      onSubmit: async (e) => {
        e.preventDefault();
        submitBtn.disabled = true;
        errorBox.replaceChildren();
        try {
          if (mode === 'add') {
            const values = fieldTrackers.map((item) => (item.isFormula ? '' : item.getValue()));
            await apiFetch(`/api/worksheets/${encodeURIComponent(sheetKey)}/rows`, {
              method: 'POST',
              body: { values },
            });
            setBanner('success', t('modal.row_added', { sheet: sheetTitle }));
          } else {
            const updates = {};
            for (const item of fieldTrackers) {
              if (!item.isFormula) {
                const nextVal = item.getValue();
                if (nextVal !== item.initialVal) {
                  updates[item.colIndex] = nextVal;
                }
              }
            }
            if (Object.keys(updates).length === 0) {
              dialog.close();
              return;
            }
            const expected_values = fieldTrackers.map((item) => item.initialVal);
            await apiFetch(
              `/api/worksheets/${encodeURIComponent(sheetKey)}/rows/${sheetRow}`,
              {
                method: 'PUT',
                body: { updates, expected_values },
              }
            );
            setBanner('success', t('modal.row_updated', { row: sheetRow, sheet: sheetTitle }));
          }
          dialog.close();
          onSaved();
        } catch (err) {
          errorBox.replaceChildren(
            el(
              'div',
              { className: 'banner banner-error', style: 'margin:0 0 12px 0;' },
              el('span', { text: err.message })
            )
          );
        } finally {
          submitBtn.disabled = false;
        }
      },
    },
    errorBox,
    ...visibleFields,
    el(
      'div',
      { className: 'button-row', style: 'margin-top:8px;' },
      submitBtn,
      el('button', {
        type: 'button',
        className: 'btn btn-secondary',
        text: t('common.cancel'),
        onClick: () => dialog.close(),
      })
    )
  );

  const dialog = el(
    'dialog',
    { id: 'row-editor-dialog', className: 'matcher-dialog' },
    el(
      'div',
      { className: 'dialog-header' },
      el(
        'div',
        {},
        el('h3', {
          className: 'card-title',
          text:
            mode === 'add'
              ? t('modal.row_add_title', { sheet: sheetTitle })
              : t('modal.row_edit_title', { row: sheetRow, sheet: sheetTitle }),
        }),
        el('p', {
          className: 'card-subtitle',
          text: t('modal.row_sub'),
        })
      ),
      el('button', {
        type: 'button',
        className: 'icon-btn',
        'aria-label': t('common.close'),
        text: '✕',
        onClick: () => dialog.close(),
      })
    ),
    el('div', { className: 'dialog-body' }, form)
  );

  dialog.addEventListener('click', (e) => {
    if (e.target === dialog) dialog.close();
  });

  document.body.appendChild(dialog);
  dialog.showModal();
}

function renderDataTableCard({
  title,
  subtitle,
  columns,
  rows,
  editable = false,
  sheetKey = '',
  sheetRowNumbers = [],
  formulaColumns = [],
  onMutated = null,
}) {
  const tableId = `tbl-${Math.random().toString(36).slice(2, 9)}`;
  const captionId = `${tableId}-caption`;
  const canWrite = editable && Boolean(state.status?.write_enabled);

  // Detect up to 2 categorical filter columns (text columns with 2..25 unique values)
  const filterColumns = [];
  for (const col of columns) {
    if (col.col_type !== 'text') continue;
    const uniques = new Set();
    for (const r of rows) {
      const val = (r[col.index]?.formatted || '').trim();
      if (val) uniques.add(val);
    }
    if (uniques.size >= 2 && uniques.size <= 25) {
      filterColumns.push({ col, values: [...uniques].sort(collator.compare) });
    }
    if (filterColumns.length >= 2) break;
  }

  const searchInput = el('input', {
    type: 'search',
    className: 'input search-input',
    placeholder: t('table.search_ph'),
    'aria-label': `${t('common.search')} ${title}`,
  });

  const activeFilters = new Map();
  const filterSelects = filterColumns.map(({ col, values }) => {
    const select = el(
      'select',
      { className: 'select', 'aria-label': `${col.name}` },
      el('option', { value: '', text: t('table.all_col', { col: col.name }) }),
      ...values.map((v) => el('option', { value: v, text: v }))
    );
    select.addEventListener('change', () => {
      activeFilters.set(col.index, select.value);
      applyFilter();
    });
    return select;
  });

  const rowCountEl = el('span', { className: 'row-count', text: t('common.rows_count', { count: rows.length }) });

  // Build semantic table
  const theadRow = el('tr');
  for (const col of columns) {
    const isNumeric = ['number', 'currency', 'percentage'].includes(col.col_type);
    const sortType = isNumeric ? 'number' : col.col_type === 'date' ? 'date' : 'text';

    const btn = el(
      'button',
      {
        type: 'button',
        commandfor: tableId,
        command: '--sort',
        'aria-description': 'Sortable',
      },
      el('span', { text: col.name }),
      el('span', { className: 'sort-indicator', 'aria-hidden': 'true' })
    );

    theadRow.appendChild(
      el(
        'th',
        {
          scope: 'col',
          className: isNumeric ? 'num-col' : '',
          dataset: { type: sortType },
        },
        btn
      )
    );
  }
  if (canWrite) {
    theadRow.appendChild(el('th', { scope: 'col', text: t('common.edit') }));
  }

  const tbody = el('tbody');
  const allTrs = rows.map((row, rowIdx) => {
    const tr = el('tr');
    const searchParts = [];
    for (const col of columns) {
      const cell = row[col.index] || { raw: { kind: 'empty' }, formatted: '' };
      const text = cell.formatted || '';
      searchParts.push(text.toLowerCase());

      const isNumeric = ['number', 'currency', 'percentage'].includes(col.col_type);
      let rawSortValue = text;
      if (cell.raw?.kind === 'number') {
        rawSortValue = String(cell.raw.value);
      } else if (col.col_type === 'date') {
        rawSortValue = String(parseDateForSort(text));
      }

      const classes = [];
      if (isNumeric) classes.push('num-cell');
      if (
        (col.col_type === 'currency' || col.col_type === 'percentage') &&
        cell.raw?.kind === 'number'
      ) {
        if (cell.raw.value < 0) classes.push('val-negative');
      }

      const linkBtn = formatUrlLinkButton(cell.hyperlink || text);
      tr.appendChild(
        linkBtn
          ? el(
              'td',
              {
                className: classes.join(' '),
                dataset: {
                  value: rawSortValue,
                  label: col.name,
                  rawText: text.trim(),
                },
              },
              linkBtn
            )
          : el('td', {
              className: classes.join(' '),
              text: text || '—',
              dataset: {
                value: rawSortValue,
                label: col.name,
                rawText: text.trim(),
              },
            })
      );
    }
    if (canWrite) {
      const sheetRow = sheetRowNumbers[rowIdx];
      tr.appendChild(
        el(
          'td',
          { dataset: { label: t('common.edit') } },
          el('button', {
            type: 'button',
            className: 'btn btn-secondary btn-xs',
            text: t('common.edit'),
            onClick: () =>
              openRowEditorModal({
                mode: 'edit',
                sheetKey,
                sheetTitle: title,
                columns,
                allRows: rows,
                formulaColumns,
                row,
                sheetRow,
                onSaved: () => onMutated?.(),
              }),
          })
        )
      );
    }
    tr.dataset.search = searchParts.join(' ');
    tbody.appendChild(tr);
    return tr;
  });

  const table = el(
    'table',
    { id: tableId, className: 'data-table' },
    el('caption', {
      id: captionId,
      text: canWrite
        ? t('table.caption_write', { title })
        : t('table.caption_readonly', { title }),
    }),
    el('thead', {}, theadRow),
    tbody
  );

  // Sorting implementation (reorders existing TR elements in-place without rebuilding DOM)
  function sortByButton(button) {
    const th = button.closest('th');
    if (!th) return;
    const direction = th.getAttribute('aria-sort') === 'ascending' ? 'descending' : 'ascending';
    for (const header of table.tHead.rows[0].cells) {
      header.removeAttribute('aria-sort');
    }
    th.setAttribute('aria-sort', direction);

    const colIndex = th.cellIndex;
    const type = th.dataset.type || 'text';
    const factor = direction === 'ascending' ? 1 : -1;

    const currentRows = [...tbody.rows];
    const keyed = currentRows.map((row) => {
      const td = row.cells[colIndex];
      const raw = td?.dataset.value ?? td?.textContent.trim() ?? '';
      const numVal = type === 'number' || type === 'date' ? Number(raw) : NaN;
      return { row, raw, numVal };
    });

    keyed.sort((a, b) => {
      if (type === 'number' || type === 'date') {
        const aNaN = Number.isNaN(a.numVal);
        const bNaN = Number.isNaN(b.numVal);
        if (aNaN && bNaN) return 0;
        if (aNaN) return 1;
        if (bNaN) return -1;
        return factor * (a.numVal - b.numVal);
      }
      return factor * collator.compare(a.raw, b.raw);
    });

    for (const { row } of keyed) {
      if (typeof tbody.moveBefore === 'function') {
        tbody.moveBefore(row, null);
      } else {
        tbody.appendChild(row);
      }
    }

    const sr = document.getElementById('sr-status');
    if (sr) {
      sr.textContent = t('table.sorted_sr', {
        col: button.textContent.trim(),
        dir: direction,
        count: keyed.length,
      });
    }
  }

  table.addEventListener('command', (event) => {
    if (event.command === '--sort' && event.source) {
      sortByButton(event.source);
    }
  });

  // Fallback for browsers without native Invoker Commands
  if (!('commandForElement' in HTMLButtonElement.prototype)) {
    for (const button of table.tHead.querySelectorAll('button[command="--sort"]')) {
      button.addEventListener('click', () => sortByButton(button));
    }
  }

  function applyFilter() {
    const q = searchInput.value.trim().toLowerCase();
    let visible = 0;
    for (const tr of allTrs) {
      let match = !q || tr.dataset.search.includes(q);
      if (match) {
        for (const [colIdx, expectedVal] of activeFilters.entries()) {
          if (!expectedVal) continue;
          const cellVal = tr.cells[colIdx]?.dataset.rawText || '';
          if (cellVal !== expectedVal) {
            match = false;
            break;
          }
        }
      }
      tr.hidden = !match;
      if (match) visible++;
    }
    rowCountEl.textContent =
      visible === rows.length
        ? t('common.rows_count', { count: rows.length })
        : t('common.rows_showing', { visible, total: rows.length });
  }

  searchInput.addEventListener('input', applyFilter);

  const wrapper = el(
    'div',
    {
      className: 'table-wrapper',
      tabindex: '0',
      role: 'region',
      'aria-labelledby': captionId,
    },
    table
  );

  const headerAction = canWrite
    ? el('button', {
        type: 'button',
        className: 'btn btn-primary',
        text: t('table.add_row'),
        onClick: () =>
          openRowEditorModal({
            mode: 'add',
            sheetKey,
            sheetTitle: title,
            columns,
            allRows: rows,
            formulaColumns,
            row: null,
            sheetRow: null,
            onSaved: () => onMutated?.(),
          }),
      })
    : editable
      ? el('a', {
          href: '#settings',
          className: 'btn btn-secondary',
          text: t('table.reconnect_edit'),
        })
      : el('span', { className: 'pill pill-mapped', text: t('table.readonly_pill') });

  return el(
    'section',
    { className: 'card' },
    el(
      'div',
      { className: 'card-header' },
      el(
        'div',
        {},
        el('h2', { className: 'card-title', text: title }),
        subtitle ? el('p', { className: 'card-subtitle', text: subtitle }) : null
      ),
      headerAction
    ),
    el(
      'div',
      { className: 'table-toolbar' },
      el('div', { className: 'toolbar-controls' }, searchInput, ...filterSelects),
      rowCountEl
    ),
    rows.length === 0
      ? el('p', { className: 'card-subtitle', text: t('table.no_rows') })
      : wrapper
  );
}

// --- Onboarding / Empty State ---
function renderSetupRequired(reasonTitle, reasonText) {
  return el(
    'div',
    { className: 'card empty-state' },
    el('h2', { text: reasonTitle }),
    el('p', { text: reasonText }),
    el(
      'div',
      { className: 'button-row', style: 'justify-content:center;' },
      el('a', { href: '#settings', className: 'btn btn-primary', text: t('common.open_settings') }),
      el('a', { href: '#explorer', className: 'btn btn-secondary', text: t('nav.explorer') })
    )
  );
}

// --- Interactive Portfolio Multi-View Card (Donut | Graph | Cards | Treemap) ---
const SLICE_COLORS = ['#2563eb', '#10b981', '#f59e0b', '#8b5cf6', '#ec4899', '#06b6d4', '#f97316'];

function openMarketPriceOverrideModal(item, onSaved) {
  const prev = document.getElementById('price-override-dialog');
  if (prev) prev.remove();

  const priceInput = el('input', {
    type: 'number',
    step: '0.01',
    min: '0',
    className: 'input',
    value: item.unit_market_eur != null ? item.unit_market_eur.toFixed(2) : '',
    placeholder: t('modal.price_ph'),
    required: true,
  });

  const saveBtn = el('button', {
    type: 'submit',
    className: 'btn btn-primary',
    text: t('modal.price_save'),
  });

  const resetBtn = item.is_manual_price
    ? el('button', {
        type: 'button',
        className: 'btn btn-danger',
        text: t('modal.price_reset'),
        onClick: async () => {
          await apiFetch('/api/market/override', {
            method: 'POST',
            body: { item_key: item.item_key, unit_price_eur: null },
          });
          dialog.close();
          setBanner('info', t('modal.price_reset_msg', { name: item.name }));
          onSaved();
        },
      })
    : null;

  const form = el(
    'form',
    {
      className: 'form-grid',
      onSubmit: async (e) => {
        e.preventDefault();
        saveBtn.disabled = true;
        try {
          await apiFetch('/api/market/override', {
            method: 'POST',
            body: {
              item_key: item.item_key,
              unit_price_eur: Number(priceInput.value),
            },
          });
          dialog.close();
          setBanner('success', t('modal.price_saved', { name: item.name }));
          onSaved();
        } catch (err) {
          setBanner('error', err.message);
        } finally {
          saveBtn.disabled = false;
        }
      },
    },
    el(
      'div',
      { className: 'field' },
      el('label', { text: t('modal.price_label', { qty: item.quantity }) }),
      priceInput,
      el('span', {
        className: 'field-hint',
        text: item.tcgcsv_unit_formatted
          ? t('modal.price_hint_tcg', { buy: item.unit_price || '—', raw: item.tcgcsv_unit_formatted })
          : t('modal.price_hint_local', { buy: item.unit_price || '—' }),
      })
    ),
    el(
      'div',
      { className: 'button-row' },
      saveBtn,
      resetBtn,
      el('button', {
        type: 'button',
        className: 'btn btn-secondary',
        text: t('common.cancel'),
        onClick: () => dialog.close(),
      })
    )
  );

  const dialog = el(
    'dialog',
    { id: 'price-override-dialog', className: 'matcher-dialog' },
    el(
      'div',
      { className: 'dialog-header' },
      el(
        'div',
        {},
        el('h3', { className: 'card-title', text: t('modal.price_title') }),
        el('p', { className: 'card-subtitle', text: item.name })
      ),
      el('button', {
        type: 'button',
        className: 'icon-btn',
        'aria-label': t('common.close'),
        text: '✕',
        onClick: () => dialog.close(),
      })
    ),
    el('div', { className: 'dialog-body' }, form)
  );
  dialog.addEventListener('click', (e) => {
    if (e.target === dialog) dialog.close();
  });
  document.body.appendChild(dialog);
  dialog.showModal();
  priceInput.focus();
}

function renderPortfolioInteractiveCard(data, onSelectGame) {
  let viewType = localStorage.getItem('archon_portfolio_view') || 'donut'; // 'donut' | 'graph' | 'cards' | 'treemap'
  let groupMode = 'game'; // 'game' | 'type'
  const portfolioItems = data.portfolio?.length ? data.portfolio : data.kpis || [];
  const svgNS = 'http://www.w3.org/2000/svg';
  const svgEl = (tag, attrs = {}, text = null) => {
    const n = document.createElementNS(svgNS, tag);
    for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
    if (text !== null) n.textContent = String(text);
    return n;
  };

  const bodyHost = el('div');

  const viewDefs = [
    { id: 'donut', label: t('dash.view_donut') },
    { id: 'graph', label: t('dash.view_graph') },
    { id: 'curve', label: t('dash.view_curve') },
    { id: 'cards', label: t('dash.view_cards') },
    { id: 'treemap', label: t('dash.view_treemap') },
  ];
  const viewButtons = {};
  const viewSwitcher = el(
    'div',
    { className: 'view-segmented', role: 'tablist', 'aria-label': 'Portfolio view mode' },
    ...viewDefs.map((v) => {
      const btn = el('button', {
        type: 'button',
        role: 'tab',
        className: `view-seg-btn${viewType === v.id ? ' active' : ''}`,
        text: v.label,
        onClick: () => {
          viewType = v.id;
          localStorage.setItem('archon_portfolio_view', viewType);
          for (const [k, b] of Object.entries(viewButtons)) {
            b.classList.toggle('active', k === viewType);
          }
          renderBody();
        },
      });
      viewButtons[v.id] = btn;
      return btn;
    })
  );

  const modeGameBtn = el('button', {
    type: 'button',
    className: 'btn btn-primary btn-xs',
    text: t('dash.by_game'),
    onClick: () => {
      groupMode = 'game';
      modeGameBtn.className = 'btn btn-primary btn-xs';
      modeTypeBtn.className = 'btn btn-secondary btn-xs';
      renderBody();
    },
  });
  const modeTypeBtn = el('button', {
    type: 'button',
    className: 'btn btn-secondary btn-xs',
    text: t('dash.sealed_vs_singles'),
    onClick: () => {
      groupMode = 'type';
      modeTypeBtn.className = 'btn btn-primary btn-xs';
      modeGameBtn.className = 'btn btn-secondary btn-xs';
      renderBody();
    },
  });

  function buildMetricStrip() {
    return portfolioItems.length > 0
      ? el(
          'div',
          { className: 'portfolio-strip' },
          ...portfolioItems.map((m) =>
            el(
              'div',
              { className: `portfolio-metric tone-${m.tone}` },
              el('span', { className: 'portfolio-metric-label', text: translateDomainLabel(m.label) }),
              el('span', { className: 'portfolio-metric-value', text: m.formatted_value }),
              el('span', { className: 'kpi-source', text: translateSheetTitle(m.source_sheet) })
            )
          )
        )
      : el('p', { className: 'card-subtitle', text: t('dash.no_portfolio_metrics') });
  }

  function buildDonutBox(slices) {
    const donutWrap = el('div', { className: 'donut-box' });
    if (slices.length === 0) {
      donutWrap.appendChild(
        el('p', { className: 'card-subtitle', text: t('dash.no_stock_comp') })
      );
      return donutWrap;
    }

    const total = slices.reduce((acc, s) => acc + s.value_eur, 0) || 1;
    const radius = 78;
    const circumference = 2 * Math.PI * radius;
    let offset = 0;

    const svg = svgEl('svg', {
      viewBox: '0 0 220 220',
      class: 'donut-svg',
      role: 'img',
      'aria-label': t('dash.portfolio'),
    });

    const centerVal = svgEl(
      'text',
      { x: '110', y: '105', 'text-anchor': 'middle', fill: 'currentColor', 'font-size': '17', 'font-weight': '800' },
      data.stock_total_formatted || `${total.toFixed(0)} €`
    );
    const centerLbl = svgEl(
      'text',
      { x: '110', y: '124', 'text-anchor': 'middle', fill: 'currentColor', 'fill-opacity': '0.65', 'font-size': '11' },
      t('dash.total_stock_value')
    );
    const centerSub = svgEl(
      'text',
      { x: '110', y: '140', 'text-anchor': 'middle', fill: 'currentColor', 'fill-opacity': '0.55', 'font-size': '10.5' },
      groupMode === 'game' ? t('dash.click_game_filter') : t('dash.hover_segments')
    );

    const legend = el('div', { className: 'donut-legend' });

    slices.forEach((slice, idx) => {
      const displayLbl = translateDomainLabel(slice.label);
      const color = SLICE_COLORS[idx % SLICE_COLORS.length];
      const frac = slice.value_eur / total;
      const dashLen = Math.max(2, frac * circumference - 2);
      const circle = svgEl('circle', {
        cx: '110',
        cy: '110',
        r: String(radius),
        fill: 'none',
        stroke: color,
        'stroke-width': '22',
        'stroke-dasharray': `${dashLen} ${circumference}`,
        'stroke-dashoffset': String(-offset),
        transform: 'rotate(-90 110 110)',
        class: 'donut-segment',
      });
      circle.appendChild(
        svgEl('title', {}, `${displayLbl}: ${slice.formatted_value} (${slice.share_pct.toFixed(1)}%)`)
      );

      const highlight = () => {
        centerVal.textContent = slice.formatted_value;
        centerLbl.textContent = displayLbl;
        centerSub.textContent = `${slice.share_pct.toFixed(1)}% · ${t('common.lots', { count: slice.item_count })}`;
        circle.classList.add('active');
        chip.classList.add('active');
      };
      const reset = () => {
        centerVal.textContent = data.stock_total_formatted || `${total.toFixed(0)} €`;
        centerLbl.textContent = t('dash.total_stock_value');
        centerSub.textContent = groupMode === 'game' ? t('dash.click_game_filter') : t('dash.hover_segments');
        circle.classList.remove('active');
        chip.classList.remove('active');
      };
      const activate = () => {
        if (groupMode === 'game' && onSelectGame) onSelectGame(slice.label);
      };

      const chip = el(
        'button',
        {
          type: 'button',
          className: 'legend-chip',
          onMouseenter: highlight,
          onMouseleave: reset,
          onClick: activate,
        },
        el('span', { className: 'legend-swatch', style: `background:${color};` }),
        `${displayLbl} (${slice.share_pct.toFixed(0)}%)`
      );

      circle.addEventListener('mouseenter', highlight);
      circle.addEventListener('mouseleave', reset);
      circle.addEventListener('click', activate);

      svg.appendChild(circle);
      legend.appendChild(chip);
      offset += frac * circumference;
    });

    svg.appendChild(centerVal);
    svg.appendChild(centerLbl);
    svg.appendChild(centerSub);
    donutWrap.replaceChildren(svg, legend);
    return donutWrap;
  }

  function buildBarGraph(slices) {
    if (slices.length === 0) {
      return el('p', { className: 'card-subtitle', text: t('dash.no_graph_data') });
    }
    const W = 760;
    const H = 250;
    const pad = { top: 24, right: 20, bottom: 54, left: 72 };
    const plotW = W - pad.left - pad.right;
    const plotH = H - pad.top - pad.bottom;
    const maxVal = Math.max(...slices.map((s) => s.value_eur), 1);

    const svg = svgEl('svg', {
      viewBox: `0 0 ${W} ${H}`,
      className: 'chart-svg',
      role: 'img',
      'aria-label': 'Portfolio bar graph',
    });

    for (let i = 0; i <= 4; i++) {
      const v = (maxVal * i) / 4;
      const y = pad.top + plotH - (i / 4) * plotH;
      svg.appendChild(
        svgEl('line', { x1: pad.left, x2: W - pad.right, y1: y, y2: y, stroke: 'currentColor', 'stroke-opacity': '0.12' })
      );
      svg.appendChild(
        svgEl('text', { x: pad.left - 8, y: y + 4, 'text-anchor': 'end', fill: 'currentColor', 'fill-opacity': '0.6', 'font-size': '11' }, formatCompactNumber(v, '€'))
      );
    }

    const step = plotW / slices.length;
    const barW = Math.max(24, Math.min(72, step * 0.58));

    slices.forEach((s, idx) => {
      const displayLbl = translateDomainLabel(s.label);
      const color = SLICE_COLORS[idx % SLICE_COLORS.length];
      const x = pad.left + step * idx + (step - barW) / 2;
      const h = Math.max(4, (s.value_eur / maxVal) * plotH);
      const y = pad.top + plotH - h;

      const g = svgEl('g', { style: groupMode === 'game' ? 'cursor:pointer;' : '' });
      const rect = svgEl('rect', { x, y, width: barW, height: h, rx: '6', fill: color, 'fill-opacity': '0.9' });
      rect.appendChild(svgEl('title', {}, `${displayLbl}: ${s.formatted_value} (${s.share_pct.toFixed(1)}%)`));
      g.appendChild(rect);

      g.appendChild(
        svgEl('text', { x: x + barW / 2, y: y - 6, 'text-anchor': 'middle', fill: 'currentColor', 'font-size': '11', 'font-weight': '700' }, `${s.share_pct.toFixed(0)}%`)
      );
      const shortLbl = displayLbl.length > 15 ? `${displayLbl.slice(0, 14)}…` : displayLbl;
      g.appendChild(
        svgEl('text', { x: x + barW / 2, y: H - 22, 'text-anchor': 'middle', fill: 'currentColor', 'fill-opacity': '0.75', 'font-size': '11.5', 'font-weight': '600' }, shortLbl)
      );
      g.appendChild(
        svgEl('text', { x: x + barW / 2, y: H - 7, 'text-anchor': 'middle', fill: 'currentColor', 'fill-opacity': '0.55', 'font-size': '10.5' }, s.formatted_value)
      );
      if (groupMode === 'game' && onSelectGame) {
        g.addEventListener('click', () => onSelectGame(s.label));
      }
      svg.appendChild(g);
    });

    return el('div', { className: 'chart-svg-wrap' }, svg);
  }

  function buildTreemap(slices) {
    if (slices.length === 0) {
      return el('p', { className: 'card-subtitle', text: t('dash.no_treemap_data') });
    }
    return el(
      'div',
      { className: 'treemap-grid' },
      ...slices.map((s, idx) => {
        const displayLbl = translateDomainLabel(s.label);
        const color = SLICE_COLORS[idx % SLICE_COLORS.length];
        const flexBasis = Math.max(18, Math.min(48, Math.round(s.share_pct * 1.4)));
        return el(
          'button',
          {
            type: 'button',
            className: 'treemap-tile',
            style: `background:${color}; flex: ${Math.max(1, Math.round(s.share_pct))} 1 ${flexBasis}%;`,
            title: `${displayLbl}: ${s.formatted_value} (${s.share_pct.toFixed(1)}%)`,
            onClick: () => {
              if (groupMode === 'game' && onSelectGame) onSelectGame(s.label);
            },
          },
          el('span', { className: 'treemap-tile-label', text: displayLbl }),
          el('span', { className: 'treemap-tile-val', text: s.formatted_value }),
          el('span', {
            className: 'treemap-tile-sub',
            text: `${s.share_pct.toFixed(1)}% · ${t('common.lots', { count: s.item_count })}`,
          })
        );
      })
    );
  }

  function buildEvolutionCurve() {
    const pts = data.portfolio_curve || [];
    if (pts.length === 0) {
      return el('p', {
        className: 'card-subtitle',
        text: t('dash.no_curve_data'),
      });
    }

    const W = 820;
    const H = 260;
    const pad = { top: 24, right: 24, bottom: 48, left: 74 };
    const plotW = W - pad.left - pad.right;
    const plotH = H - pad.top - pad.bottom;

    const allVals = pts.flatMap((p) =>
      p.market_eur != null ? [p.cost_eur, p.market_eur] : [p.cost_eur]
    );
    const minVal = Math.min(...allVals, 0);
    const maxVal = Math.max(...allVals, 1) * 1.06;
    const range = maxVal - minVal || 1;
    const xAt = (i) =>
      pts.length === 1 ? pad.left + plotW / 2 : pad.left + (plotW * i) / (pts.length - 1);
    const yAt = (v) => pad.top + plotH - ((v - minVal) / range) * plotH;

    const svg = svgEl('svg', {
      viewBox: `0 0 ${W} ${H}`,
      className: 'chart-svg',
      role: 'img',
      'aria-label': 'Stock evolution curve over time',
    });

    // Subtle area gradient
    const defs = svgEl('defs');
    const grad = svgEl('linearGradient', { id: 'curve-cost-grad', x1: '0', y1: '0', x2: '0', y2: '1' });
    grad.appendChild(svgEl('stop', { offset: '0%', 'stop-color': '#2563eb', 'stop-opacity': '0.28' }));
    grad.appendChild(svgEl('stop', { offset: '100%', 'stop-color': '#2563eb', 'stop-opacity': '0.02' }));
    defs.appendChild(grad);
    svg.appendChild(defs);

    // Y-axis gridlines
    for (let i = 0; i <= 4; i++) {
      const v = minVal + (range * i) / 4;
      const y = yAt(v);
      svg.appendChild(
        svgEl('line', { x1: pad.left, x2: W - pad.right, y1: y, y2: y, stroke: 'currentColor', 'stroke-opacity': '0.12' })
      );
      svg.appendChild(
        svgEl('text', { x: pad.left - 8, y: y + 4, 'text-anchor': 'end', fill: 'currentColor', 'fill-opacity': '0.6', 'font-size': '11' }, formatCompactNumber(v, '€'))
      );
    }

    // Cost basis curve + area
    const costCoords = pts.map((p, i) => ({ x: xAt(i), y: yAt(p.cost_eur), p }));
    if (costCoords.length >= 2) {
      const lineD = costCoords.map((c, i) => `${i === 0 ? 'M' : 'L'} ${c.x} ${c.y}`).join(' ');
      const areaD = `${lineD} L ${costCoords[costCoords.length - 1].x} ${pad.top + plotH} L ${costCoords[0].x} ${pad.top + plotH} Z`;
      svg.appendChild(svgEl('path', { d: areaD, fill: 'url(#curve-cost-grad)' }));
      svg.appendChild(
        svgEl('path', {
          d: lineD,
          fill: 'none',
          stroke: '#2563eb',
          'stroke-width': '3',
          'stroke-linejoin': 'round',
          'stroke-linecap': 'round',
        })
      );
    }

    // Live market curve (emerald) when >= 2 market points exist
    const mktCoords = pts
      .map((p, i) => (p.market_eur != null ? { x: xAt(i), y: yAt(p.market_eur), p } : null))
      .filter(Boolean);
    if (mktCoords.length >= 2) {
      const mktD = mktCoords.map((c, i) => `${i === 0 ? 'M' : 'L'} ${c.x} ${c.y}`).join(' ');
      svg.appendChild(
        svgEl('path', {
          d: mktD,
          fill: 'none',
          stroke: '#10b981',
          'stroke-width': '2.5',
          'stroke-dasharray': '6 4',
          'stroke-linejoin': 'round',
          'stroke-linecap': 'round',
        })
      );
    }

    // Interactive readout bar
    const formatReadout = (pt) =>
      t('dash.curve_readout', { label: pt.label, cost: pt.cost_formatted }) +
      (pt.market_formatted ? t('dash.curve_readout_mkt', { market: pt.market_formatted }) : '');
    const latest = pts[pts.length - 1];
    const readout = el('div', {
      className: 'card-subtitle',
      style: 'margin-bottom:8px; font-weight:600;',
      text: formatReadout(latest),
    });

    // Hoverable dots + X-axis labels
    const stride = pts.length > 9 ? Math.ceil(pts.length / 8) : 1;
    costCoords.forEach((c, idx) => {
      const dot = svgEl('circle', {
        cx: c.x,
        cy: c.y,
        r: '5',
        fill: '#2563eb',
        stroke: 'var(--surface)',
        'stroke-width': '2',
        style: 'cursor:pointer;',
      });
      dot.appendChild(svgEl('title', {}, formatReadout(c.p)));
      dot.addEventListener('mouseenter', () => {
        readout.textContent = formatReadout(c.p);
      });
      svg.appendChild(dot);

      if (c.p.market_eur != null) {
        const mDot = svgEl('circle', {
          cx: c.x,
          cy: yAt(c.p.market_eur),
          r: '4.5',
          fill: '#10b981',
          stroke: 'var(--surface)',
          'stroke-width': '2',
        });
        mDot.appendChild(svgEl('title', {}, formatReadout(c.p)));
        svg.appendChild(mDot);
      }

      if (idx % stride === 0 || idx === pts.length - 1) {
        svg.appendChild(
          svgEl(
            'text',
            { x: c.x, y: H - 14, 'text-anchor': 'middle', fill: 'currentColor', 'fill-opacity': '0.65', 'font-size': '11' },
            c.p.label
          )
        );
      }
    });

    const legend = el(
      'div',
      { className: 'donut-legend', style: 'justify-content:flex-start; margin-top:8px;' },
      el('span', { className: 'cash-detail-chip' }, el('span', { className: 'legend-swatch', style: 'background:#2563eb; display:inline-block; margin-right:6px;' }), t('dash.curve_legend_cost')),
      mktCoords.length > 0
        ? el('span', { className: 'cash-detail-chip' }, el('span', { className: 'legend-swatch', style: 'background:#10b981; display:inline-block; margin-right:6px;' }), t('dash.curve_legend_mkt'))
        : null
    );

    return el('div', {}, readout, el('div', { className: 'chart-svg-wrap' }, svg), legend);
  }

  function renderBody() {
    const slices = groupMode === 'game' ? data.portfolio_by_game || [] : data.portfolio_by_type || [];
    if (viewType === 'donut') {
      bodyHost.replaceChildren(
        el('div', { className: 'portfolio-layout' }, buildDonutBox(slices), buildMetricStrip())
      );
    } else if (viewType === 'graph') {
      bodyHost.replaceChildren(
        el('div', { className: 'section-stack' }, buildBarGraph(slices), buildMetricStrip())
      );
    } else if (viewType === 'curve') {
      bodyHost.replaceChildren(
        el('div', { className: 'section-stack' }, buildEvolutionCurve(), buildMetricStrip())
      );
    } else if (viewType === 'treemap') {
      bodyHost.replaceChildren(
        el('div', { className: 'section-stack' }, buildTreemap(slices), buildMetricStrip())
      );
    } else {
      // 'cards'
      const sliceCards = slices.length
        ? el(
            'div',
            { className: 'portfolio-strip', style: 'margin-top:12px;' },
            ...slices.map((s, idx) => {
              const color = SLICE_COLORS[idx % SLICE_COLORS.length];
              return el(
                'div',
                {
                  className: 'portfolio-metric',
                  style: `border-left: 4px solid ${color}; cursor:${groupMode === 'game' ? 'pointer' : 'default'};`,
                  onClick: () => {
                    if (groupMode === 'game' && onSelectGame) onSelectGame(s.label);
                  },
                },
                el('span', { className: 'portfolio-metric-label', text: translateDomainLabel(s.label) }),
                el('span', { className: 'portfolio-metric-value', text: s.formatted_value }),
                el('span', { className: 'kpi-source', text: `${s.share_pct.toFixed(1)}% · ${t('common.lots', { count: s.item_count })}` })
              );
            })
          )
        : null;
      bodyHost.replaceChildren(buildMetricStrip(), sliceCards);
    }
  }

  renderBody();

  return el(
    'section',
    { className: 'portfolio-banner' },
    el(
      'div',
      { className: 'card-header', style: 'margin-bottom:14px;' },
      el(
        'div',
        {},
        el('h2', { className: 'card-title', text: t('dash.portfolio') }),
        el('p', {
          className: 'card-subtitle',
          text: data.active_period
            ? t('dash.portfolio_sub_period', { period: data.active_period })
            : t('dash.portfolio_sub'),
        })
      ),
      el(
        'div',
        { className: 'button-row' },
        viewSwitcher,
        modeGameBtn,
        modeTypeBtn,
        el('a', { href: '#sheet/bilan', className: 'btn btn-secondary btn-xs', text: t('dash.open_bilan') })
      )
    ),
    bodyHost
  );
}

// --- Interactive Versement Modal (Feature 3) ---
function openVersementModal(participants, activePeriod, onSaved) {
  const existing = document.getElementById('versement-dialog');
  if (existing) existing.remove();

  const loggedEmail = (state.status?.account_email || '').toLowerCase();
  const names = participants.length
    ? participants.map((p) => p.name)
    : ['Kim', 'Kevin', 'Quentin', 'Etienne'];

  const defaultName =
    names.find((n) => loggedEmail.includes(n.toLowerCase())) ||
    participants.find((p) => !p.is_paid)?.name ||
    names[0];

  const participantSelect = el(
    'select',
    { className: 'select' },
    ...names.map((n) => el('option', { value: n, text: n, selected: n === defaultName }))
  );

  const selectedObj = participants.find((p) => p.name === defaultName);
  const amountInput = el('input', {
    type: 'number',
    step: '0.01',
    min: '0.01',
    className: 'input',
    value: selectedObj && selectedObj.due_eur > 0 ? selectedObj.due_eur.toFixed(2) : '',
    placeholder: 'e.g. 250.00',
    required: true,
  });

  participantSelect.addEventListener('change', () => {
    const p = participants.find((x) => x.name === participantSelect.value);
    if (p && p.due_eur > 0) amountInput.value = p.due_eur.toFixed(2);
  });

  const errorBox = el('div');
  const submitBtn = el('button', {
    type: 'submit',
    className: 'btn btn-primary',
    text: t('modal.contrib_submit'),
  });

  const form = el(
    'form',
    {
      className: 'form-grid',
      onSubmit: async (e) => {
        e.preventDefault();
        submitBtn.disabled = true;
        errorBox.replaceChildren();
        try {
          await apiFetch('/api/mensuel/versement', {
            method: 'POST',
            body: {
              participant: participantSelect.value,
              amount_eur: Number(amountInput.value),
              month: activePeriod || null,
            },
          });
          dialog.close();
          setBanner(
            'success',
            t('modal.contrib_saved', {
              amount: Number(amountInput.value).toFixed(2),
              participant: participantSelect.value,
            })
          );
          onSaved();
        } catch (err) {
          errorBox.replaceChildren(
            el(
              'div',
              { className: 'banner banner-error', style: 'margin:0 0 12px 0;' },
              el('span', { text: err.message })
            )
          );
        } finally {
          submitBtn.disabled = false;
        }
      },
    },
    errorBox,
    el('div', { className: 'field' }, el('label', { text: t('modal.contrib_participant') }), participantSelect),
    el(
      'div',
      { className: 'field' },
      el('label', { text: t('modal.contrib_amount', { period: activePeriod || t('modal.contrib_current_month') }) }),
      amountInput,
      el('span', {
        className: 'field-hint',
        text: t('modal.contrib_hint'),
      })
    ),
    el(
      'div',
      { className: 'button-row' },
      submitBtn,
      el('button', {
        type: 'button',
        className: 'btn btn-secondary',
        text: t('common.cancel'),
        onClick: () => dialog.close(),
      })
    )
  );

  const dialog = el(
    'dialog',
    { id: 'versement-dialog', className: 'matcher-dialog' },
    el(
      'div',
      { className: 'dialog-header' },
      el(
        'div',
        {},
        el('h3', { className: 'card-title', text: t('modal.contrib_title') }),
        el('p', {
          className: 'card-subtitle',
          text: state.status?.account_email
            ? t('modal.contrib_signed_in', { email: state.status.account_email })
            : t('modal.contrib_sub'),
        })
      ),
      el('button', {
        type: 'button',
        className: 'icon-btn',
        'aria-label': t('common.close'),
        text: '✕',
        onClick: () => dialog.close(),
      })
    ),
    el('div', { className: 'dialog-body' }, form)
  );

  dialog.addEventListener('click', (e) => {
    if (e.target === dialog) dialog.close();
  });
  document.body.appendChild(dialog);
  dialog.showModal();
}

// --- Editable "Next Target" Modal (Feature 4) ---
function openNextTargetModal(existingTarget, onSaved) {
  const prev = document.getElementById('target-dialog');
  if (prev) prev.remove();

  const isEdit = Boolean(existingTarget);
  const titleInput = el('input', {
    type: 'text',
    className: 'input',
    required: true,
    value: existingTarget?.title || '',
    placeholder: t('modal.target_name_ph'),
  });
  const gameSelect = el(
    'select',
    { className: 'select' },
    ...['', 'One Piece', 'Lorcana', 'Pokémon', 'Riftbound', 'Dragon Ball Fusion World', 'Star Wars Unlimited', 'Other'].map(
      (g) => el('option', { value: g, text: g || t('modal.target_select_game'), selected: (existingTarget?.game || '') === g })
    )
  );
  const typeSelect = el(
    'select',
    { className: 'select' },
    ...[
      { val: 'Single', lbl: t('type.Single') },
      { val: 'Sealed', lbl: t('type.Sealed') },
      { val: 'Lot', lbl: t('type.Lot') },
    ].map((opt) =>
      el('option', {
        value: opt.val,
        text: opt.lbl,
        selected:
          (existingTarget?.target_type || 'Single') === opt.val ||
          (opt.val === 'Sealed' && existingTarget?.target_type === 'Scellé'),
      })
    )
  );
  const prioritySelect = el(
    'select',
    { className: 'select' },
    ...['High', 'Medium', 'Low'].map((p) =>
      el('option', { value: p, text: t(`prio.${p}`), selected: (existingTarget?.priority || 'Medium') === p })
    )
  );
  const priceInput = el('input', {
    type: 'number',
    step: '0.01',
    min: '0',
    className: 'input',
    value: existingTarget?.target_price_eur != null ? String(existingTarget.target_price_eur) : '',
    placeholder: t('modal.target_price_ph'),
  });
  const linkInput = el('input', {
    type: 'url',
    className: 'input',
    value: existingTarget?.link_url || '',
    placeholder: 'https://www.cardmarket.com/...',
  });
  const notesInput = el('input', {
    type: 'text',
    className: 'input',
    value: existingTarget?.notes || '',
    placeholder: t('modal.target_notes_ph'),
  });

  const submitBtn = el('button', {
    type: 'submit',
    className: 'btn btn-primary',
    text: isEdit ? t('modal.target_save') : t('modal.target_add'),
  });

  const form = el(
    'form',
    {
      className: 'form-grid',
      onSubmit: async (e) => {
        e.preventDefault();
        submitBtn.disabled = true;
        try {
          const body = {
            title: titleInput.value.trim(),
            game: gameSelect.value,
            target_type: typeSelect.value,
            priority: prioritySelect.value,
            target_price_eur: priceInput.value ? Number(priceInput.value) : null,
            link_url: linkInput.value.trim() || null,
            notes: notesInput.value.trim(),
            status: existingTarget?.status || 'hunting',
          };
          if (isEdit) {
            await apiFetch(`/api/targets/${existingTarget.id}`, { method: 'PUT', body });
          } else {
            await apiFetch('/api/targets', { method: 'POST', body });
          }
          dialog.close();
          onSaved();
        } catch (err) {
          setBanner('error', err.message);
        } finally {
          submitBtn.disabled = false;
        }
      },
    },
    el('div', { className: 'field' }, el('label', { text: t('modal.target_name') }), titleInput),
    el('div', { className: 'field' }, el('label', { text: t('modal.target_game') }), gameSelect),
    el('div', { className: 'field' }, el('label', { text: t('modal.target_type') }), typeSelect),
    el('div', { className: 'field' }, el('label', { text: t('modal.target_priority') }), prioritySelect),
    el('div', { className: 'field' }, el('label', { text: t('modal.target_price') }), priceInput),
    el('div', { className: 'field' }, el('label', { text: t('modal.target_link') }), linkInput),
    el('div', { className: 'field' }, el('label', { text: t('modal.target_notes') }), notesInput),
    el(
      'div',
      { className: 'button-row' },
      submitBtn,
      el('button', {
        type: 'button',
        className: 'btn btn-secondary',
        text: t('common.cancel'),
        onClick: () => dialog.close(),
      })
    )
  );

  const dialog = el(
    'dialog',
    { id: 'target-dialog', className: 'matcher-dialog' },
    el(
      'div',
      { className: 'dialog-header' },
      el('h3', { className: 'card-title', text: isEdit ? t('modal.target_edit') : t('modal.target_add') }),
      el('button', {
        type: 'button',
        className: 'icon-btn',
        'aria-label': t('common.close'),
        text: '✕',
        onClick: () => dialog.close(),
      })
    ),
    el('div', { className: 'dialog-body' }, form)
  );
  dialog.addEventListener('click', (e) => {
    if (e.target === dialog) dialog.close();
  });
  document.body.appendChild(dialog);
  dialog.showModal();
}

// --- Radial Concept Word Map for Frais (Feature 1) ---
function categorizeExpense(motif, type, notes) {
  const txt = normalizeHeaderName(`${motif} ${type} ${notes}`);
  if (txt.includes('grad') || txt.includes('psa') || txt.includes('bgs') || txt.includes('beckett') || txt.includes('cgc') || txt.includes('pca')) {
    return 'Grading';
  }
  if (txt.includes('port') || txt.includes('livraison') || txt.includes('expedition') || txt.includes('envoi') || txt.includes('colis') || txt.includes('ship')) {
    return 'Shipping & Logistics';
  }
  if (txt.includes('avance') || txt.includes('partage') || txt.includes('commun') || txt.includes('rembours')) {
    return 'Advances & Shared';
  }
  if (txt.includes('sleeve') || txt.includes('topload') || txt.includes('binder') || txt.includes('fourniture') || txt.includes('protec') || txt.includes('materiel')) {
    return 'Supplies & Gear';
  }
  if (txt.includes('commission') || txt.includes('frais') || txt.includes('banque') || txt.includes('tva') || txt.includes('douane') || txt.includes('tax')) {
    return 'Platform & Fees';
  }
  return 'Other Costs';
}

function renderFraisWordMapCard(columns, rows, onSelectCategory) {
  const findCol = (keys) =>
    columns.find((c) => keys.some((k) => normalizeHeaderName(c.name).includes(k)))?.index;

  const dateCol = findCol(['date']) ?? 0;
  const motifCol = findCol(['motif']) ?? 1;
  const amountCol = findCol(['montant']) ?? 2;
  const payeurCol = findCol(['payeur']) ?? 3;
  const typeCol = findCol(['type']) ?? 5;
  const notesCol = findCol(['notes']) ?? 6;

  const now = new Date();
  const currentMonthKey = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}`;
  const monthKeys = new Set();
  const parsedRows = rows.map((r) => {
    const dStr = (r[dateCol]?.formatted || '').trim();
    let mKey = '';
    const m1 = dStr.match(/^(\d{2})[/-](\d{2})[/-](\d{4})/);
    const m2 = dStr.match(/^(\d{4})[/-](\d{2})[/-](\d{2})/);
    if (m1) mKey = `${m1[3]}-${m1[2]}`;
    else if (m2) mKey = `${m2[1]}-${m2[2]}`;
    if (mKey) monthKeys.add(mKey);

    const motif = (r[motifCol]?.formatted || '').trim() || 'Expense';
    const type = (r[typeCol]?.formatted || '').trim();
    const notes = (r[notesCol]?.formatted || '').trim();
    const payeur = (r[payeurCol]?.formatted || '').trim();
    const amount = r[amountCol]?.raw?.kind === 'number' ? r[amountCol].raw.value : 0;
    const category = categorizeExpense(motif, type, notes);
    return { mKey, motif, type, notes, payeur, amount, category };
  });

  const sortedMonths = [...monthKeys].sort().reverse();
  let selectedMonth = monthKeys.has(currentMonthKey) ? currentMonthKey : 'all';
  let activeCategory = null;

  const monthSelect = el(
    'select',
    { className: 'select', 'aria-label': t('frais.map_title') },
    el('option', {
      value: 'all',
      text: t('frais.all_costs', { count: parsedRows.length }),
      selected: selectedMonth === 'all',
    }),
    ...sortedMonths.map((m) =>
      el('option', {
        value: m,
        text: m === currentMonthKey ? t('frais.current_month', { month: m }) : m,
        selected: selectedMonth === m,
      })
    )
  );

  const mapHost = el('div', { className: 'wordmap-container' });

  const CATEGORY_PALETTE = {
    Grading: { color: '#3b8299', side: 'left', slot: 0 },
    'Shipping & Logistics': { color: '#e06c50', side: 'right', slot: 0 },
    'Advances & Shared': { color: '#d99b26', side: 'right', slot: 1 },
    'Supplies & Gear': { color: '#4b8b5b', side: 'right', slot: 2 },
    'Platform & Fees': { color: '#6e5fa8', side: 'left', slot: 2 },
    'Other Costs': { color: '#c76b4c', side: 'left', slot: 1 },
  };

  function drawWordMap() {
    const filtered =
      selectedMonth === 'all'
        ? parsedRows
        : parsedRows.filter((r) => r.mKey === selectedMonth);

    const groups = new Map();
    let grandTotal = 0;
    for (const r of filtered) {
      grandTotal += r.amount;
      if (!groups.has(r.category)) {
        groups.set(r.category, { total: 0, count: 0, leaves: new Map() });
      }
      const g = groups.get(r.category);
      g.total += r.amount;
      g.count += 1;
      const leafLabel = r.motif + (r.payeur ? ` (${r.payeur})` : '');
      g.leaves.set(leafLabel, (g.leaves.get(leafLabel) || 0) + r.amount);
    }

    const svgNS = 'http://www.w3.org/2000/svg';
    const svgEl = (tag, attrs = {}, text = null) => {
      const n = document.createElementNS(svgNS, tag);
      for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, String(v));
      if (text !== null) n.textContent = String(text);
      return n;
    };

    const W = 1040;
    const H = 480;
    const cx = W / 2;
    const cy = H / 2;
    const svg = svgEl('svg', {
      viewBox: `0 0 ${W} ${H}`,
      class: 'wordmap-svg',
      role: 'img',
      'aria-label': 'Concept Word Map of Frais Costs',
    });

    const slotY = [95, 240, 385];
    const allCats = Object.keys(CATEGORY_PALETTE);

    for (const catName of allCats) {
      const meta = CATEGORY_PALETTE[catName];
      const info = groups.get(catName) || { total: 0, count: 0, leaves: new Map() };
      const isLeft = meta.side === 'left';
      const nx = isLeft ? 285 : 755;
      const ny = slotY[meta.slot];
      const isDimmed = (activeCategory && activeCategory !== catName) || info.count === 0;

      const branchG = svgEl('g', {
        class: `wm-branch${isDimmed ? ' wm-dimmed' : ''}`,
      });

      const ctrl1x = isLeft ? cx - 90 : cx + 90;
      const ctrl2x = isLeft ? nx + 90 : nx - 90;
      branchG.appendChild(
        svgEl('path', {
          d: `M ${cx} ${cy} C ${ctrl1x} ${cy}, ${ctrl2x} ${ny}, ${nx} ${ny}`,
          fill: 'none',
          stroke: meta.color,
          'stroke-width': info.count > 0 ? '6' : '2.5',
          'stroke-opacity': info.count > 0 ? '0.85' : '0.35',
          'stroke-linecap': 'round',
        })
      );

      const topLeaves = [...info.leaves.entries()]
        .sort((a, b) => b[1] - a[1])
        .slice(0, 3);
      const leafOffsets = topLeaves.length === 1 ? [0] : topLeaves.length === 2 ? [-26, 26] : [-38, 0, 38];

      topLeaves.forEach(([leafName, leafAmt], lIdx) => {
        const lx = isLeft ? 155 : 885;
        const ly = ny + leafOffsets[lIdx];
        const edgeX = isLeft ? nx - 78 : nx + 78;
        branchG.appendChild(
          svgEl('path', {
            d: `M ${edgeX} ${ny} C ${(edgeX + lx) / 2} ${ny}, ${(edgeX + lx) / 2} ${ly}, ${lx} ${ly}`,
            fill: 'none',
            stroke: meta.color,
            'stroke-width': '2',
            'stroke-opacity': '0.7',
          })
        );
        const shortLeaf = leafName.length > 22 ? `${leafName.slice(0, 21)}…` : leafName;
        branchG.appendChild(
          svgEl(
            'text',
            {
              x: isLeft ? lx - 8 : lx + 8,
              y: ly + 4,
              'text-anchor': isLeft ? 'end' : 'start',
              fill: 'currentColor',
              'font-size': '11.5',
              'font-weight': '600',
            },
            `${shortLeaf} · ${leafAmt.toFixed(0)}€`
          )
        );
      });

      branchG.appendChild(
        svgEl('rect', {
          x: nx - 78,
          y: ny - 26,
          width: '156',
          height: '52',
          rx: '12',
          fill: meta.color,
        })
      );
      branchG.appendChild(
        svgEl(
          'text',
          {
            x: nx,
            y: ny - 4,
            'text-anchor': 'middle',
            fill: '#ffffff',
            'font-size': '12.5',
            'font-weight': '700',
          },
          t(`frais.cat.${catName}`)
        )
      );
      branchG.appendChild(
        svgEl(
          'text',
          {
            x: nx,
            y: ny + 15,
            'text-anchor': 'middle',
            fill: '#ffffff',
            'fill-opacity': '0.9',
            'font-size': '11.5',
          },
          info.count > 0 ? `${info.total.toFixed(2)} € (${info.count})` : '0,00 €'
        )
      );

      branchG.addEventListener('click', () => {
        activeCategory = activeCategory === catName ? null : catName;
        drawWordMap();
        onSelectCategory?.(activeCategory);
      });
      svg.appendChild(branchG);
    }

    const hubG = svgEl('g', { style: 'cursor:pointer;' });
    hubG.appendChild(
      svgEl('circle', {
        cx,
        cy,
        r: '76',
        fill: 'var(--surface)',
        stroke: '#d99b26',
        'stroke-width': '5',
      })
    );
    hubG.appendChild(
      svgEl(
        'text',
        {
          x: cx,
          y: cy - 12,
          'text-anchor': 'middle',
          fill: 'currentColor',
          'font-size': '20',
          'font-weight': '800',
          'letter-spacing': '0.06em',
        },
        t('frais.center')
      )
    );
    hubG.appendChild(
      svgEl(
        'text',
        {
          x: cx,
          y: cy + 14,
          'text-anchor': 'middle',
          fill: 'var(--accent)',
          'font-size': '16',
          'font-weight': '700',
        },
        `${grandTotal.toFixed(2)} €`
      )
    );
    hubG.appendChild(
      svgEl(
        'text',
        {
          x: cx,
          y: cy + 34,
          'text-anchor': 'middle',
          fill: 'currentColor',
          'fill-opacity': '0.6',
          'font-size': '10.5',
        },
        selectedMonth === 'all' ? t('frais.entries', { count: filtered.length }) : selectedMonth
      )
    );
    hubG.addEventListener('click', () => {
      activeCategory = null;
      drawWordMap();
      onSelectCategory?.(null);
    });
    svg.appendChild(hubG);

    mapHost.replaceChildren(svg);
  }

  monthSelect.addEventListener('change', () => {
    selectedMonth = monthSelect.value;
    drawWordMap();
  });

  drawWordMap();

  return el(
    'section',
    { className: 'card' },
    el(
      'div',
      { className: 'card-header' },
      el(
        'div',
        {},
        el('h2', { className: 'card-title', text: t('frais.map_title') }),
        el('p', {
          className: 'card-subtitle',
          text: t('frais.map_sub'),
        })
      ),
      monthSelect
    ),
    mapHost
  );
}

// --- Views ---
async function renderDashboardView(root) {
  document.getElementById('page-title').textContent = t('nav.dashboard');

  if (!state.status?.authenticated) {
    root.replaceChildren(
      renderSetupRequired(t('setup.connect_title'), t('setup.connect_desc'))
    );
    return;
  }
  if (!state.status?.spreadsheet_configured) {
    root.replaceChildren(
      renderSetupRequired(t('setup.sheet_title'), t('setup.sheet_desc'))
    );
    return;
  }

  root.replaceChildren(el('div', { className: 'card', text: t('dash.loading') }));

  try {
    const [data, targets] = await Promise.all([
      apiFetch('/api/dashboard'),
      apiFetch('/api/targets').catch(() => []),
    ]);
    const stack = el('div', { className: 'section-stack' });

    if (data.missing_worksheets.length > 0) {
      stack.appendChild(
        el(
          'div',
          { className: 'banner banner-warning', style: 'margin:0;' },
          el('span', {
            text: t('dash.missing_ws', {
              list: data.missing_worksheets.map(translateSheetTitle).join(', '),
            }),
          }),
          el('a', { href: '#explorer', className: 'btn btn-secondary', text: t('dash.map_ws') })
        )
      );
    }

    const stockItems = data.stock_items || [];
    const games = [...new Set(stockItems.map((s) => s.game).filter(Boolean))].sort(collator.compare);
    const stockTypes = [...new Set(stockItems.map((s) => s.stock_type).filter(Boolean))].sort(
      collator.compare
    );
    const stockSearch = el('input', {
      type: 'search',
      className: 'input search-input',
      placeholder: t('dash.search_stock'),
    });
    const gameSelect = el(
      'select',
      { className: 'select', 'aria-label': t('dash.all_games') },
      el('option', { value: '', text: t('dash.all_games') }),
      ...games.map((g) => el('option', { value: g, text: g }))
    );
    const typeSelect = el(
      'select',
      { className: 'select', 'aria-label': t('dash.all_types') },
      el('option', { value: '', text: t('dash.all_types') }),
      ...stockTypes.map((st) => el('option', { value: st, text: translateDomainLabel(st) }))
    );

    // 1. PORTFOLIO (Full-width interactive graph + components)
    stack.appendChild(
      renderPortfolioInteractiveCard(data, (selectedGame) => {
        gameSelect.value = gameSelect.value === selectedGame ? '' : selectedGame;
        gameSelect.dispatchEvent(new Event('change'));
        stockSearch.scrollIntoView({ behavior: 'smooth', block: 'center' });
      })
    );

    // 2. Bank Balance, Interactive Due Contributions (Red/Green dots + Add Contribution), Upcoming
    const participants = data.participant_statuses || [];
    const aVerserCard = el(
      'div',
      { className: `cash-card tone-${data.a_verser?.tone || 'warning'}` },
      el(
        'div',
        { style: 'display:flex; align-items:center; justify-content:space-between; gap:8px;' },
        el('span', { className: 'kpi-label', text: t('dash.due_label') }),
        state.status?.write_enabled
          ? el('button', {
              type: 'button',
              className: 'btn btn-primary btn-xs',
              text: t('dash.add_contribution'),
              onClick: () =>
                openVersementModal(participants, data.active_period, () => {
                  renderDashboardView(root);
                }),
            })
          : el('a', {
              href: '#settings',
              className: 'btn btn-secondary btn-xs',
              text: t('dash.reconnect_to_pay'),
            })
      ),
      el('span', { className: 'cash-card-value', text: data.a_verser?.formatted_value || '—' }),
      el('span', { className: 'card-subtitle', text: translateDomainLabel(data.a_verser?.subtitle || '') }),
      participants.length > 0
        ? el(
            'div',
            { className: 'participant-status-list' },
            ...participants.map((p) =>
              el(
                'div',
                { className: 'participant-status-row' },
                el(
                  'span',
                  { className: 'participant-status-left' },
                  el('span', {
                    className: `pay-dot ${p.is_paid ? 'pay-dot-paid' : 'pay-dot-unpaid'}`,
                    title: p.is_paid ? t('dash.paid_title') : t('dash.unpaid_title'),
                  }),
                  p.name
                ),
                el('span', {
                  className: p.is_paid ? 'val-positive' : 'val-negative',
                  text: p.is_paid ? t('common.done') : p.due_formatted,
                })
              )
            )
          )
        : null
    );

    const renderSimpleCashCard = (c, overrideLabel) =>
      el(
        'div',
        { className: `cash-card tone-${c.tone}` },
        el('span', { className: 'kpi-label', text: overrideLabel || translateDomainLabel(c.label) }),
        el('span', { className: 'cash-card-value', text: c.formatted_value }),
        el('span', { className: 'card-subtitle', text: translateDomainLabel(c.subtitle) }),
        c.details?.length
          ? el(
              'div',
              { className: 'cash-details-list' },
              ...c.details.map((d) => el('span', { className: 'cash-detail-chip', text: d }))
            )
          : null
      );

    stack.appendChild(
      el(
        'section',
        { className: 'cash-trio-grid' },
        data.bank_balance ? renderSimpleCashCard(data.bank_balance, t('dash.bank_label')) : null,
        aVerserCard,
        data.a_venir ? renderSimpleCashCard(data.a_venir, t('dash.upcoming_label')) : null
      )
    );

    // 3. "What's next"
    stack.appendChild(
      el(
        'section',
        { className: 'card' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            {},
            el('h2', { className: 'card-title', text: t('dash.whats_next') }),
            el('p', {
              className: 'card-subtitle',
              text: t('dash.whats_next_sub'),
            })
          )
        ),
        data.whats_next?.length
          ? el(
              'ul',
              { className: 'dash-list' },
              ...data.whats_next.map((item) => {
                const pillClass =
                  item.tone === 'warning'
                    ? 'pill-missing'
                    : item.tone === 'positive'
                      ? 'pill-found'
                      : 'pill-mapped';
                return el(
                  'li',
                  { className: 'dash-list-item' },
                  el(
                    'div',
                    { className: 'dash-list-main' },
                    el('span', { className: `pill ${pillClass}`, text: translateDomainLabel(item.badge) }),
                    el(
                      'div',
                      { className: 'dash-list-text' },
                      el('span', { className: 'dash-list-title', text: translateDomainLabel(item.title) }),
                      el('span', { className: 'dash-list-sub', text: translateDomainLabel(item.detail) })
                    )
                  ),
                  el(
                    'div',
                    { className: 'dash-list-right' },
                    item.amount
                      ? el('span', { className: 'dash-list-amount', text: item.amount })
                      : null,
                    el('a', { href: item.route, className: 'btn btn-secondary btn-xs', text: t('common.view') })
                  )
                );
              })
            )
          : el('p', { className: 'card-subtitle', text: t('dash.all_caught_up') })
      )
    );

    // 4. "Next Target" (editable chase cards / items / lots)
    stack.appendChild(
      el(
        'section',
        { className: 'card' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            {},
            el('h2', { className: 'card-title', text: t('dash.next_target') }),
            el('p', {
              className: 'card-subtitle',
              text: t('dash.next_target_sub'),
            })
          ),
          el('button', {
            type: 'button',
            className: 'btn btn-primary btn-xs',
            text: t('dash.add_target'),
            onClick: () =>
              openNextTargetModal(null, () => {
                renderDashboardView(root);
              }),
          })
        ),
        targets.length === 0
          ? el('p', {
              className: 'card-subtitle',
              text: t('dash.no_targets'),
            })
          : el(
              'ul',
              { className: 'dash-list' },
              ...targets.map((tgt) => {
                const prioClass =
                  tgt.priority === 'High'
                    ? 'pill-high'
                    : tgt.priority === 'Low'
                      ? 'pill-low'
                      : 'pill-medium';
                const linkBtn = tgt.link_url ? formatUrlLinkButton(tgt.link_url) : null;
                const isDone = tgt.status === 'acquired';

                return el(
                  'li',
                  { className: 'dash-list-item' },
                  el(
                    'div',
                    { className: 'dash-list-main' },
                    el('span', { className: `pill ${prioClass}`, text: t(`prio.${tgt.priority}`) }),
                    el(
                      'div',
                      { className: 'dash-list-text' },
                      el('span', {
                        className: `dash-list-title${isDone ? ' target-acquired' : ''}`,
                        text: tgt.title,
                      }),
                      el('span', {
                        className: 'dash-list-sub',
                        text:
                          [tgt.game, translateDomainLabel(tgt.target_type), tgt.notes]
                            .filter(Boolean)
                            .join(' · ') || t('dash.target_default_sub'),
                      })
                    )
                  ),
                  el(
                    'div',
                    { className: 'dash-list-right' },
                    linkBtn,
                    tgt.target_price_eur != null
                      ? el('span', { className: 'dash-list-amount', text: tgt.target_price_formatted })
                      : null,
                    el('button', {
                      type: 'button',
                      className: 'btn btn-secondary btn-xs',
                      text: isDone ? t('dash.reopen') : t('dash.got_it'),
                      onClick: async () => {
                        await apiFetch(`/api/targets/${tgt.id}`, {
                          method: 'PUT',
                          body: {
                            title: tgt.title,
                            game: tgt.game,
                            target_type: tgt.target_type,
                            target_price_eur: tgt.target_price_eur,
                            priority: tgt.priority,
                            link_url: tgt.link_url,
                            notes: tgt.notes,
                            status: isDone ? 'hunting' : 'acquired',
                          },
                        });
                        renderDashboardView(root);
                      },
                    }),
                    el('button', {
                      type: 'button',
                      className: 'btn btn-secondary btn-xs',
                      text: t('common.edit'),
                      onClick: () =>
                        openNextTargetModal(tgt, () => {
                          renderDashboardView(root);
                        }),
                    }),
                    el('button', {
                      type: 'button',
                      className: 'btn btn-danger btn-xs',
                      text: '✕',
                      'aria-label': `Delete ${tgt.title}`,
                      onClick: async () => {
                        await apiFetch(`/api/targets/${tgt.id}`, { method: 'DELETE' });
                        renderDashboardView(root);
                      },
                    })
                  )
                );
              })
            )
      )
    );

    // 5. "Stock" in a list format
    const stockCountEl = el('span', {
      className: 'row-count',
      text: t('common.items_count', { count: stockItems.length }),
    });
    const stockListEl = el('ul', { className: 'dash-list' });

    const stockRowEls = stockItems.map((item) => {
      const linkBtn = item.cardmarket_url ? formatUrlLinkButton(item.cardmarket_url) : null;
      const metaPills = [
        item.game && el('span', { className: 'pill pill-mapped', text: item.game }),
        item.stock_type && el('span', { className: 'cash-detail-chip', text: translateDomainLabel(item.stock_type) }),
        item.language && el('span', { className: 'cash-detail-chip', text: item.language }),
        item.lot && el('span', { className: 'cash-detail-chip mono', text: item.lot }),
        item.is_manual_price && el('span', { className: 'pill pill-found', text: t('dash.manual_badge') }),
      ].filter(Boolean);

      const mktTrendClass =
        item.price_trend === 'higher'
          ? 'val-positive'
          : item.price_trend === 'lower'
            ? 'val-negative'
            : '';

      const mktPriceNode =
        item.unit_market_eur != null && item.tcgcsv_unit_formatted && !item.is_manual_price
          ? el('div', {
              className: `dash-list-amount price-hover ${mktTrendClass}`,
              tabindex: '0',
              title: `TCGCSV: ${item.tcgcsv_unit_formatted}/u`,
              dataset: { tooltip: `TCGCSV: ${item.tcgcsv_unit_formatted}/u` },
              text: `${item.unit_market_formatted}/u`,
            })
          : el('div', {
              className: `dash-list-amount ${mktTrendClass}`,
              text: item.unit_market_eur != null ? `${item.unit_market_formatted}/u` : '—',
            });

      const li = el(
        'li',
        { className: 'dash-list-item' },
        el(
          'div',
          { className: 'dash-list-main' },
          item.image_url
            ? el('img', {
                src: item.image_url,
                alt: item.name,
                className: 'product-thumb',
                loading: 'lazy',
              })
            : null,
          el(
            'div',
            { className: 'dash-list-text' },
            el('span', { className: 'dash-list-title', text: item.name }),
            item.edition
              ? el('span', { className: 'dash-list-sub', text: item.edition })
              : null,
            metaPills.length ? el('div', { className: 'stock-meta-pills' }, ...metaPills) : null
          )
        ),
        el(
          'div',
          { className: 'dash-list-right stock-price-cols' },
          linkBtn,
          el(
            'div',
            { className: 'stock-price-box' },
            el('div', { className: 'stock-price-kicker', text: t('dash.buying_price') }),
            el('div', {
              className: 'dash-list-amount',
              text: item.unit_price || item.total_cost || '—',
            }),
            el('div', {
              className: 'dash-list-sub',
              text: `${t('common.qty')} ${item.quantity} · ${item.total_cost || '—'}`,
            })
          ),
          el(
            'div',
            { className: 'stock-price-box' },
            el('div', {
              className: 'stock-price-kicker',
              text: item.is_manual_price ? t('dash.market_manual') : t('dash.market_auto'),
            }),
            mktPriceNode,
            el('div', {
              className: `dash-list-sub ${mktTrendClass}`,
              text:
                item.total_market_eur != null
                  ? `${t('common.total')}: ${item.total_market_formatted}`
                  : t('dash.not_priced'),
            })
          ),
          el('button', {
            type: 'button',
            className: 'btn btn-secondary btn-xs',
            text: t('dash.edit_eur'),
            title: t('dash.edit_eur_title'),
            onClick: () =>
              openMarketPriceOverrideModal(item, () => {
                renderDashboardView(root);
              }),
          })
        )
      );
      stockListEl.appendChild(li);
      return { li, item };
    });

    function filterStockList() {
      const q = stockSearch.value.trim().toLowerCase();
      const g = gameSelect.value;
      const st = typeSelect.value;
      let visible = 0;
      for (const { li, item } of stockRowEls) {
        const matchQ =
          !q ||
          item.name.toLowerCase().includes(q) ||
          item.edition.toLowerCase().includes(q) ||
          item.lot.toLowerCase().includes(q) ||
          item.game.toLowerCase().includes(q);
        const matchG = !g || item.game === g;
        const matchT = !st || item.stock_type === st;
        const show = matchQ && matchG && matchT;
        li.hidden = !show;
        if (show) visible++;
      }
      stockCountEl.textContent =
        visible === stockItems.length
          ? t('common.items_count', { count: stockItems.length })
          : t('common.items_showing', { visible, total: stockItems.length });
    }

    stockSearch.addEventListener('input', filterStockList);
    gameSelect.addEventListener('change', filterStockList);
    typeSelect.addEventListener('change', filterStockList);

    stack.appendChild(
      el(
        'section',
        { className: 'card' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            {},
            el('h2', {
              className: 'card-title',
              text: data.stock_total_formatted
                ? `${t('dash.stock_title')} (${data.stock_total_formatted})`
                : t('dash.stock_title'),
            }),
            el('p', {
              className: 'card-subtitle',
              text: t('dash.stock_sub'),
            })
          ),
          el(
            'div',
            { className: 'button-row' },
            el('a', { href: '#market', className: 'btn btn-secondary btn-xs', text: t('dash.live_valuation') }),
            el('a', { href: '#sheet/stock', className: 'btn btn-primary btn-xs', text: t('dash.open_stock_sheet') })
          )
        ),
        stockItems.length > 0
          ? el(
              'div',
              {},
              el(
                'div',
                { className: 'table-toolbar' },
                el('div', { className: 'toolbar-controls' }, stockSearch, gameSelect, typeSelect),
                stockCountEl
              ),
              el('div', { className: 'stock-list-scroll' }, stockListEl)
            )
          : el('p', { className: 'card-subtitle', text: t('dash.no_stock_items') })
      )
    );

    root.replaceChildren(stack);
  } catch (err) {
    root.replaceChildren(renderSetupRequired(t('setup.dashboard_error'), err.message));
  }
}

async function renderWorksheetView(root, sheetKey) {
  const decoded = decodeURIComponent(sheetKey);
  const displayTitle = translateSheetTitle(decoded);
  document.getElementById('page-title').textContent = displayTitle;

  if (!state.status?.authenticated || !state.status?.spreadsheet_configured) {
    root.replaceChildren(
      renderSetupRequired(t('setup.not_connected_title'), t('setup.not_connected_desc'))
    );
    return;
  }

  root.replaceChildren(el('div', { className: 'card', text: t('ws.loading', { title: displayTitle }) }));

  try {
    const data = await apiFetch(`/api/worksheets/${encodeURIComponent(decoded)}`);
    const localizedTitle = translateSheetTitle(decoded) || data.resolved_title;
    document.getElementById('page-title').textContent = localizedTitle;

    const stack = el('div', { className: 'section-stack' });

    // Simplified, clean Réglages view (hides the 50-row "Mois disponibles" list behind an optional toggle)
    if (decoded === 'reglages') {
      const participantRows = [];
      const paramItems = [];
      for (const row of data.rows) {
        const c0 = (row[0]?.formatted || '').trim();
        const c1 = (row[1]?.formatted || '').trim();
        const c2 = (row[2]?.formatted || '').trim();
        const c3 = (row[3]?.formatted || '').trim();
        const c4 = (row[4]?.formatted || '').trim();
        if (!c0) continue;
        // Participant rows have Mensualité in col 1 and Cumul in col 3
        if (c1.includes('€') && c3.includes('€')) {
          participantRows.push([c0, c1, c2, c3, c4]);
        } else if (
          c1 &&
          !c0.startsWith('1.') &&
          !c0.startsWith('2.') &&
          !c0.startsWith('3.') &&
          !c0.startsWith('4.') &&
          !c0.startsWith('5.') &&
          !c0.startsWith('6.') &&
          !c0.startsWith('7.') &&
          !c0.startsWith('8.') &&
          !c0.startsWith('9.') &&
          !c0.startsWith('10.') &&
          !c0.startsWith('11.') &&
          !c1.includes('#NAME')
        ) {
          paramItems.push({ label: c0, value: c1, note: c4 || c3 || '' });
        }
      }

      if (participantRows.length > 0) {
        stack.appendChild(
          el(
            'section',
            { className: 'card' },
            el(
              'div',
              { className: 'card-header' },
              el(
                'div',
                {},
                el('h2', { className: 'card-title', text: t('ws.reglages_participants') }),
                el('p', {
                  className: 'card-subtitle',
                  text: t('ws.reglages_participants_sub'),
                })
              )
            ),
            el(
              'div',
              { className: 'table-wrapper', tabindex: '0', role: 'region', 'aria-label': t('ws.reglages_participants') },
              el(
                'table',
                { className: 'data-table' },
                el(
                  'thead',
                  {},
                  el(
                    'tr',
                    {},
                    el('th', { scope: 'col', text: t('ws.reglages_col_participant') }),
                    el('th', { scope: 'col', text: t('ws.reglages_col_monthly') }),
                    el('th', { scope: 'col', text: t('ws.reglages_col_carryover') }),
                    el('th', { scope: 'col', text: t('ws.reglages_col_cumul') }),
                    el('th', { scope: 'col', text: t('ws.reglages_col_note') })
                  )
                ),
                el(
                  'tbody',
                  {},
                  ...participantRows.map((r) =>
                    el(
                      'tr',
                      {},
                      el('td', { dataset: { label: t('ws.reglages_col_participant') } }, el('strong', { text: r[0] })),
                      el('td', { className: 'num-cell', dataset: { label: t('ws.reglages_col_monthly') }, text: r[1] }),
                      el('td', { className: 'num-cell', dataset: { label: t('ws.reglages_col_carryover') }, text: r[2] || '—' }),
                      el('td', { className: 'num-cell', dataset: { label: t('ws.reglages_col_cumul') }, text: r[3] }),
                      el('td', { dataset: { label: t('ws.reglages_col_note') }, text: r[4] || '—' })
                    )
                  )
                )
              )
            )
          )
        );
      }

      if (paramItems.length > 0) {
        stack.appendChild(
          el(
            'section',
            { className: 'card' },
            el(
              'div',
              { className: 'card-header' },
              el(
                'div',
                {},
                el('h2', { className: 'card-title', text: t('ws.reglages_params') }),
                el('p', { className: 'card-subtitle', text: t('ws.reglages_params_sub') })
              )
            ),
            el(
              'div',
              { className: 'kv-grid' },
              ...paramItems.slice(0, 16).map((p) =>
                el(
                  'div',
                  { className: 'kv-item' },
                  el('span', { className: 'kv-label', text: p.label }),
                  el('span', { className: 'kv-val', text: p.value })
                )
              )
            )
          )
        );
      }

      stack.appendChild(
        el(
          'details',
          { className: 'card raw-details' },
          el('summary', { text: t('ws.reglages_raw', { count: data.total_rows }) }),
          el(
            'div',
            { style: 'margin-top:12px;' },
            renderDataTableCard({
              title: localizedTitle,
              subtitle: t('sync.last_synced', { time: formatTimestamp(data.synced_at) }),
              columns: data.columns,
              rows: data.rows,
              editable: false,
              sheetKey: decoded,
            })
          )
        )
      );

      root.replaceChildren(stack);
      return;
    }

    // For Bilan summary sheet, display key-value cards prominently
    if (data.key_values.length > 0 && decoded === 'bilan') {
      stack.appendChild(
        el(
          'section',
          { className: 'card' },
          el(
            'div',
            { className: 'card-header' },
            el(
              'div',
              {},
              el('h2', { className: 'card-title', text: t('ws.bilan_kv', { title: localizedTitle }) }),
              el('p', {
                className: 'card-subtitle',
                text: t('ws.bilan_kv_sub'),
              })
            )
          ),
          el(
            'div',
            { className: 'kv-grid' },
            ...data.key_values.map((kv) =>
              el(
                'div',
                { className: 'kv-item' },
                el('span', { className: 'kv-label', text: kv.label }),
                el('span', { className: 'kv-val', text: kv.value.formatted || '—' })
              )
            )
          )
        )
      );
    }

    if (decoded === 'frais') {
      // Feature 1: Replace the generic bar graph with the interactive radial Concept Word Map
      stack.appendChild(renderFraisWordMapCard(data.columns, data.rows, null));
    } else if (data.charts.length > 0) {
      stack.appendChild(
        el('div', { className: 'charts-grid' }, ...data.charts.map(renderChartCard))
      );
    }

    // On Rendement, automatically enrich Column 1 card links with visuals & live EUR prices (-20%)
    if (decoded === 'rendement') {
      try {
        const rendMarket = await apiFetch('/api/market/rendement');
        if (rendMarket.rows.length > 0) {
          const pnlTone =
            rendMarket.unrealized_pnl_eur > 0
              ? 'positive'
              : rendMarket.unrealized_pnl_eur < 0
                ? 'negative'
                : 'neutral';

          stack.appendChild(
            el(
              'div',
              { className: 'kpi-grid' },
              el(
                'div',
                { className: 'kpi-card tone-accent' },
                el('span', { className: 'kpi-label', text: 'Rendement Live Value (-20%)' }),
                el('span', { className: 'kpi-value', text: rendMarket.total_market_value_formatted }),
                el('span', {
                  className: 'kpi-source',
                  text: `${rendMarket.matched_links} / ${rendMarket.total_links} linked cards matched`,
                })
              ),
              el(
                'div',
                { className: 'kpi-card tone-neutral' },
                el('span', { className: 'kpi-label', text: 'Matched Cost Basis' }),
                el('span', { className: 'kpi-value', text: rendMarket.matched_cost_basis_formatted }),
                el('span', { className: 'kpi-source', text: 'From Rendement (Prix total)' })
              ),
              el(
                'div',
                { className: `kpi-card tone-${pnlTone}` },
                el('span', { className: 'kpi-label', text: 'Live Est. P&L (-20%)' }),
                el('span', { className: 'kpi-value', text: rendMarket.unrealized_pnl_formatted }),
                el('span', { className: 'kpi-source', text: 'Hover prices to see raw TCGCSV EUR' })
              )
            )
          );

          const rendTbody = el('tbody');
          for (const item of rendMarket.rows) {
            const mp = item.matched_product;
            const trendClass =
              item.price_trend === 'higher'
                ? 'num-cell val-positive'
                : item.price_trend === 'lower'
                  ? 'num-cell val-negative'
                  : 'num-cell';

            const linkBtn = formatUrlLinkButton(item.source_url) || item.platform_label;
            const matchCell = mp
              ? el(
                  'div',
                  { className: 'product-cell' },
                  mp.image_url
                    ? el('img', {
                        src: mp.image_url,
                        alt: mp.name,
                        className: 'product-thumb',
                        loading: 'lazy',
                      })
                    : null,
                  el(
                    'div',
                    { className: 'product-info' },
                    el('span', { className: 'product-title', text: mp.name }),
                    el('span', {
                      className: 'product-sub',
                      text: `${mp.game_name} · ${mp.group_name}`,
                    })
                  )
                )
              : el('span', { className: 'pill pill-missing', text: 'Unmatched (Sync catalog)' });

            const unitNode =
              item.unit_market_eur != null && item.unit_tcgcsv_eur != null
                ? el('span', {
                    className: 'price-hover',
                    tabindex: '0',
                    title: `TCGCSV: ${item.unit_tcgcsv_formatted}`,
                    dataset: { tooltip: `TCGCSV: ${item.unit_tcgcsv_formatted}` },
                    text: item.unit_market_formatted,
                  })
                : item.unit_market_formatted;

            const totalNode =
              item.total_market_eur != null && item.total_tcgcsv_eur != null
                ? el('span', {
                    className: 'price-hover',
                    tabindex: '0',
                    title: `TCGCSV: ${item.total_tcgcsv_formatted}`,
                    dataset: { tooltip: `TCGCSV: ${item.total_tcgcsv_formatted}` },
                    text: item.total_market_formatted,
                  })
                : item.total_market_formatted;

            rendTbody.appendChild(
              el(
                'tr',
                {},
                el('td', { dataset: { label: 'Link' } }, linkBtn),
                el('td', { dataset: { label: 'Item' } }, el('strong', { text: item.item_name })),
                el('td', { className: 'num-cell', dataset: { label: 'Qty' }, text: String(item.quantity) }),
                el('td', { className: 'num-cell', dataset: { label: 'Cost Total' }, text: item.total_cost_formatted }),
                el('td', { dataset: { label: 'Card Visual & Match' } }, matchCell),
                el('td', { className: trendClass, dataset: { label: 'Live Unit (-20%)' } }, unitNode),
                el('td', { className: trendClass, dataset: { label: 'Live Total (-20%)' } }, totalNode),
                el('td', {
                  className: trendClass,
                  dataset: { label: 'Est. P&L (€)' },
                  text: item.unrealized_pnl_formatted,
                }),
                el(
                  'td',
                  { dataset: { label: 'Match' } },
                  el('button', {
                    type: 'button',
                    className: 'btn btn-secondary btn-xs',
                    text: mp ? 'Change' : 'Match',
                    onClick: () =>
                      openProductMatcherModal(item, () => {
                        renderWorksheetView(root, sheetKey);
                      }),
                  })
                )
              )
            );
          }

          stack.appendChild(
            el(
              'section',
              { className: 'card' },
              el(
                'div',
                { className: 'card-header' },
                el(
                  'div',
                  {},
                  el('h2', {
                    className: 'card-title',
                    text: 'Live Card Visuals & Market Valuation (from Column 1 Links)',
                  }),
                  el('p', {
                    className: 'card-subtitle',
                    text: 'Hover any card visual to enlarge it. Hover any price to see raw TCGCSV EUR. Sync all games in Market Prices to populate visuals.',
                  })
                ),
                el('a', { href: '#market', className: 'btn btn-secondary', text: 'Sync Market Catalog' })
              ),
              el(
                'div',
                { className: 'table-wrapper', tabindex: '0', role: 'region', 'aria-label': 'Rendement live card valuation' },
                el(
                  'table',
                  { className: 'data-table' },
                  el(
                    'thead',
                    {},
                    el(
                      'tr',
                      {},
                      el('th', { scope: 'col', text: 'Link' }),
                      el('th', { scope: 'col', text: 'Item' }),
                      el('th', { scope: 'col', text: 'Qty' }),
                      el('th', { scope: 'col', text: 'Cost Total' }),
                      el('th', { scope: 'col', text: 'Card Visual & Match' }),
                      el('th', { scope: 'col', text: 'Live Unit (-20%)' }),
                      el('th', { scope: 'col', text: 'Live Total (-20%)' }),
                      el('th', { scope: 'col', text: 'Est. P&L (€)' }),
                      el('th', { scope: 'col', text: 'Match' })
                    )
                  ),
                  rendTbody
                )
              )
            )
          );
        }
      } catch {
        // Non-fatal: still render full Rendement sheet below
      }
    }

    stack.appendChild(
      renderDataTableCard({
        title: localizedTitle,
        subtitle: t('ws.subtitle_rows', {
          count: data.total_rows,
          time: formatTimestamp(data.synced_at),
        }),
        columns: data.columns,
        rows: data.rows,
        editable: data.editable,
        sheetKey: decoded,
        sheetRowNumbers: data.sheet_row_numbers || [],
        formulaColumns: data.formula_columns || [],
        onMutated: async () => {
          await refreshStatus();
          await renderWorksheetView(root, sheetKey);
        },
      })
    );

    root.replaceChildren(stack);
  } catch (err) {
    root.replaceChildren(
      el(
        'div',
        { className: 'card empty-state' },
        el('h2', { text: t('setup.ws_unavailable', { title: displayTitle }) }),
        el('p', { text: err.message }),
        el('a', {
          href: '#explorer',
          className: 'btn btn-primary',
          text: t('setup.inspect_map'),
        })
      )
    );
  }
}

async function renderExplorerView(root) {
  document.getElementById('page-title').textContent = t('nav.explorer');

  if (!state.status?.authenticated || !state.status?.spreadsheet_configured) {
    root.replaceChildren(
      renderSetupRequired(t('setup.explorer_title'), t('setup.explorer_desc'))
    );
    return;
  }

  root.replaceChildren(el('div', { className: 'card', text: t('explorer.loading') }));

  try {
    const overview = await apiFetch('/api/worksheets');
    state.overview = overview;
    const stack = el('div', { className: 'section-stack' });

    // 1. Configurable worksheet mapping card
    const mappingInputs = {};
    const mappingForm = el('div', {});
    const sheetTitles = overview.discovered.map((d) => d.title);

    for (const item of overview.expected) {
      const displayName = translateSheetTitle(item.key);
      const select = el(
        'select',
        { className: 'select', 'aria-label': displayName },
        el('option', { value: '', text: t('explorer.auto_detect', { name: item.expected_name }) }),
        ...sheetTitles.map((title) =>
          el('option', {
            value: title,
            text: title,
            selected: overview.worksheet_mapping[item.key] === title,
          })
        )
      );
      mappingInputs[item.key] = select;

      mappingForm.appendChild(
        el(
          'div',
          { className: 'mapping-row' },
          el('strong', { text: displayName }),
          el('span', { className: `pill pill-${item.status}`, text: item.status }),
          select
        )
      );
    }

    const saveMappingBtn = el('button', {
      type: 'button',
      className: 'btn btn-primary',
      text: t('explorer.save_mapping'),
      onClick: async () => {
        saveMappingBtn.disabled = true;
        try {
          const worksheet_mapping = {};
          for (const [k, sel] of Object.entries(mappingInputs)) {
            if (sel.value) worksheet_mapping[k] = sel.value;
          }
          await apiFetch('/api/config/mapping', {
            method: 'POST',
            body: { worksheet_mapping },
          });
          await refreshSidebarOverview();
          setBanner('success', t('explorer.mapping_saved'));
          await renderExplorerView(root);
        } catch (err) {
          setBanner('error', t('explorer.mapping_err', { error: err.message }));
        } finally {
          saveMappingBtn.disabled = false;
        }
      },
    });

    stack.appendChild(
      el(
        'section',
        { className: 'card' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            {},
            el('h2', { className: 'card-title', text: t('explorer.map_title') }),
            el('p', {
              className: 'card-subtitle',
              text: t('explorer.map_sub'),
            })
          ),
          saveMappingBtn
        ),
        mappingForm
      )
    );

    // 2. Discovered worksheets preview cards
    for (const ws of overview.discovered) {
      const sampleTable =
        ws.sample_rows.length > 0
          ? el(
              'div',
              { className: 'table-wrapper', style: 'max-block-size:260px;' },
              el(
                'table',
                { className: 'data-table' },
                el(
                  'thead',
                  {},
                  el(
                    'tr',
                    {},
                    ...ws.headers.map((h) => el('th', { scope: 'col', text: h }))
                  )
                ),
                el(
                  'tbody',
                  {},
                  ...ws.sample_rows.map((r) =>
                    el(
                      'tr',
                      {},
                      ...r.map((cellText, idx) =>
                        el('td', {
                          text: cellText || '—',
                          dataset: { label: ws.headers[idx] || `Col ${idx + 1}` },
                        })
                      )
                    )
                  )
                )
              )
            )
          : el('p', { className: 'card-subtitle', text: t('explorer.no_rows') });

      stack.appendChild(
        el(
          'section',
          { className: 'card' },
          el(
            'div',
            { className: 'card-header' },
            el(
              'div',
              {},
              el('h3', { className: 'card-title', text: ws.title }),
              el('p', {
                className: 'card-subtitle',
                text: t('explorer.grid_meta', {
                  rows: ws.row_count,
                  cols: ws.column_count,
                  nonEmpty: ws.non_empty_rows,
                  headers: ws.headers.length,
                }),
              })
            ),
            el('a', {
              href: `#sheet/${encodeURIComponent(ws.title)}`,
              className: 'btn btn-secondary',
              text: t('explorer.open_full'),
            })
          ),
          sampleTable
        )
      );
    }

    root.replaceChildren(stack);
  } catch (err) {
    root.replaceChildren(renderSetupRequired(t('setup.discovery_error'), err.message));
  }
}

async function renderSettingsView(root) {
  document.getElementById('page-title').textContent = t('nav.settings');
  await refreshStatus();
  const s = state.status;

  // Handle OAuth redirect feedback query params in hash
  const hashQuery = window.location.hash.split('?')[1];
  if (hashQuery) {
    const params = new URLSearchParams(hashQuery);
    if (params.get('connected') === '1') {
      setBanner('success', t('settings.connected_ok'));
    } else if (params.get('auth_error')) {
      setBanner('error', t('settings.auth_err', { error: params.get('auth_error') }));
    }
    history.replaceState(null, '', '#settings');
  }

  const stack = el('div', { className: 'section-stack' });

  // 0. Language & Appearance Card (English default + French option)
  const currentLang = getLang();
  const langSelect = el(
    'select',
    { id: 'language-select', className: 'select', 'aria-label': t('settings.lang_label') },
    el('option', { value: 'en', text: t('settings.lang_en'), selected: currentLang === 'en' }),
    el('option', { value: 'fr', text: t('settings.lang_fr'), selected: currentLang === 'fr' })
  );
  langSelect.addEventListener('change', async () => {
    setLang(langSelect.value);
    renderTopbarStatus();
    await refreshSidebarOverview();
    setBanner('success', t('settings.lang_saved'));
    await renderSettingsView(root);
  });

  stack.appendChild(
    el(
      'section',
      { className: 'card' },
      el(
        'div',
        { className: 'card-header' },
        el(
          'div',
          {},
          el('h2', { className: 'card-title', text: t('settings.lang_title') }),
          el('p', { className: 'card-subtitle', text: t('settings.lang_sub') })
        )
      ),
      el(
        'div',
        { className: 'field', style: 'max-width:340px;' },
        el('label', { for: 'language-select', text: t('settings.lang_label') }),
        langSelect
      )
    )
  );

  // 1. Google Account & OAuth Credentials Card
  const isDesktopApp = Boolean(window.__TAURI_INTERNALS__ || window.__TAURI__);

  const connectBtn = isDesktopApp
    ? el('button', {
        type: 'button',
        className: 'btn btn-primary',
        disabled: !s?.oauth_configured,
        text: s?.authenticated ? t('settings.reconnect_google') : t('settings.connect_google'),
        onClick: async () => {
          try {
            await apiFetch('/api/auth/google/open-browser', { method: 'POST' });
            setBanner('info', t('settings.browser_opened'));
            const waitTimer = setInterval(async () => {
              await refreshStatus();
              if (state.status?.authenticated && state.status?.write_enabled) {
                clearInterval(waitTimer);
                setBanner('success', t('settings.connected_ok'));
                if (state.currentRoute === 'settings') await renderSettingsView(root);
              }
            }, 2000);
            setTimeout(() => clearInterval(waitTimer), 120_000);
          } catch (err) {
            setBanner('error', err.message);
          }
        },
      })
    : el('a', {
        href: '/api/auth/google/start',
        className: 'btn btn-primary',
        text: s?.authenticated ? t('settings.reconnect_google') : t('settings.connect_google'),
      });

  const clientIdInput = el('input', {
    id: 'oauth-client-id',
    type: 'text',
    className: 'input',
    placeholder: 'xxxxxxxxxxxx.apps.googleusercontent.com',
  });
  const clientSecretInput = el('input', {
    id: 'oauth-client-secret',
    type: 'password',
    className: 'input',
    placeholder: 'GOCSPX-…',
  });
  const saveOauthBtn = el('button', {
    type: 'submit',
    className: 'btn btn-secondary',
    text: t('settings.save_keychain'),
  });

  const oauthCredsForm = el(
    'details',
    { open: !s?.oauth_configured, style: 'margin-top:16px;' },
    el('summary', {
      style: 'cursor:pointer; font-size:13px; font-weight:600; color:var(--text-muted); margin-bottom:10px;',
      text: s?.oauth_configured ? t('settings.oauth_update') : t('settings.oauth_step1'),
    }),
    el(
      'form',
      {
        className: 'form-grid',
        onSubmit: async (e) => {
          e.preventDefault();
          saveOauthBtn.disabled = true;
          try {
            await apiFetch('/api/config/oauth', {
              method: 'POST',
              body: {
                client_id: clientIdInput.value.trim(),
                client_secret: clientSecretInput.value.trim(),
              },
            });
            clientIdInput.value = '';
            clientSecretInput.value = '';
            await refreshStatus();
            setBanner('success', t('settings.oauth_saved'));
            await renderSettingsView(root);
          } catch (err) {
            setBanner('error', err.message);
          } finally {
            saveOauthBtn.disabled = false;
          }
        },
      },
      el(
        'div',
        { className: 'field' },
        el('label', { for: 'oauth-client-id', text: t('settings.client_id') }),
        clientIdInput
      ),
      el(
        'div',
        { className: 'field' },
        el('label', { for: 'oauth-client-secret', text: t('settings.client_secret') }),
        clientSecretInput,
        el('span', {
          className: 'field-hint',
          text: t('settings.keychain_hint'),
        })
      ),
      el('div', { className: 'button-row' }, saveOauthBtn)
    )
  );

  const googleCard = el(
    'section',
    { className: 'card' },
    el(
      'div',
      { className: 'card-header' },
      el(
        'div',
        {},
        el('h2', { className: 'card-title', text: t('settings.google_title') }),
        el('p', {
          className: 'card-subtitle',
          text: t('settings.google_sub'),
        })
      ),
      el('span', {
        className: `pill ${s?.authenticated ? 'pill-found' : 'pill-missing'}`,
        text: s?.authenticated ? t('settings.connected') : t('settings.not_connected'),
      })
    ),
    !s?.oauth_configured
      ? el(
          'div',
          { className: 'banner banner-warning', style: 'margin:0 0 14px 0;' },
          el('span', { text: t('settings.oauth_missing_warn') })
        )
      : null,
    el(
      'div',
      { className: 'kv-grid', style: 'margin-bottom:16px;' },
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: t('settings.connected_account') }),
        el('span', { className: 'kv-val', text: s?.account_email || t('common.none') })
      ),
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: t('settings.permission_scope') }),
        el('span', {
          className: 'kv-val mono',
          text: s?.write_enabled ? `spreadsheets (${t('mode.safe_write')})` : 'spreadsheets.readonly',
        })
      )
    ),
    el(
      'div',
      { className: 'button-row' },
      connectBtn,
      s?.authenticated
        ? el('button', {
            type: 'button',
            className: 'btn btn-danger',
            text: t('settings.disconnect'),
            onClick: async () => {
              await apiFetch('/api/auth/google/disconnect', { method: 'POST' });
              state.overview = null;
              await refreshStatus();
              setBanner('info', t('settings.disconnected_msg'));
              await renderSettingsView(root);
            },
          })
        : null
    ),
    oauthCredsForm
  );
  stack.appendChild(googleCard);

  // 2. Spreadsheet URL & Sync Configuration Card
  const urlInput = el('input', {
    id: 'spreadsheet-input',
    type: 'text',
    className: 'input',
    value: s?.spreadsheet_url || s?.spreadsheet_id || '',
    placeholder: 'https://docs.google.com/spreadsheets/d/YOUR_SPREADSHEET_ID/edit',
  });

  const intervalSelect = el(
    'select',
    { id: 'refresh-interval-select', className: 'select' },
    ...[15, 30, 60, 120, 300, 600].map((sec) =>
      el('option', {
        value: String(sec),
        text:
          sec < 60
            ? t('settings.every_secs', { n: sec })
            : sec === 60
              ? t('settings.every_min')
              : t('settings.every_mins', { n: sec / 60 }),
        selected: (s?.refresh_interval_secs || 60) === sec,
      })
    )
  );

  const testResultBox = el('div', { style: 'margin-top:10px;' });

  const saveBtn = el('button', {
    type: 'submit',
    className: 'btn btn-primary',
    text: t('settings.save_conn'),
  });

  const testBtn = el('button', {
    type: 'button',
    className: 'btn btn-secondary',
    text: t('settings.test_conn'),
    onClick: async () => {
      testBtn.disabled = true;
      testResultBox.replaceChildren(el('span', { className: 'field-hint', text: t('settings.testing') }));
      try {
        const res = await apiFetch('/api/config/test', {
          method: 'POST',
          body: { spreadsheet_input: urlInput.value.trim() || null },
        });
        testResultBox.replaceChildren(
          el(
            'div',
            { className: 'banner banner-success', style: 'margin:0;' },
            el('span', {
              text: t('settings.test_ok', {
                title: res.spreadsheet_title,
                count: res.worksheet_count,
                names: res.worksheet_names.join(', '),
              }),
            })
          )
        );
      } catch (err) {
        testResultBox.replaceChildren(
          el(
            'div',
            { className: 'banner banner-error', style: 'margin:0;' },
            el('span', { text: err.message })
          )
        );
      } finally {
        testBtn.disabled = false;
      }
    },
  });

  const form = el(
    'form',
    {
      className: 'form-grid',
      onSubmit: async (e) => {
        e.preventDefault();
        saveBtn.disabled = true;
        try {
          await apiFetch('/api/config/spreadsheet', {
            method: 'POST',
            body: {
              spreadsheet_input: urlInput.value.trim(),
              refresh_interval_secs: Number(intervalSelect.value),
            },
          });
          await refreshStatus();
          await refreshSidebarOverview();
          setBanner('success', t('settings.conn_saved'));
          await renderSettingsView(root);
        } catch (err) {
          setBanner('error', err.message);
        } finally {
          saveBtn.disabled = false;
        }
      },
    },
    el(
      'div',
      { className: 'field' },
      el('label', { for: 'spreadsheet-input', text: t('settings.url_label') }),
      urlInput,
      el('span', {
        className: 'field-hint',
        text: t('settings.url_hint'),
      })
    ),
    el(
      'div',
      { className: 'field' },
      el('label', { for: 'refresh-interval-select', text: t('settings.interval_label') }),
      intervalSelect
    ),
    el('div', { className: 'button-row' }, saveBtn, testBtn),
    testResultBox
  );

  const sheetCard = el(
    'section',
    { className: 'card' },
    el(
      'div',
      { className: 'card-header' },
      el(
        'div',
        {},
        el('h2', { className: 'card-title', text: t('settings.sheet_title') }),
        el('p', {
          className: 'card-subtitle',
          text: t('settings.sheet_sub'),
        })
      )
    ),
    el(
      'div',
      { className: 'kv-grid', style: 'margin-bottom:18px;' },
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: t('settings.sheet_name') }),
        el('span', { className: 'kv-val', text: s?.spreadsheet_title || t('settings.sheet_not_loaded') })
      ),
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: t('settings.sheet_id') }),
        el('span', { className: 'kv-val mono', text: s?.spreadsheet_id || t('common.none') })
      ),
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: t('settings.last_sync') }),
        el('span', { className: 'kv-val', text: formatTimestamp(s?.sync?.last_synced_at) })
      )
    ),
    form
  );
  stack.appendChild(sheetCard);

  // 3. Desktop Auto-Updater Card (shown when running in Tauri desktop app)
  if (window.__TAURI__?.core?.invoke) {
    const updateMsg = el('span', {
      className: 'field-hint',
      text: t('settings.updates_hint'),
    });
    const checkBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary',
      text: t('settings.check_updates'),
      onClick: async () => {
        checkBtn.disabled = true;
        updateMsg.textContent = t('settings.checking_updates');
        try {
          const res = await window.__TAURI__.core.invoke('check_for_update');
          if (res.available) {
            updateMsg.textContent = t('settings.update_avail', {
              version: res.version,
              current: res.current_version,
            });
            showUpdateAvailableBanner(res);
          } else {
            updateMsg.textContent = t('settings.up_to_date', { current: res.current_version });
          }
        } catch (err) {
          updateMsg.textContent = String(err);
        } finally {
          checkBtn.disabled = false;
        }
      },
    });

    stack.appendChild(
      el(
        'section',
        { className: 'card' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            {},
            el('h2', { className: 'card-title', text: t('settings.updates_title') }),
            el('p', {
              className: 'card-subtitle',
              text: t('settings.updates_sub'),
            })
          ),
          checkBtn
        ),
        updateMsg
      )
    );
  }

  root.replaceChildren(stack);
}

// --- Router ---
async function renderCurrentRoute() {
  highlightActiveNav();
  const root = document.getElementById('view-root');
  const rawHash = (window.location.hash || '#dashboard').slice(1);
  const routePath = rawHash.split('?')[0] || 'dashboard';
  state.currentRoute = routePath;

  if (routePath === 'dashboard') {
    await renderDashboardView(root);
  } else if (routePath === 'analyse') {
    await renderAnalyseView(root);
  } else if (routePath === 'market') {
    await renderMarketView(root);
  } else if (routePath === 'settings') {
    await renderSettingsView(root);
  } else if (routePath === 'explorer') {
    await renderExplorerView(root);
  } else if (routePath.startsWith('sheet/')) {
    await renderWorksheetView(root, routePath.slice('sheet/'.length));
  } else {
    await renderDashboardView(root);
  }
}

// --- Analyse View (Portfolio Allocation, Market Performance & Trends) ---
function renderBreakdownCard(title, subtitle, buckets) {
  return el(
    'section',
    { className: 'card' },
    el(
      'div',
      { className: 'card-header' },
      el(
        'div',
        {},
        el('h3', { className: 'card-title', text: title }),
        el('p', { className: 'card-subtitle', text: subtitle })
      )
    ),
    buckets.length === 0
      ? el('p', { className: 'card-subtitle', text: t('analyse.no_stock_data') })
      : el(
          'ul',
          { className: 'dash-list' },
          ...buckets.map((b) => {
            const pnlTone =
              b.pnl_eur > 0.01 ? 'val-positive' : b.pnl_eur < -0.01 ? 'val-negative' : '';
            const roiText =
              b.roi_pct != null ? ` (${b.roi_pct >= 0 ? '+' : ''}${b.roi_pct.toFixed(1)}%)` : '';
            return el(
              'li',
              { className: 'dash-list-item' },
              el(
                'div',
                { className: 'dash-list-text', style: 'flex:1; min-width:180px;' },
                el('span', { className: 'dash-list-title', text: translateDomainLabel(b.label) }),
                el('span', {
                  className: 'dash-list-sub',
                  text: t('analyse.bucket_meta', {
                    lots: b.item_count,
                    units: b.total_quantity,
                    share: b.share_pct.toFixed(1),
                  }),
                }),
                el(
                  'div',
                  { className: 'share-bar-track' },
                  el('div', {
                    className: 'share-bar-fill',
                    style: `width:${Math.min(100, Math.max(2, b.share_pct)).toFixed(1)}%;`,
                  })
                )
              ),
              el(
                'div',
                { className: 'dash-list-right' },
                el(
                  'div',
                  { style: 'text-align:right;' },
                  el('div', { className: 'dash-list-amount', text: b.cost_formatted }),
                  b.market_eur != null
                    ? el('div', {
                        className: `dash-list-sub ${pnlTone}`,
                        text: `Mkt: ${b.market_formatted} · ${b.pnl_formatted}${roiText}`,
                      })
                    : el('div', { className: 'dash-list-sub', text: t('analyse.cost_basis') })
                )
              )
            );
          })
        )
  );
}

function renderTrendAssetsCard(title, subtitle, items, mode) {
  return el(
    'section',
    { className: 'card' },
    el(
      'div',
      { className: 'card-header' },
      el(
        'div',
        {},
        el('h3', { className: 'card-title', text: title }),
        el('p', { className: 'card-subtitle', text: subtitle })
      )
    ),
    items.length === 0
      ? el('p', {
          className: 'card-subtitle',
          text:
            mode === 'concentration'
              ? t('analyse.no_positions')
              : t('analyse.sync_for_trends'),
        })
      : el(
          'ul',
          { className: 'dash-list' },
          ...items.map((item) => {
            const pnlClass =
              item.pnl_eur > 0.01 ? 'val-positive' : item.pnl_eur < -0.01 ? 'val-negative' : '';
            const roiStr =
              item.roi_pct != null
                ? `${item.roi_pct >= 0 ? '+' : ''}${item.roi_pct.toFixed(1)}%`
                : '';
            const linkBtn = item.cardmarket_url ? formatUrlLinkButton(item.cardmarket_url) : null;
            return el(
              'li',
              { className: 'dash-list-item' },
              el(
                'div',
                { className: 'dash-list-main' },
                item.image_url
                  ? el('img', {
                      src: item.image_url,
                      alt: item.name,
                      className: 'product-thumb',
                      loading: 'lazy',
                    })
                  : null,
                el(
                  'div',
                  { className: 'dash-list-text' },
                  el('span', { className: 'dash-list-title', text: item.name }),
                  el('span', {
                    className: 'dash-list-sub',
                    text: `${item.game} · ${translateDomainLabel(item.stock_type)} · ${item.language} · ${t('common.qty')} ${item.quantity}`,
                  })
                )
              ),
              el(
                'div',
                { className: 'dash-list-right' },
                linkBtn,
                mode === 'concentration'
                  ? el(
                      'div',
                      { style: 'text-align:right;' },
                      el('div', { className: 'dash-list-amount', text: item.cost_formatted }),
                      el('div', {
                        className: 'dash-list-sub',
                        text: t('analyse.of_stock', { share: item.share_pct.toFixed(1) }),
                      })
                    )
                  : el(
                      'div',
                      { style: 'text-align:right;' },
                      el('div', {
                        className: `dash-list-amount ${pnlClass}`,
                        text: `${item.pnl_formatted} (${roiStr})`,
                      }),
                      item.market_eur != null && item.tcgcsv_eur != null
                        ? el('div', {
                            className: 'dash-list-sub price-hover',
                            tabindex: '0',
                            title: `TCGCSV: ${item.tcgcsv_formatted}`,
                            dataset: { tooltip: `TCGCSV: ${item.tcgcsv_formatted}` },
                            text: `Mkt: ${item.market_formatted} vs ${item.cost_formatted}`,
                          })
                        : el('div', {
                            className: 'dash-list-sub',
                            text: `${t('common.cost')}: ${item.cost_formatted}`,
                          })
                    )
              )
            );
          })
        )
  );
}

async function renderAnalyseView(root) {
  document.getElementById('page-title').textContent = t('nav.analyse');

  if (!state.status?.authenticated || !state.status?.spreadsheet_configured) {
    root.replaceChildren(
      renderSetupRequired(t('setup.analyse_title'), t('setup.analyse_desc'))
    );
    return;
  }

  root.replaceChildren(el('div', { className: 'card', text: t('analyse.loading') }));

  try {
    const a = await apiFetch('/api/analyse');
    const stack = el('div', { className: 'section-stack' });

    const pnlTone =
      a.unrealized_pnl_eur > 0.01
        ? 'positive'
        : a.unrealized_pnl_eur < -0.01
          ? 'negative'
          : 'neutral';
    const roiDisplay =
      a.unrealized_roi_pct != null
        ? `${a.unrealized_roi_pct >= 0 ? '+' : ''}${a.unrealized_roi_pct.toFixed(1)}% ROI`
        : t('analyse.sync_for_roi');

    // 1. Top Analysis KPIs
    stack.appendChild(
      el(
        'div',
        { className: 'kpi-grid' },
        el(
          'div',
          { className: 'kpi-card tone-neutral' },
          el('span', { className: 'kpi-label', text: t('analyse.total_invested') }),
          el('span', { className: 'kpi-value', text: a.total_stock_cost_formatted }),
          el('span', { className: 'kpi-source', text: t('analyse.positions', { count: a.total_items }) })
        ),
        el(
          'div',
          { className: 'kpi-card tone-accent' },
          el('span', { className: 'kpi-label', text: t('analyse.live_market') }),
          el('span', {
            className: 'kpi-value',
            text: a.matched_items > 0 ? a.total_market_formatted : '—',
          }),
          el('span', {
            className: 'kpi-source',
            text: t('analyse.priced_online', { matched: a.matched_items, total: a.total_items }),
          })
        ),
        el(
          'div',
          { className: `kpi-card tone-${pnlTone}` },
          el('span', { className: 'kpi-label', text: t('analyse.unrealized_pnl') }),
          el('span', {
            className: 'kpi-value',
            text: a.matched_items > 0 ? a.unrealized_pnl_formatted : '—',
          }),
          el('span', { className: 'kpi-source', text: roiDisplay })
        ),
        el(
          'div',
          { className: 'kpi-card tone-neutral' },
          el('span', { className: 'kpi-label', text: t('analyse.diversification') }),
          el('span', { className: 'kpi-value', text: t('analyse.games_count', { count: a.by_game.length }) }),
          el('span', {
            className: 'kpi-source',
            text: t('analyse.types_langs', { types: a.by_type.length, langs: a.by_language.length }),
          })
        )
      )
    );

    // 2. Charts Grid
    if (a.charts?.length > 0) {
      stack.appendChild(el('div', { className: 'charts-grid' }, ...a.charts.map(renderChartCard)));
    }

    // 3. Portfolio Breakdowns (Game, Sealed vs Singles, Language)
    stack.appendChild(
      el(
        'div',
        { className: 'analyse-two-col' },
        renderBreakdownCard(t('analyse.by_game'), t('analyse.by_game_sub'), a.by_game),
        renderBreakdownCard(
          t('analyse.by_type_lang'),
          t('analyse.by_type_lang_sub'),
          [...a.by_type, ...a.by_language]
        )
      )
    );

    // 4. Market Trends (Top Gainers & Underperformers)
    stack.appendChild(
      el(
        'div',
        { className: 'analyse-two-col' },
        renderTrendAssetsCard(t('analyse.top_gainers'), t('analyse.top_gainers_sub'), a.top_gainers, 'trend'),
        renderTrendAssetsCard(t('analyse.underperformers'), t('analyse.underperformers_sub'), a.top_losers, 'trend')
      )
    );

    // 5. Concentration Risk (Largest Positions)
    stack.appendChild(
      renderTrendAssetsCard(
        t('analyse.concentrations'),
        t('analyse.concentrations_sub'),
        a.top_concentrations,
        'concentration'
      )
    );

    root.replaceChildren(stack);
  } catch (err) {
    root.replaceChildren(renderSetupRequired(t('setup.analyse_error'), err.message));
  }
}

// --- Market Prices & Historique 2026 Live Valuation ---
const MARKET_GAMES = [
  { id: '', label: 'All 6 Games' },
  { id: '68', label: 'One Piece' },
  { id: '71', label: 'Lorcana' },
  { id: '80', label: 'DBZ Fusion World' },
  { id: '89', label: 'Riftbound' },
  { id: '3', label: 'Pokemon' },
  { id: '79', label: 'Star Wars Unlimited' },
];

let marketSyncPoller = null;

function stopMarketPoller() {
  if (marketSyncPoller) {
    clearInterval(marketSyncPoller);
    marketSyncPoller = null;
  }
}

function openProductMatcherModal(row, onSaved) {
  const existing = document.getElementById('matcher-dialog');
  if (existing) existing.remove();

  const searchInput = el('input', {
    type: 'search',
    className: 'input search-input',
    value: row.item_name,
    placeholder: t('market.matcher_ph'),
  });

  const gameSelect = el(
    'select',
    { className: 'select' },
    ...MARKET_GAMES.map((g) =>
      el('option', { value: g.id, text: g.id === '' ? t('market.all_6_games') : g.label })
    )
  );

  const resultsBox = el('div', { style: 'margin-top:14px;' });

  async function runSearch() {
    const q = searchInput.value.trim();
    if (q.length < 2) {
      resultsBox.replaceChildren(
        el('p', { className: 'card-subtitle', text: t('market.type_2_chars') })
      );
      return;
    }
    resultsBox.replaceChildren(el('p', { className: 'card-subtitle', text: t('market.searching_cat') }));
    try {
      const params = new URLSearchParams({ q, limit: '20' });
      if (gameSelect.value) params.set('category_id', gameSelect.value);
      const items = await apiFetch(`/api/market/search?${params.toString()}`);
      if (items.length === 0) {
        resultsBox.replaceChildren(
          el('p', {
            className: 'card-subtitle',
            text: t('market.no_matches_hint'),
          })
        );
        return;
      }
      const list = el('div', { className: 'section-stack' });
      for (const p of items) {
        list.appendChild(
          el(
            'div',
            { className: 'search-result-card' },
            p.image_url
              ? el('img', { src: p.image_url, alt: p.name, className: 'product-thumb', loading: 'lazy' })
              : null,
            el(
              'div',
              { className: 'product-info', style: 'flex:1;' },
              el('span', { className: 'product-title', text: p.name }),
              el('span', {
                className: 'product-sub',
                text: `${p.game_name} · ${p.group_name} · ${p.sub_type}`,
              })
            ),
            el(
              'div',
              { className: 'search-result-price' },
              p.market_price_eur_formatted
                ? el('div', {
                    className: 'price-eur price-hover',
                    tabindex: '0',
                    title: p.tcgcsv_price_eur_formatted
                      ? `TCGCSV: ${p.tcgcsv_price_eur_formatted}`
                      : undefined,
                    dataset: {
                      tooltip: p.tcgcsv_price_eur_formatted
                        ? `TCGCSV: ${p.tcgcsv_price_eur_formatted}`
                        : '',
                    },
                    text: p.market_price_eur_formatted,
                  })
                : el('div', { className: 'price-eur', text: 'N/A' }),
              el('div', { className: 'price-usd', text: t('market.cm_adj') })
            ),
            el('button', {
              type: 'button',
              className: 'btn btn-primary',
              text: t('common.select'),
              onClick: async () => {
                await apiFetch('/api/market/link', {
                  method: 'POST',
                  body: {
                    item_key: row.item_key,
                    item_label: row.item_name,
                    product_id: p.product_id,
                  },
                });
                dialog.close();
                onSaved();
              },
            })
          )
        );
      }
      resultsBox.replaceChildren(list);
    } catch (err) {
      resultsBox.replaceChildren(el('p', { className: 'card-subtitle', text: err.message }));
    }
  }

  const searchBtn = el('button', {
    type: 'button',
    className: 'btn btn-primary',
    text: t('common.search'),
    onClick: runSearch,
  });

  const unlinkBtn =
    row.match_type === 'linked'
      ? el('button', {
          type: 'button',
          className: 'btn btn-danger',
          text: t('market.clear_link'),
          onClick: async () => {
            await apiFetch('/api/market/link', {
              method: 'POST',
              body: { item_key: row.item_key, item_label: row.item_name, product_id: null },
            });
            dialog.close();
            onSaved();
          },
        })
      : null;

  searchInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      runSearch();
    }
  });
  gameSelect.addEventListener('change', runSearch);

  const dialog = el(
    'dialog',
    { id: 'matcher-dialog', className: 'matcher-dialog' },
    el(
      'div',
      { className: 'dialog-header' },
      el(
        'div',
        {},
        el('h3', { className: 'card-title', text: t('market.matcher_title') }),
        el('p', { className: 'card-subtitle', text: t('market.matcher_sub', { name: row.item_name }) })
      ),
      el('button', {
        type: 'button',
        className: 'icon-btn',
        'aria-label': t('common.close'),
        text: '✕',
        onClick: () => dialog.close(),
      })
    ),
    el(
      'div',
      { className: 'dialog-body' },
      el('div', { className: 'toolbar-controls' }, searchInput, gameSelect, searchBtn, unlinkBtn),
      resultsBox
    )
  );

  dialog.addEventListener('click', (e) => {
    if (e.target === dialog) dialog.close();
  });

  document.body.appendChild(dialog);
  dialog.showModal();
  runSearch();
}

async function renderMarketView(root) {
  stopMarketPoller();
  document.getElementById('page-title').textContent = t('market.title');
  root.replaceChildren(el('div', { className: 'card', text: t('market.loading') }));

  try {
    const marketStatus = await apiFetch('/api/market/status');
    const stack = el('div', { className: 'section-stack' });

    // 1. Catalog Sync & FX Status Card
    const exportMatchesBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary',
      text: t('market.export'),
      title: t('market.export_title'),
      onClick: async () => {
        try {
          const bundle = await apiFetch('/api/market/links/export');
          const blob = new Blob([JSON.stringify(bundle, null, 2)], { type: 'application/json' });
          const url = URL.createObjectURL(blob);
          const a = el('a', { href: url, download: 'archon-card-matches.json' });
          document.body.appendChild(a);
          a.click();
          a.remove();
          URL.revokeObjectURL(url);
          setBanner('success', t('market.export_ok', { count: bundle.links.length }));
        } catch (err) {
          setBanner('error', t('market.export_err', { error: err.message }));
        }
      },
    });

    const importFileInput = el('input', {
      type: 'file',
      accept: 'application/json,.json',
      hidden: true,
    });
    importFileInput.addEventListener('change', async () => {
      const file = importFileInput.files?.[0];
      if (!file) return;
      try {
        const text = await file.text();
        const bundle = JSON.parse(text);
        const res = await apiFetch('/api/market/links/import', {
          method: 'POST',
          body: bundle,
        });
        setBanner('success', t('market.import_ok', { count: res.imported, file: file.name }));
        await renderMarketView(root);
      } catch (err) {
        setBanner('error', t('market.import_err', { error: err.message }));
      } finally {
        importFileInput.value = '';
      }
    });

    const importMatchesBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary',
      text: t('market.import'),
      title: t('market.import_title'),
      onClick: () => importFileInput.click(),
    });

    const syncBtn = el('button', {
      type: 'button',
      className: 'btn btn-primary',
      disabled: marketStatus.is_syncing,
      text: marketStatus.is_syncing ? t('market.syncing') : t('market.sync_all'),
      onClick: async () => {
        syncBtn.disabled = true;
        await apiFetch('/api/market/sync', { method: 'POST', body: {} });
        await renderMarketView(root);
      },
    });

    const gameGrid = el(
      'div',
      { className: 'game-pills-grid' },
      ...marketStatus.games.map((g) =>
        el(
          'div',
          { className: 'game-stat-card' },
          el('span', { className: 'game-stat-name', text: g.game_name }),
          el('span', {
            className: 'game-stat-meta',
            text: t('market.cards_sealed', { count: g.product_count.toLocaleString(getDateLocale()) }),
          }),
          el('span', {
            className: 'game-stat-meta',
            text: g.synced_at
              ? t('market.updated_at', { time: formatTimestamp(g.synced_at) })
              : t('sync.not_yet'),
          })
        )
      )
    );

    stack.appendChild(
      el(
        'section',
        { className: 'card' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            {},
            el('h2', { className: 'card-title', text: t('market.catalog_title') }),
            el('p', {
              className: 'card-subtitle',
              text: t('market.catalog_sub', {
                rate: marketStatus.usd_to_eur.toFixed(4),
                source: marketStatus.fx_source,
              }),
            })
          ),
          el('div', { className: 'button-row' }, exportMatchesBtn, importMatchesBtn, importFileInput, syncBtn)
        ),
        marketStatus.progress_message
          ? el(
              'div',
              { className: 'banner banner-info', style: 'margin:0 0 14px 0;' },
              el('span', { text: marketStatus.progress_message })
            )
          : null,
        marketStatus.last_error
          ? el(
              'div',
              { className: 'banner banner-error', style: 'margin:0 0 14px 0;' },
              el('span', { text: t('market.last_err', { error: marketStatus.last_error }) })
            )
          : null,
        gameGrid
      )
    );

    // Poll while catalog sync is running
    if (marketStatus.is_syncing) {
      marketSyncPoller = setInterval(async () => {
        if (state.currentRoute !== 'market') {
          stopMarketPoller();
          return;
        }
        await renderMarketView(root);
      }, 2500);
    }

    // 2. Quick Online Price Lookup Card
    const quickInput = el('input', {
      type: 'search',
      className: 'input search-input',
      placeholder: t('market.quick_ph'),
    });
    const quickGame = el(
      'select',
      { className: 'select' },
      ...MARKET_GAMES.map((g) =>
        el('option', { value: g.id, text: g.id === '' ? t('market.all_6_games') : g.label })
      )
    );
    const quickResults = el('div');

    async function doQuickSearch() {
      const q = quickInput.value.trim();
      if (q.length < 2) {
        quickResults.replaceChildren();
        return;
      }
      quickResults.replaceChildren(el('p', { className: 'card-subtitle', text: t('market.searching') }));
      try {
        const params = new URLSearchParams({ q, limit: '12' });
        if (quickGame.value) params.set('category_id', quickGame.value);
        const items = await apiFetch(`/api/market/search?${params.toString()}`);
        if (items.length === 0) {
          quickResults.replaceChildren(
            el('p', { className: 'card-subtitle', text: t('market.no_matches') })
          );
          return;
        }
        quickResults.replaceChildren(
          el(
            'div',
            { className: 'search-results-grid' },
            ...items.map((p) =>
              el(
                'div',
                { className: 'search-result-card' },
                p.image_url
                  ? el('img', { src: p.image_url, alt: p.name, className: 'product-thumb', loading: 'lazy' })
                  : null,
                el(
                  'div',
                  { className: 'product-info', style: 'flex:1;' },
                  p.product_url
                    ? el('a', {
                        href: p.product_url,
                        target: '_blank',
                        rel: 'noopener noreferrer',
                        className: 'product-title',
                        text: p.name,
                      })
                    : el('span', { className: 'product-title', text: p.name }),
                  el('span', {
                    className: 'product-sub',
                    text: `${p.game_name} · ${p.group_name} (${p.sub_type})`,
                  })
                ),
                el(
                  'div',
                  { className: 'search-result-price' },
                  p.market_price_eur_formatted
                    ? el('div', {
                        className: 'price-eur price-hover',
                        tabindex: '0',
                        title: p.tcgcsv_price_eur_formatted
                          ? `TCGCSV: ${p.tcgcsv_price_eur_formatted}`
                          : undefined,
                        dataset: {
                          tooltip: p.tcgcsv_price_eur_formatted
                            ? `TCGCSV: ${p.tcgcsv_price_eur_formatted}`
                            : '',
                        },
                        text: p.market_price_eur_formatted,
                      })
                    : el('div', { className: 'price-eur', text: 'N/A' }),
                  el('div', { className: 'price-usd', text: t('market.est_eu') })
                )
              )
            )
          )
        );
      } catch (err) {
        quickResults.replaceChildren(el('p', { className: 'card-subtitle', text: err.message }));
      }
    }

    quickInput.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') {
        e.preventDefault();
        doQuickSearch();
      }
    });

    stack.appendChild(
      el(
        'section',
        { className: 'card' },
        el(
          'div',
          { className: 'card-header' },
          el(
            'div',
            {},
            el('h2', { className: 'card-title', text: t('market.quick_title') }),
            el('p', {
              className: 'card-subtitle',
              text: t('market.quick_sub'),
            })
          )
        ),
        el(
          'div',
          { className: 'toolbar-controls' },
          quickInput,
          quickGame,
          el('button', {
            type: 'button',
            className: 'btn btn-secondary',
            text: t('market.check_price'),
            onClick: doQuickSearch,
          })
        ),
        quickResults
      )
    );

    // 3. Stock Valuation
    if (state.status?.authenticated && state.status?.spreadsheet_configured) {
      try {
        const val = await apiFetch('/api/market/valuation');
        const sheetDisplay = translateSheetTitle(val.source_sheet);

        const pnlTone =
          val.unrealized_pnl_eur > 0
            ? 'positive'
            : val.unrealized_pnl_eur < 0
              ? 'negative'
              : 'neutral';

        stack.appendChild(
          el(
            'div',
            { className: 'kpi-grid' },
            el(
              'div',
              { className: 'kpi-card tone-accent' },
              el('span', { className: 'kpi-label', text: t('market.kpi_val') }),
              el('span', { className: 'kpi-value', text: val.total_market_value_formatted }),
              el('span', {
                className: 'kpi-source',
                text: t('market.kpi_matched', {
                  matched: val.matched_in_stock_rows,
                  total: val.in_stock_rows,
                }),
              })
            ),
            el(
              'div',
              { className: 'kpi-card tone-neutral' },
              el('span', { className: 'kpi-label', text: t('market.kpi_cost') }),
              el('span', { className: 'kpi-value', text: val.matched_cost_basis_formatted }),
              el('span', { className: 'kpi-source', text: t('market.kpi_cost_src', { sheet: sheetDisplay }) })
            ),
            el(
              'div',
              { className: `kpi-card tone-${pnlTone}` },
              el('span', { className: 'kpi-label', text: t('market.kpi_pnl') }),
              el('span', { className: 'kpi-value', text: val.unrealized_pnl_formatted }),
              el('span', { className: 'kpi-source', text: t('market.kpi_pnl_src') })
            )
          )
        );

        const inStockCheckbox = el('input', { type: 'checkbox', checked: true });
        const filterInput = el('input', {
          type: 'search',
          className: 'input search-input',
          placeholder: t('market.filter_ph'),
        });
        const countSpan = el('span', { className: 'row-count' });
        const tbody = el('tbody');

        const trEntries = val.rows.map((row) => {
          const mp = row.matched_product;
          const matchCell = mp
            ? el(
                'div',
                { className: 'product-cell' },
                mp.image_url
                  ? el('img', { src: mp.image_url, alt: mp.name, className: 'product-thumb', loading: 'lazy' })
                  : null,
                el(
                  'div',
                  { className: 'product-info' },
                  el('span', { className: 'product-title', text: mp.name }),
                  el('span', {
                    className: 'product-sub',
                    text: `${mp.game_name} · ${mp.group_name}`,
                  }),
                  el('span', {
                    className: `pill ${row.match_type === 'linked' ? 'pill-found' : 'pill-mapped'}`,
                    style: 'align-self:flex-start; margin-top:2px;',
                    text:
                      row.match_type === 'linked'
                        ? t('market.linked')
                        : t('market.auto_pct', { pct: row.match_confidence }),
                  })
                )
              )
            : el('span', { className: 'pill pill-missing', text: t('market.unmatched') });

          const trendClass =
            row.price_trend === 'higher'
              ? 'num-cell val-positive'
              : row.price_trend === 'lower'
                ? 'num-cell val-negative'
                : 'num-cell';

          const unitPriceNode =
            row.unit_market_eur != null && row.unit_tcgcsv_eur != null
              ? el('span', {
                  className: 'price-hover',
                  tabindex: '0',
                  title: `TCGCSV: ${row.unit_tcgcsv_formatted}`,
                  dataset: { tooltip: `TCGCSV: ${row.unit_tcgcsv_formatted}` },
                  text: row.unit_market_formatted,
                })
              : row.unit_market_formatted;

          const totalPriceNode =
            row.total_market_eur != null && row.total_tcgcsv_eur != null
              ? el('span', {
                  className: 'price-hover',
                  tabindex: '0',
                  title: `TCGCSV: ${row.total_tcgcsv_formatted}`,
                  dataset: { tooltip: `TCGCSV: ${row.total_tcgcsv_formatted}` },
                  text: row.total_market_formatted,
                })
              : row.total_market_formatted;

          const tr = el(
            'tr',
            {},
            el(
              'td',
              { dataset: { label: t('market.col_item') } },
              el('strong', { text: row.item_name }),
              row.is_sold
                ? el('div', {
                    className: 'product-sub',
                    text: row.status_note ? `${t('market.sold')} · ${row.status_note}` : t('market.sold'),
                  })
                : null
            ),
            el('td', { className: 'num-cell', dataset: { label: t('common.qty') }, text: String(row.quantity) }),
            el('td', { className: 'num-cell', dataset: { label: t('common.cost') }, text: row.cost_formatted }),
            el('td', { dataset: { label: t('market.col_match') } }, matchCell),
            el(
              'td',
              {
                className: trendClass,
                dataset: { label: t('market.col_unit_mkt') },
              },
              unitPriceNode
            ),
            el(
              'td',
              {
                className: trendClass,
                dataset: { label: t('market.col_total_mkt') },
              },
              totalPriceNode
            ),
            el('td', {
              className: trendClass,
              dataset: { label: t('market.col_pnl') },
              text: row.unrealized_pnl_formatted,
            }),
            el(
              'td',
              { dataset: { label: t('market.col_action') } },
              el('button', {
                type: 'button',
                className: 'btn btn-secondary',
                text: mp ? t('common.change') : t('common.match'),
                onClick: () =>
                  openProductMatcherModal(row, () => {
                    renderMarketView(root);
                  }),
              })
            )
          );
          tbody.appendChild(tr);
          return { tr, row };
        });

        function applyValuationFilter() {
          const onlyInStock = inStockCheckbox.checked;
          const q = filterInput.value.trim().toLowerCase();
          let visible = 0;
          for (const { tr, row } of trEntries) {
            const stockOk = !onlyInStock || !row.is_sold;
            const searchOk =
              !q ||
              row.item_name.toLowerCase().includes(q) ||
              (row.matched_product?.name || '').toLowerCase().includes(q);
            const show = stockOk && searchOk;
            tr.hidden = !show;
            if (show) visible++;
          }
          countSpan.textContent = t('common.rows_showing', { visible, total: val.rows.length });
        }

        inStockCheckbox.addEventListener('change', applyValuationFilter);
        filterInput.addEventListener('input', applyValuationFilter);
        applyValuationFilter();

        stack.appendChild(
          el(
            'section',
            { className: 'card' },
            el(
              'div',
              { className: 'card-header' },
              el(
                'div',
                {},
                el('h2', { className: 'card-title', text: t('market.val_title', { sheet: sheetDisplay }) }),
                el('p', {
                  className: 'card-subtitle',
                  text: t('market.val_sub'),
                })
              )
            ),
            el(
              'div',
              { className: 'table-toolbar' },
              el(
                'div',
                { className: 'toolbar-controls' },
                filterInput,
                el('label', { className: 'checkbox-label' }, inStockCheckbox, t('market.in_stock_only'))
              ),
              countSpan
            ),
            el(
              'div',
              { className: 'table-wrapper', tabindex: '0', role: 'region', 'aria-label': t('market.val_error_title') },
              el(
                'table',
                { className: 'data-table' },
                el(
                  'thead',
                  {},
                  el(
                    'tr',
                    {},
                    el('th', { scope: 'col', text: t('market.col_item') }),
                    el('th', { scope: 'col', text: t('common.qty') }),
                    el('th', { scope: 'col', text: t('common.cost') }),
                    el('th', { scope: 'col', text: t('market.col_match') }),
                    el('th', { scope: 'col', text: t('market.col_unit_mkt') }),
                    el('th', { scope: 'col', text: t('market.col_total_mkt') }),
                    el('th', { scope: 'col', text: t('market.col_pnl') }),
                    el('th', { scope: 'col', text: t('common.match') })
                  )
                ),
                tbody
              )
            )
          )
        );
      } catch (err) {
        stack.appendChild(
          el(
            'div',
            { className: 'card' },
            el('h2', { className: 'card-title', text: t('market.val_error_title') }),
            el('p', { className: 'card-subtitle', text: err.message })
          )
        );
      }
    }

    root.replaceChildren(stack);
  } catch (err) {
    root.replaceChildren(renderSetupRequired(t('setup.market_error'), err.message));
  }
}

// --- Bootstrap ---
function initBrandLogoFallback() {
  const img = document.getElementById('brand-logo');
  const fallback = document.getElementById('brand-fallback');
  if (!img || !fallback) return;
  const showFallback = () => {
    img.hidden = true;
    fallback.hidden = false;
  };
  img.addEventListener('error', showFallback);
  if (img.complete && img.naturalWidth === 0) {
    showFallback();
  }
}

// --- Card Image Hover Preview (fixed overlay so tables/modals never clip it) ---
function initCardImageZoom() {
  const supportsPopover = typeof HTMLElement.prototype.showPopover === 'function';
  const preview = el(
    'div',
    {
      id: 'card-zoom-preview',
      className: 'card-zoom-preview',
      'aria-hidden': 'true',
      popover: supportsPopover ? 'manual' : null,
      hidden: !supportsPopover,
    },
    el('img', { alt: '' }),
    el('div', { className: 'card-zoom-caption' })
  );
  document.body.appendChild(preview);

  const previewImg = preview.querySelector('img');
  const previewCaption = preview.querySelector('.card-zoom-caption');
  let activeThumb = null;

  function positionPreview(x, y) {
    const gap = 16;
    const pw = 248;
    const ph = preview.offsetHeight || 350;
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    let left = x + gap;
    if (left + pw > vw - 12) {
      left = Math.max(12, x - pw - gap);
    }
    let top = y - ph / 3;
    if (top + ph > vh - 12) {
      top = Math.max(12, vh - ph - 12);
    }
    if (top < 12) top = 12;

    preview.style.left = `${left}px`;
    preview.style.top = `${top}px`;
  }

  function showForThumb(thumb, clientX, clientY) {
    const src = thumb.getAttribute('src');
    if (!src) return;
    activeThumb = thumb;
    const hiRes = src.replace('_200w.jpg', '_400w.jpg');
    previewImg.onerror = () => {
      if (previewImg.src !== src) previewImg.src = src;
    };
    previewImg.src = hiRes;
    previewImg.alt = thumb.alt || '';
    previewCaption.textContent = thumb.alt || '';
    if (supportsPopover) {
      if (!preview.matches(':popover-open')) preview.showPopover();
    } else {
      preview.hidden = false;
    }
    positionPreview(clientX, clientY);
    requestAnimationFrame(() => preview.classList.add('visible'));
  }

  function hidePreview() {
    activeThumb = null;
    preview.classList.remove('visible');
    if (supportsPopover) {
      if (preview.matches(':popover-open')) preview.hidePopover();
    } else {
      preview.hidden = true;
    }
  }

  document.addEventListener('mouseover', (e) => {
    const thumb = e.target.closest?.('.product-thumb');
    if (thumb) {
      showForThumb(thumb, e.clientX, e.clientY);
    }
  });

  document.addEventListener('mousemove', (e) => {
    if (activeThumb) {
      positionPreview(e.clientX, e.clientY);
    }
  });

  document.addEventListener('mouseout', (e) => {
    if (activeThumb && e.target.closest?.('.product-thumb') === activeThumb) {
      hidePreview();
    }
  });

  document.addEventListener('scroll', hidePreview, true);
}

// --- Tauri Desktop Auto-Updater ---
function showUpdateAvailableBanner(info) {
  const installBtn = el('button', {
    type: 'button',
    className: 'btn btn-primary btn-xs',
    text: t('updater.btn', { version: info.version }),
    onClick: async () => {
      installBtn.disabled = true;
      installBtn.textContent = t('updater.downloading');
      try {
        await window.__TAURI__.core.invoke('install_update');
      } catch (err) {
        setBanner('error', t('updater.failed', { error: err }));
        installBtn.disabled = false;
        installBtn.textContent = t('updater.btn', { version: info.version });
      }
    },
  });
  setBanner('info', t('updater.banner', { version: info.version }), installBtn);
}

async function checkForDesktopUpdateSilently() {
  if (!window.__TAURI__?.core?.invoke) return;
  try {
    const res = await window.__TAURI__.core.invoke('check_for_update');
    if (res?.available) {
      showUpdateAvailableBanner(res);
    }
  } catch {
    // Silent on startup if offline or no release published yet
  }
}

async function init() {
  applyStaticTranslations();
  initBrandLogoFallback();
  initCardImageZoom();
  initTheme();
  initSidebarDrawer();
  document.getElementById('refresh-btn')?.addEventListener('click', triggerManualRefresh);
  window.addEventListener('hashchange', renderCurrentRoute);

  await refreshStatus();
  await refreshSidebarOverview();
  await renderCurrentRoute();

  // Silently check for desktop app updates 2 seconds after launch
  setTimeout(checkForDesktopUpdateSilently, 2000);

  // Periodically poll lightweight /api/status to reflect background auto-sync updates
  state.autoPollTimer = setInterval(async () => {
    const prevSync = state.status?.sync?.last_synced_at;
    await refreshStatus();
    if (
      state.status?.sync?.last_synced_at &&
      state.status.sync.last_synced_at !== prevSync &&
      state.currentRoute !== 'settings'
    ) {
      await refreshSidebarOverview();
      await renderCurrentRoute();
    }
  }, 15_000);
}

document.addEventListener('DOMContentLoaded', init);
