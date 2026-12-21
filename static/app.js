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
    ? `${s.spreadsheet_title} · Read-Only Google Sheets`
    : 'Google Sheets Source of Truth (Read-Only)';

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

// --- Sortable, Filterable, Responsive Read-Only Table ---
function renderDataTableCard({ title, subtitle, columns, rows }) {
  const tableId = `tbl-${Math.random().toString(36).slice(2, 9)}`;
  const captionId = `${tableId}-caption`;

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

  const tbody = el('tbody');
  const allTrs = rows.map((row) => {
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

      tr.appendChild(
        el('td', {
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
    tr.dataset.search = searchParts.join(' ');
    tbody.appendChild(tr);
    return tr;
  });

  const table = el(
    'table',
    { id: tableId, className: 'data-table' },
    el('caption', { id: captionId, text: `${title} — Read-only view from Google Sheets` }),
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
      )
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
        'Authorize read-only access to your private K&K TCG Google Sheets workbook to view your financial dashboard.'
      )
    );
    return;
  }
  if (!state.status?.spreadsheet_configured) {
    root.replaceChildren(
      renderSetupRequired(
        'Configure your Google Spreadsheet',
        'Paste your Google Sheets URL in Settings to start synchronizing your K&K TCG workbook.'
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

    stack.appendChild(
      renderDataTableCard({
        title: data.resolved_title,
        subtitle: `${data.total_rows} rows · Last synced ${formatTimestamp(data.synced_at)}`,
        columns: data.columns,
        rows: data.rows,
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

  // 1. Google Account Card
  const googleCard = el(
    'section',
    { className: 'card' },
    el(
      'div',
      { className: 'card-header' },
      el(
        'div',
        {},
        el('h2', { className: 'card-title', text: 'Google Account (Read-Only OAuth 2.0)' }),
        el('p', {
          className: 'card-subtitle',
          text: 'Uses PKCE + state validation. Tokens are stored in your OS Keychain and never sent to the browser.',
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
            text: 'GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET are not configured in .env yet. See README.md for step-by-step Google Cloud setup.',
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
        el('span', { className: 'kv-val mono', text: 'spreadsheets.readonly' })
      )
    ),
    el(
      'div',
      { className: 'button-row' },
      el('a', {
        href: '/api/auth/google/start',
        className: 'btn btn-primary',
        text: s?.authenticated ? 'Reconnect Google Account' : 'Connect Google Account',
      }),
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
    )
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

// --- Bootstrap ---
async function init() {
  initTheme();
  initSidebarDrawer();
  document.getElementById('refresh-btn')?.addEventListener('click', triggerManualRefresh);
  window.addEventListener('hashchange', renderCurrentRoute);

  await refreshStatus();
  await refreshSidebarOverview();
  await renderCurrentRoute();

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
