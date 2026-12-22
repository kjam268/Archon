'use strict';

const EXPECTED_TITLES = {
  bilan: 'Bilan',
  mensuel: 'Mensuel',
  achats: 'Achats',
  ventes: 'Ventes',
  frais: 'Frais',
  reglages: 'Réglages',
  historique_2026: 'Historique 2026',
  rendement: 'Rendement',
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
  if (!iso) return 'Not synced yet';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(undefined, {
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
    setBanner('error', `Unable to reach backend server: ${err.message}`);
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
    ? `${s.spreadsheet_title} · ${s.write_enabled ? 'Safe Write Mode' : 'Read-Only Mode'}`
    : 'Google Sheets Source of Truth';

  const modeIcon = document.getElementById('mode-icon');
  const modeText = document.getElementById('mode-text');
  if (modeIcon && modeText) {
    if (s.write_enabled) {
      modeIcon.textContent = '✏️';
      modeText.textContent = 'Safe Write Mode';
    } else if (s.authenticated) {
      modeIcon.textContent = '🔒';
      modeText.textContent = 'Read-Only (Reconnect)';
    } else {
      modeIcon.textContent = '🔒';
      modeText.textContent = 'Not Connected';
    }
  }

  lastSync.textContent = s.sync.last_synced_at
    ? `Last synced: ${formatTimestamp(s.sync.last_synced_at)}`
    : 'Not synced yet';
  autoSync.textContent = `Auto-refresh: ${s.refresh_interval_secs}s`;

  spinner.hidden = !s.sync.is_syncing;
  refreshBtn.disabled = s.sync.is_syncing || !s.authenticated || !s.spreadsheet_configured;

  if (!s.authenticated) {
    badge.className = 'status-badge status-disconnected';
    badgeText.textContent = 'Google Disconnected';
  } else if (!s.spreadsheet_configured) {
    badge.className = 'status-badge status-stale';
    badgeText.textContent = 'No Spreadsheet';
  } else if (s.sync.is_stale || s.sync.last_error) {
    badge.className = 'status-badge status-stale';
    badgeText.textContent = s.sync.has_cached_data ? 'Cached (Stale)' : 'Sync Error';
  } else if (s.sync.has_cached_data) {
    badge.className = 'status-badge status-connected';
    badgeText.textContent = 'Connected · Live';
  } else {
    badge.className = 'status-badge status-stale';
    badgeText.textContent = 'Ready to Sync';
  }

  // Surface stale/sync error banner if cached data is outdated
  if (s.sync.last_error && s.sync.has_cached_data) {
    setBanner(
      'warning',
      `Showing last successfully cached data. Latest refresh failed: ${s.sync.last_error}`
    );
  } else if (s.sync.is_stale && s.sync.has_cached_data) {
    setBanner(
      'warning',
      'Cached spreadsheet data may be outdated. Click Refresh to fetch the latest values from Google Sheets.'
    );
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
            ? `Missing worksheet: ${item.expected_name}`
            : `Linked to "${item.resolved_name}"`;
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
    setBanner('success', 'Synchronized latest values from Google Sheets (read-only).');
    setTimeout(() => {
      if (document.getElementById('global-banner')?.classList.contains('banner-success')) {
        setBanner(null);
      }
    }, 3500);
  } catch (err) {
    await refreshStatus();
    setBanner('error', `Refresh failed: ${err.message}`);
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
        el('h3', { className: 'card-title', text: series.title }),
        el('p', { className: 'card-subtitle', text: series.subtitle })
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
    if (nextLot) return { value: nextLot, hint: 'Auto-incremented' };
  }

  // Date / Date achat -> Today (DD/MM/YYYY)
  if (col.col_type === 'date' || norm === 'date' || norm.startsWith('date ')) {
    return { value: getTodayFormatted(), hint: 'Today' };
  }

  // Quantité -> default 1
  if (norm === 'quantite' || norm === 'qte' || norm === 'qty') {
    return { value: '1', hint: 'Default' };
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
        el('option', { value: '', text: `— Select ${col.name} —` }),
        ...dropdownOptions.map((opt) =>
          el('option', { value: opt, text: opt, selected: startVal === opt })
        ),
        el('option', {
          value: CUSTOM_SENTINEL,
          text: '+ Other (type custom value)…',
          selected: startVal !== '' && !inOptions,
        })
      );

      const customInput = el('input', {
        type: 'text',
        className: 'input field-custom-input',
        value: !inOptions ? startVal : '',
        placeholder: `Type new ${col.name}…`,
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
        placeholder: `Enter ${col.name}…`,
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
    text: mode === 'add' ? 'Add Row to Google Sheets' : 'Save Changes',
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
            setBanner('success', `Added new row to ${sheetTitle} and synced.`);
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
            setBanner('success', `Updated row #${sheetRow} in ${sheetTitle} and synced.`);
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
        text: 'Cancel',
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
          text: mode === 'add' ? `Add Row — ${sheetTitle}` : `Edit Row #${sheetRow} — ${sheetTitle}`,
        }),
        el('p', {
          className: 'card-subtitle',
          text: 'Only editable fields are shown; formula columns are calculated automatically by Google Sheets.',
        })
      ),
      el('button', {
        type: 'button',
        className: 'icon-btn',
        'aria-label': 'Close',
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
    placeholder: 'Search rows…',
    'aria-label': `Search ${title}`,
  });

  const activeFilters = new Map();
  const filterSelects = filterColumns.map(({ col, values }) => {
    const select = el(
      'select',
      { className: 'select', 'aria-label': `Filter by ${col.name}` },
      el('option', { value: '', text: `All ${col.name}` }),
      ...values.map((v) => el('option', { value: v, text: v }))
    );
    select.addEventListener('change', () => {
      activeFilters.set(col.index, select.value);
      applyFilter();
    });
    return select;
  });

  const rowCountEl = el('span', { className: 'row-count', text: `${rows.length} rows` });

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
    theadRow.appendChild(el('th', { scope: 'col', text: 'Edit' }));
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

      const linkBtn = formatUrlLinkButton(text);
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
          { dataset: { label: 'Edit' } },
          el('button', {
            type: 'button',
            className: 'btn btn-secondary btn-xs',
            text: 'Edit',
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
      text: `${title} — ${canWrite ? 'Safe Write Mode (formulas locked)' : 'Read-only view from Google Sheets'}`,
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
      sr.textContent = `Sorted by ${button.textContent.trim()}, ${direction}, ${keyed.length} rows`;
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
      visible === rows.length ? `${rows.length} rows` : `Showing ${visible} of ${rows.length} rows`;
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
        text: '+ Add Row',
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
          text: 'Reconnect Google to Edit',
        })
      : el('span', { className: 'pill pill-mapped', text: '🔒 Read-Only Sheet' });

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
      ? el('p', { className: 'card-subtitle', text: 'This worksheet currently has no data rows.' })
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
      el('a', { href: '#settings', className: 'btn btn-primary', text: 'Open Settings' }),
      el('a', { href: '#explorer', className: 'btn btn-secondary', text: 'Workbook Explorer' })
    )
  );
}

// --- Views ---
async function renderDashboardView(root) {
  document.getElementById('page-title').textContent = 'Dashboard';

  if (!state.status?.authenticated) {
    root.replaceChildren(
      renderSetupRequired(
        'Connect your Google Account',
        'Authorize read-only access to your private Archon Google Sheets workbook to view your financial dashboard.'
      )
    );
    return;
  }
  if (!state.status?.spreadsheet_configured) {
    root.replaceChildren(
      renderSetupRequired(
        'Configure your Google Spreadsheet',
        'Paste your Google Sheets URL in Settings to start synchronizing your Archon workbook.'
      )
    );
    return;
  }

  root.replaceChildren(el('div', { className: 'card', text: 'Loading dashboard data…' }));

  try {
    const data = await apiFetch('/api/dashboard');
    const frag = document.createDocumentFragment();

    if (data.missing_worksheets.length > 0) {
      frag.appendChild(
        el(
          'div',
          { className: 'banner banner-warning', style: 'margin:0 0 18px 0;' },
          el('span', {
            text: `Some expected worksheets were not found: ${data.missing_worksheets.join(', ')}. You can map renamed sheets in Workbook Explorer.`,
          }),
          el('a', { href: '#explorer', className: 'btn btn-secondary', text: 'Map Worksheets' })
        )
      );
    }

    if (data.kpis.length > 0) {
      const kpiGrid = el(
        'div',
        { className: 'kpi-grid' },
        ...data.kpis.map((k) =>
          el(
            'div',
            { className: `kpi-card tone-${k.tone}` },
            el('span', { className: 'kpi-label', text: k.label }),
            el('span', { className: 'kpi-value', text: k.formatted_value }),
            el('span', { className: 'kpi-source', text: `Source: ${k.source_sheet}` })
          )
        )
      );
      frag.appendChild(kpiGrid);
    } else {
      frag.appendChild(
        el(
          'div',
          { className: 'card', style: 'margin-bottom:20px;' },
          el('h2', { className: 'card-title', text: 'No Bilan KPIs detected yet' }),
          el('p', {
            className: 'card-subtitle',
            text: 'Inspect your workbook structure in Workbook Explorer to verify the Bilan worksheet name and layout.',
          })
        )
      );
    }

    if (data.charts.length > 0) {
      frag.appendChild(
        el('div', { className: 'charts-grid' }, ...data.charts.map(renderChartCard))
      );
    }

    if (data.bilan_items.length > 0) {
      frag.appendChild(
        el(
          'section',
          { className: 'card' },
          el(
            'div',
            { className: 'card-header' },
            el(
              'div',
              {},
              el('h2', { className: 'card-title', text: 'Bilan Summary' }),
              el('p', {
                className: 'card-subtitle',
                text: 'Exact calculated values retrieved from Google Sheets',
              })
            ),
            el('a', { href: '#sheet/bilan', className: 'btn btn-secondary', text: 'Open Bilan' })
          ),
          el(
            'div',
            { className: 'kv-grid' },
            ...data.bilan_items.map((item) =>
              el(
                'div',
                { className: 'kv-item' },
                el('span', { className: 'kv-label', text: item.label }),
                el('span', { className: 'kv-val', text: item.value.formatted || '—' })
              )
            )
          )
        )
      );
    }

    root.replaceChildren(frag);
  } catch (err) {
    root.replaceChildren(
      renderSetupRequired('Could not load Dashboard', err.message)
    );
  }
}

async function renderWorksheetView(root, sheetKey) {
  const decoded = decodeURIComponent(sheetKey);
  const displayTitle = EXPECTED_TITLES[decoded] || decoded;
  document.getElementById('page-title').textContent = displayTitle;

  if (!state.status?.authenticated || !state.status?.spreadsheet_configured) {
    root.replaceChildren(
      renderSetupRequired(
        'Spreadsheet Not Connected',
        'Connect your Google account and configure your Google Sheets URL in Settings first.'
      )
    );
    return;
  }

  root.replaceChildren(el('div', { className: 'card', text: `Loading ${displayTitle}…` }));

  try {
    const data = await apiFetch(`/api/worksheets/${encodeURIComponent(decoded)}`);
    document.getElementById('page-title').textContent = data.resolved_title;

    const stack = el('div', { className: 'section-stack' });

    // For summary sheets like Bilan or Réglages, display key-value cards prominently
    if (data.key_values.length > 0 && ['bilan', 'reglages'].includes(decoded)) {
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
              el('h2', { className: 'card-title', text: `${data.resolved_title} — Key Values` }),
              el('p', {
                className: 'card-subtitle',
                text: 'Read-only calculated values from your workbook',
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

    if (data.charts.length > 0) {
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
        title: data.resolved_title,
        subtitle: `${data.total_rows} rows · Last synced ${formatTimestamp(data.synced_at)}`,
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
        el('h2', { text: `Worksheet "${displayTitle}" Unavailable` }),
        el('p', { text: err.message }),
        el('a', {
          href: '#explorer',
          className: 'btn btn-primary',
          text: 'Inspect & Map Worksheets',
        })
      )
    );
  }
}

async function renderExplorerView(root) {
  document.getElementById('page-title').textContent = 'Workbook Explorer';

  if (!state.status?.authenticated || !state.status?.spreadsheet_configured) {
    root.replaceChildren(
      renderSetupRequired(
        'Connect Spreadsheet to Explore',
        'Sign in with Google and enter your spreadsheet URL in Settings to inspect worksheets, headers, and sample rows.'
      )
    );
    return;
  }

  root.replaceChildren(el('div', { className: 'card', text: 'Discovering worksheets…' }));

  try {
    const overview = await apiFetch('/api/worksheets');
    state.overview = overview;
    const stack = el('div', { className: 'section-stack' });

    // 1. Configurable worksheet mapping card
    const mappingInputs = {};
    const mappingForm = el('div', {});
    const sheetTitles = overview.discovered.map((d) => d.title);

    for (const item of overview.expected) {
      const select = el(
        'select',
        { className: 'select', 'aria-label': `Map ${item.expected_name}` },
        el('option', { value: '', text: `Auto-detect ("${item.expected_name}")` }),
        ...sheetTitles.map((t) =>
          el('option', {
            value: t,
            text: t,
            selected: overview.worksheet_mapping[item.key] === t,
          })
        )
      );
      mappingInputs[item.key] = select;

      mappingForm.appendChild(
        el(
          'div',
          { className: 'mapping-row' },
          el('strong', { text: item.expected_name }),
          el('span', { className: `pill pill-${item.status}`, text: item.status }),
          select
        )
      );
    }

    const saveMappingBtn = el('button', {
      type: 'button',
      className: 'btn btn-primary',
      text: 'Save Worksheet Mapping',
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
          setBanner('success', 'Worksheet mapping saved.');
          await renderExplorerView(root);
        } catch (err) {
          setBanner('error', `Failed to save mapping: ${err.message}`);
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
            el('h2', { className: 'card-title', text: 'Expected Worksheet Mapping' }),
            el('p', {
              className: 'card-subtitle',
              text: 'If you renamed any tab in Google Sheets, map it here without changing any code.',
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
          : el('p', { className: 'card-subtitle', text: 'No data rows detected in this sheet.' });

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
                text: `Grid: ${ws.row_count} × ${ws.column_count} · ${ws.non_empty_rows} non-empty rows · ${ws.headers.length} detected columns`,
              })
            ),
            el('a', {
              href: `#sheet/${encodeURIComponent(ws.title)}`,
              className: 'btn btn-secondary',
              text: 'Open Full Sheet',
            })
          ),
          sampleTable
        )
      );
    }

    root.replaceChildren(stack);
  } catch (err) {
    root.replaceChildren(renderSetupRequired('Discovery Failed', err.message));
  }
}

async function renderSettingsView(root) {
  document.getElementById('page-title').textContent = 'Settings';
  await refreshStatus();
  const s = state.status;

  // Handle OAuth redirect feedback query params in hash
  const hashQuery = window.location.hash.split('?')[1];
  if (hashQuery) {
    const params = new URLSearchParams(hashQuery);
    if (params.get('connected') === '1') {
      setBanner('success', 'Google account connected with read-only Sheets access.');
    } else if (params.get('auth_error')) {
      setBanner('error', `Google authorization failed: ${params.get('auth_error')}`);
    }
    history.replaceState(null, '', '#settings');
  }

  const stack = el('div', { className: 'section-stack' });

  // 1. Google Account & OAuth Credentials Card
  const isDesktopApp = Boolean(window.__TAURI_INTERNALS__ || window.__TAURI__);

  const connectBtn = isDesktopApp
    ? el('button', {
        type: 'button',
        className: 'btn btn-primary',
        disabled: !s?.oauth_configured,
        text: s?.authenticated ? 'Reconnect Google Account' : 'Connect Google Account',
        onClick: async () => {
          try {
            await apiFetch('/api/auth/google/open-browser', { method: 'POST' });
            setBanner(
              'info',
              'Opened Google Sign-In in your browser. Complete sign-in there and Archon will connect automatically.'
            );
            const waitTimer = setInterval(async () => {
              await refreshStatus();
              if (state.status?.authenticated && state.status?.write_enabled) {
                clearInterval(waitTimer);
                setBanner('success', 'Google account connected!');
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
        text: s?.authenticated ? 'Reconnect Google Account' : 'Connect Google Account',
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
    text: 'Save Credentials to Keychain',
  });

  const oauthCredsForm = el(
    'details',
    { open: !s?.oauth_configured, style: 'margin-top:16px;' },
    el('summary', {
      style: 'cursor:pointer; font-size:13px; font-weight:600; color:var(--text-muted); margin-bottom:10px;',
      text: s?.oauth_configured
        ? 'Update Google OAuth Client ID & Secret (already configured)'
        : 'Step 1: Enter Google OAuth Client ID & Secret (saved in OS Keychain)',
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
            setBanner('success', 'Google OAuth credentials saved securely in your OS Keychain.');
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
        el('label', { for: 'oauth-client-id', text: 'Google Client ID' }),
        clientIdInput
      ),
      el(
        'div',
        { className: 'field' },
        el('label', { for: 'oauth-client-secret', text: 'Google Client Secret' }),
        clientSecretInput,
        el('span', {
          className: 'field-hint',
          text: 'Stored locally in macOS Keychain / Windows Credential Manager. Never shared with the browser.',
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
        el('h2', { className: 'card-title', text: 'Google Account (OAuth 2.0 · Safe Write Mode)' }),
        el('p', {
          className: 'card-subtitle',
          text: 'Uses PKCE + state validation. Tokens are stored in your OS Keychain. Safe Write Mode lets you edit Achats, Ventes, Frais & Historique 2026 with formula locks.',
        })
      ),
      el('span', {
        className: `pill ${s?.authenticated ? 'pill-found' : 'pill-missing'}`,
        text: s?.authenticated ? 'Connected' : 'Not Connected',
      })
    ),
    !s?.oauth_configured
      ? el(
          'div',
          { className: 'banner banner-warning', style: 'margin:0 0 14px 0;' },
          el('span', {
            text: 'Enter your Google Client ID and Client Secret below to enable Google sign-in (saved securely in your OS Keychain—no .env file required).',
          })
        )
      : null,
    el(
      'div',
      { className: 'kv-grid', style: 'margin-bottom:16px;' },
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: 'Connected Account' }),
        el('span', { className: 'kv-val', text: s?.account_email || 'None' })
      ),
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: 'Permission Scope' }),
        el('span', {
          className: 'kv-val mono',
          text: s?.write_enabled ? 'spreadsheets (Safe Write)' : 'spreadsheets.readonly',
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
            text: 'Disconnect Account',
            onClick: async () => {
              await apiFetch('/api/auth/google/disconnect', { method: 'POST' });
              state.overview = null;
              await refreshStatus();
              setBanner('info', 'Disconnected Google account and cleared Keychain credentials.');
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
        text: sec < 60 ? `Every ${sec} seconds` : `Every ${sec / 60} minute${sec === 60 ? '' : 's'}`,
        selected: (s?.refresh_interval_secs || 60) === sec,
      })
    )
  );

  const testResultBox = el('div', { style: 'margin-top:10px;' });

  const saveBtn = el('button', {
    type: 'submit',
    className: 'btn btn-primary',
    text: 'Save Connection',
  });

  const testBtn = el('button', {
    type: 'button',
    className: 'btn btn-secondary',
    text: 'Test Connection',
    onClick: async () => {
      testBtn.disabled = true;
      testResultBox.replaceChildren(el('span', { className: 'field-hint', text: 'Testing connection…' }));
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
              text: `Connected to "${res.spreadsheet_title}" (${res.worksheet_count} worksheets: ${res.worksheet_names.join(', ')})`,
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
          setBanner('success', 'Spreadsheet connection saved.');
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
      el('label', { for: 'spreadsheet-input', text: 'Google Sheets URL or Spreadsheet ID' }),
      urlInput,
      el('span', {
        className: 'field-hint',
        text: 'Paste the normal link from your browser address bar, or paste the spreadsheet ID directly.',
      })
    ),
    el(
      'div',
      { className: 'field' },
      el('label', { for: 'refresh-interval-select', text: 'Automatic Refresh Interval' }),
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
        el('h2', { className: 'card-title', text: 'Spreadsheet Connection' }),
        el('p', {
          className: 'card-subtitle',
          text: 'Your private spreadsheet remains editable only in Google Sheets.',
        })
      )
    ),
    el(
      'div',
      { className: 'kv-grid', style: 'margin-bottom:18px;' },
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: 'Spreadsheet Name' }),
        el('span', { className: 'kv-val', text: s?.spreadsheet_title || 'Not loaded yet' })
      ),
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: 'Spreadsheet ID' }),
        el('span', { className: 'kv-val mono', text: s?.spreadsheet_id || 'None' })
      ),
      el(
        'div',
        { className: 'kv-item' },
        el('span', { className: 'kv-label', text: 'Last Successful Sync' }),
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
      text: 'Checks GitHub Releases for signed macOS & Windows updates.',
    });
    const checkBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary',
      text: 'Check for Updates',
      onClick: async () => {
        checkBtn.disabled = true;
        updateMsg.textContent = 'Checking GitHub Releases…';
        try {
          const res = await window.__TAURI__.core.invoke('check_for_update');
          if (res.available) {
            updateMsg.textContent = `Archon v${res.version} is available (current: v${res.current_version}).`;
            showUpdateAvailableBanner(res);
          } else {
            updateMsg.textContent = `You are up to date (Archon v${res.current_version}).`;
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
            el('h2', { className: 'card-title', text: 'Desktop App Updates' }),
            el('p', {
              className: 'card-subtitle',
              text: 'Archon checks automatically on startup for new signed releases.',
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
    placeholder: 'Search English card or sealed product name…',
  });

  const gameSelect = el(
    'select',
    { className: 'select' },
    ...MARKET_GAMES.map((g) => el('option', { value: g.id, text: g.label }))
  );

  const resultsBox = el('div', { style: 'margin-top:14px;' });

  async function runSearch() {
    const q = searchInput.value.trim();
    if (q.length < 2) {
      resultsBox.replaceChildren(
        el('p', { className: 'card-subtitle', text: 'Type at least 2 characters to search.' })
      );
      return;
    }
    resultsBox.replaceChildren(el('p', { className: 'card-subtitle', text: 'Searching catalog…' }));
    try {
      const params = new URLSearchParams({ q, limit: '20' });
      if (gameSelect.value) params.set('category_id', gameSelect.value);
      const items = await apiFetch(`/api/market/search?${params.toString()}`);
      if (items.length === 0) {
        resultsBox.replaceChildren(
          el('p', {
            className: 'card-subtitle',
            text: 'No matches found. Try shorter keywords (e.g. card name or set code like OP-09) or sync the catalog first.',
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
                      ? `TCGCSV price: ${p.tcgcsv_price_eur_formatted}`
                      : undefined,
                    dataset: {
                      tooltip: p.tcgcsv_price_eur_formatted
                        ? `TCGCSV: ${p.tcgcsv_price_eur_formatted}`
                        : '',
                    },
                    text: p.market_price_eur_formatted,
                  })
                : el('div', { className: 'price-eur', text: 'N/A' }),
              el('div', { className: 'price-usd', text: 'Cardmarket adj. (-20%)' })
            ),
            el('button', {
              type: 'button',
              className: 'btn btn-primary',
              text: 'Select',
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
    text: 'Search',
    onClick: runSearch,
  });

  const unlinkBtn =
    row.match_type === 'linked'
      ? el('button', {
          type: 'button',
          className: 'btn btn-danger',
          text: 'Clear Link',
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
        el('h3', { className: 'card-title', text: 'Match Stock Item to Online Price' }),
        el('p', { className: 'card-subtitle', text: `Sheet item: "${row.item_name}"` })
      ),
      el('button', {
        type: 'button',
        className: 'icon-btn',
        'aria-label': 'Close',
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
  document.getElementById('page-title').textContent = 'Market Prices (EUR)';
  root.replaceChildren(el('div', { className: 'card', text: 'Loading market price status…' }));

  try {
    const marketStatus = await apiFetch('/api/market/status');
    const stack = el('div', { className: 'section-stack' });

    // 1. Catalog Sync & FX Status Card
    const exportMatchesBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary',
      text: 'Export Matches',
      title: 'Download your matched cards as JSON to share with a partner',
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
          setBanner('success', `Exported ${bundle.links.length} card matches to archon-card-matches.json.`);
        } catch (err) {
          setBanner('error', `Export failed: ${err.message}`);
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
        setBanner('success', `Imported ${res.imported} card matches from ${file.name}.`);
        await renderMarketView(root);
      } catch (err) {
        setBanner('error', `Import failed: ${err.message}`);
      } finally {
        importFileInput.value = '';
      }
    });

    const importMatchesBtn = el('button', {
      type: 'button',
      className: 'btn btn-secondary',
      text: 'Import Matches',
      title: 'Import a partner’s archon-card-matches.json file',
      onClick: () => importFileInput.click(),
    });

    const syncBtn = el('button', {
      type: 'button',
      className: 'btn btn-primary',
      disabled: marketStatus.is_syncing,
      text: marketStatus.is_syncing ? 'Syncing Prices…' : 'Sync Online Prices (All 6 Games)',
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
            text: `${g.product_count.toLocaleString()} cards & sealed items`,
          }),
          el('span', {
            className: 'game-stat-meta',
            text: g.synced_at ? `Updated ${formatTimestamp(g.synced_at)}` : 'Not synced yet',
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
            el('h2', { className: 'card-title', text: 'Online TCG Market Catalog (Cardmarket -20% Adj. in EUR)' }),
            el('p', {
              className: 'card-subtitle',
              text: `Source: TCGCSV adjusted -20% for Cardmarket EU (hover any price to see raw TCGCSV EUR) · FX: 1 USD = ${marketStatus.usd_to_eur.toFixed(4)} € (${marketStatus.fx_source})`,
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
              el('span', { text: `Last catalog sync error: ${marketStatus.last_error}` })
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
      placeholder: 'Quick check any card or sealed box (e.g. Nami, Elsa, OP-09, Son Goku)…',
    });
    const quickGame = el(
      'select',
      { className: 'select' },
      ...MARKET_GAMES.map((g) => el('option', { value: g.id, text: g.label }))
    );
    const quickResults = el('div');

    async function doQuickSearch() {
      const q = quickInput.value.trim();
      if (q.length < 2) {
        quickResults.replaceChildren();
        return;
      }
      quickResults.replaceChildren(el('p', { className: 'card-subtitle', text: 'Searching…' }));
      try {
        const params = new URLSearchParams({ q, limit: '12' });
        if (quickGame.value) params.set('category_id', quickGame.value);
        const items = await apiFetch(`/api/market/search?${params.toString()}`);
        if (items.length === 0) {
          quickResults.replaceChildren(
            el('p', { className: 'card-subtitle', text: 'No matching cards or sealed items found.' })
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
                          ? `TCGCSV price: ${p.tcgcsv_price_eur_formatted}`
                          : undefined,
                        dataset: {
                          tooltip: p.tcgcsv_price_eur_formatted
                            ? `TCGCSV: ${p.tcgcsv_price_eur_formatted}`
                            : '',
                        },
                        text: p.market_price_eur_formatted,
                      })
                    : el('div', { className: 'price-eur', text: 'N/A' }),
                  el('div', { className: 'price-usd', text: 'Est. EU (-20%)' })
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
            el('h2', { className: 'card-title', text: 'Quick Price Lookup' }),
            el('p', {
              className: 'card-subtitle',
              text: 'Check live EUR market prices for singles & sealed products across One Piece, Lorcana, DBZ Fusion World & Riftbound.',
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
            text: 'Check Price',
            onClick: doQuickSearch,
          })
        ),
        quickResults
      )
    );

    // 3. Historique 2026 Stock Valuation
    if (state.status?.authenticated && state.status?.spreadsheet_configured) {
      try {
        const val = await apiFetch('/api/market/valuation');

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
              el('span', { className: 'kpi-label', text: 'Est. In-Stock Market Value' }),
              el('span', { className: 'kpi-value', text: val.total_market_value_formatted }),
              el('span', {
                className: 'kpi-source',
                text: `${val.matched_in_stock_rows} / ${val.in_stock_rows} in-stock items matched`,
              })
            ),
            el(
              'div',
              { className: 'kpi-card tone-neutral' },
              el('span', { className: 'kpi-label', text: 'Matched Stock Cost Basis' }),
              el('span', { className: 'kpi-value', text: val.matched_cost_basis_formatted }),
              el('span', { className: 'kpi-source', text: `From ${val.source_sheet} (Prix Réel)` })
            ),
            el(
              'div',
              { className: `kpi-card tone-${pnlTone}` },
              el('span', { className: 'kpi-label', text: 'Est. Unrealized P&L' }),
              el('span', { className: 'kpi-value', text: val.unrealized_pnl_formatted }),
              el('span', { className: 'kpi-source', text: 'Market Value − Cost Basis' })
            )
          )
        );

        const inStockCheckbox = el('input', { type: 'checkbox', checked: true });
        const filterInput = el('input', {
          type: 'search',
          className: 'input search-input',
          placeholder: 'Filter Historique 2026 items…',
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
                        ? 'Linked'
                        : `Auto (${row.match_confidence}%)`,
                  })
                )
              )
            : el('span', { className: 'pill pill-missing', text: 'Unmatched' });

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
                  title: `TCGCSV price: ${row.unit_tcgcsv_formatted}`,
                  dataset: { tooltip: `TCGCSV: ${row.unit_tcgcsv_formatted}` },
                  text: row.unit_market_formatted,
                })
              : row.unit_market_formatted;

          const totalPriceNode =
            row.total_market_eur != null && row.total_tcgcsv_eur != null
              ? el('span', {
                  className: 'price-hover',
                  tabindex: '0',
                  title: `TCGCSV total: ${row.total_tcgcsv_formatted}`,
                  dataset: { tooltip: `TCGCSV: ${row.total_tcgcsv_formatted}` },
                  text: row.total_market_formatted,
                })
              : row.total_market_formatted;

          const tr = el(
            'tr',
            {},
            el(
              'td',
              { dataset: { label: 'Item' } },
              el('strong', { text: row.item_name }),
              row.is_sold
                ? el('div', {
                    className: 'product-sub',
                    text: row.status_note ? `Sold · ${row.status_note}` : 'Sold',
                  })
                : null
            ),
            el('td', { className: 'num-cell', dataset: { label: 'Qty' }, text: String(row.quantity) }),
            el('td', { className: 'num-cell', dataset: { label: 'Cost' }, text: row.cost_formatted }),
            el('td', { dataset: { label: 'Matched Product' } }, matchCell),
            el(
              'td',
              {
                className: trendClass,
                dataset: { label: 'Unit Market (-20%)' },
              },
              unitPriceNode
            ),
            el(
              'td',
              {
                className: trendClass,
                dataset: { label: 'Total Market (-20%)' },
              },
              totalPriceNode
            ),
            el('td', {
              className: trendClass,
              dataset: { label: 'Est. P&L (€)' },
              text: row.unrealized_pnl_formatted,
            }),
            el(
              'td',
              { dataset: { label: 'Action' } },
              el('button', {
                type: 'button',
                className: 'btn btn-secondary',
                text: mp ? 'Change' : 'Match',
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
          countSpan.textContent = `Showing ${visible} of ${val.rows.length} rows`;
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
                el('h2', { className: 'card-title', text: `${val.source_sheet} — Live Stock Valuation` }),
                el('p', {
                  className: 'card-subtitle',
                  text: 'Click "Match" on any item to link it to its exact card or sealed product (saved locally; Google Sheets is never modified).',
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
                el('label', { className: 'checkbox-label' }, inStockCheckbox, 'In Stock Only')
              ),
              countSpan
            ),
            el(
              'div',
              { className: 'table-wrapper', tabindex: '0', role: 'region', 'aria-label': 'Stock valuation' },
              el(
                'table',
                { className: 'data-table' },
                el(
                  'thead',
                  {},
                  el(
                    'tr',
                    {},
                    el('th', { scope: 'col', text: 'Item (Inventaire)' }),
                    el('th', { scope: 'col', text: 'Qty' }),
                    el('th', { scope: 'col', text: 'Cost' }),
                    el('th', { scope: 'col', text: 'Online Match' }),
                    el('th', { scope: 'col', text: 'Unit Market (-20%)' }),
                    el('th', { scope: 'col', text: 'Total Market (-20%)' }),
                    el('th', { scope: 'col', text: 'Est. P&L (€)' }),
                    el('th', { scope: 'col', text: 'Match' })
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
            el('h2', { className: 'card-title', text: 'Historique 2026 Valuation' }),
            el('p', { className: 'card-subtitle', text: err.message })
          )
        );
      }
    }

    root.replaceChildren(stack);
  } catch (err) {
    root.replaceChildren(renderSetupRequired('Market Prices Unavailable', err.message));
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
    text: `Update to v${info.version} & Restart`,
    onClick: async () => {
      installBtn.disabled = true;
      installBtn.textContent = 'Downloading & Installing…';
      try {
        await window.__TAURI__.core.invoke('install_update');
      } catch (err) {
        setBanner('error', `Update failed: ${err}`);
        installBtn.disabled = false;
        installBtn.textContent = `Update to v${info.version} & Restart`;
      }
    },
  });
  setBanner(
    'info',
    `A new version of Archon (v${info.version}) is available!`,
    installBtn
  );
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
