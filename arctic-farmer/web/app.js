// ArcticFarmer 前端（无框架）—— 多视图 MDI 风格
// 与 Rust 后端通过 Tauri invoke 通信：
//   list_ports / connect / disconnect / poll / ping / set_can_bitrate /
//   send_can / claim_address / reset / uds_request

const hasTauri = !!(window.__TAURI__ && window.__TAURI__.core);
const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);

const $ = (id) => document.getElementById(id);

// ---------------- 小工具 ----------------
function esc(s) {
  return String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

function fmtTime(ms) {
  return (ms / 1000).toFixed(6);
}

/// 只在内容变化时写入，避免 20 ms 轮询产生无谓的重排。
function setText(el, txt) {
  if (el && el.textContent !== txt) el.textContent = txt;
}

function parseHexLocal(text) {
  const cleaned = String(text).replace(/[\s,\-]/g, '').replace(/^0x/i, '');
  const out = [];
  for (let i = 0; i < cleaned.length; i += 2) {
    out.push(parseInt(cleaned.substr(i, 2), 16));
  }
  return out;
}

let msgTimer = null;
function toast(msg) {
  const el = $('sbMsg');
  if (el) {
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(msgTimer);
    msgTimer = setTimeout(() => el.classList.remove('show'), 3500);
  }
  console.warn('[ArcticFarmer]', msg);
}

// ---------------- 主题（日间默认 / 夜间可选） ----------------
const THEME_KEY = 'af-theme';

function applyTheme(t) {
  if (t === 'dark') document.documentElement.setAttribute('data-theme', 'dark');
  else document.documentElement.removeAttribute('data-theme');
}

function toggleTheme() {
  const dark = document.documentElement.getAttribute('data-theme') === 'dark';
  const next = dark ? 'light' : 'dark';
  localStorage.setItem(THEME_KEY, next);
  applyTheme(next);
  toast(next === 'dark' ? '已切换夜间主题' : '已切换日间主题');
}

// ---------------- 全局状态 ----------------
let rows = [];
let seq = 0;
let paused = false;
let connected = false;
let connDesc = '';
let jsT0 = Date.now();
let polling = false;
let lastStats = null;
let dtcSig = '';
let dtcState = { list: [], at: 0, avail: 0 };
let dashState = null;
let dashSig = '';
let checkState = null;
let checkSig = '';
let didState = [];
let didSig = '';
let verState = [];
let verSig = '';
let verScan = null;
let faultState = [];
let faultSig = '';
let devsSig = '';
let recording = '';   // 正在实时保存的 CSV 路径（空串 = 未保存）
let recLines = 0;
let rawRecording = ''; // 正在录制的原始 SLIP 字节流路径（空串 = 未录）
let rawBytes = 0;
const MAX_ROWS = 5000;
const MAX_DOM = 800;

// ---------------- 视图管理 ----------------
const panes = [];
let viewNo = 0;

const VIEW_TITLES = {
  dash: '仪表',
  can: 'CAN',
  j1939: 'SAE J1939',
  dtc: 'UDS 诊断',
  dids: '数据流',
  diag: '诊断功能',
  faults: '故障汇总',
  device: '设备管理',
  send: '发送数据',
};

function openView(type) {
  const exist = panes.find((p) => p.type === type);
  if (exist) { exist.el.scrollIntoView({ inline: 'nearest' }); return exist; }

  // 过滤条件按视图类型持久化（同类型的多个视图共享一份）
  const pane = { type, filters: Object.assign({}, prefs.filters[type] || {}) };
  prefs.filters[type] = pane.filters;
  const el = document.createElement('section');
  el.className = 'pane pane-' + type + (prefs.classify && (type === 'can' || type === 'j1939') ? ' classify' : '');
  pane.el = el;

  const no = ++viewNo;
  pane.titleText = '视图' + no + ': ' + (VIEW_TITLES[type] || type);

  const tb = document.createElement('div');
  tb.className = 'pane-title';
  tb.innerHTML = '<span class="tname">' + esc(pane.titleText) + '</span>' +
    '<span class="pane-tools"><button class="pbtn" title="关闭">✕</button></span>';
  tb.querySelector('.pbtn').addEventListener('click', () => closeView(pane));
  el.appendChild(tb);

  if (type === 'dash') buildDashPane(pane);
  else if (type === 'can' || type === 'j1939') buildTablePane(pane);
  else if (type === 'dtc') buildDtcPane(pane);
  else if (type === 'dids') buildDidPane(pane);
  else if (type === 'diag') buildDiagPane(pane);
  else if (type === 'faults') buildFaultsPane(pane);
  else if (type === 'device') buildDevicePane(pane);
  else if (type === 'send') buildSendPane(pane);

  $('views').appendChild(el);
  panes.push(pane);

  updateDevSelect(pane);
  if (pane.tbody) rebuildPane(pane);
  if (type === 'dtc') renderDtcPane(pane);
  if (type === 'dids') renderDidPane(pane);
  if (type === 'diag') { renderVersions(pane); updateDiagLive(pane); }
  if (type === 'faults') renderFaultsPane(pane);
  if (type === 'device') refreshPortsInto(pane);
  syncPauseUi();
  syncRecUi();

  return pane;
}

function closeView(pane) {
  const i = panes.indexOf(pane);
  if (i >= 0) panes.splice(i, 1);
  pane.el.remove();
}

/// 所有视图的「暂停/继续」按钮文案与高亮保持一致。
function syncPauseUi() {
  for (const p of panes) {
    const b = p.el.querySelector('[data-act="pause"]');
    if (b) {
      b.textContent = paused ? '继续' : '暂停';
      b.classList.toggle('on', paused);
    }
  }
}

// ---------------- 表格视图（CAN / J1939） ----------------
// 显示设置（时间格式 / 列显隐 / 列宽）：所有表格视图共享，存 localStorage
const VIEW_CFG_KEY = 'af-view';
const viewCfg = {
  timeMode: 'abs', // abs = 连接后秒；rel = 相对首帧秒；delta = 与上一行差值（ms）
  canCols: { seq: true, time: true, ch: true, id: true, type: true, dir: true, len: true, data: true, period: false },
  j1939Cols: { seq: true, id: true, time: true, note: true, len: true, data: true, period: false },
  widths: { can: {}, j1939: {} }, // 拖拽调整过的列宽（px）
};
(function loadViewCfg() {
  try {
    const saved = JSON.parse(localStorage.getItem(VIEW_CFG_KEY) || 'null');
    if (!saved) return;
    if (['abs', 'rel', 'delta'].includes(saved.timeMode)) viewCfg.timeMode = saved.timeMode;
    if (saved.canCols) Object.assign(viewCfg.canCols, saved.canCols);
    if (saved.j1939Cols) Object.assign(viewCfg.j1939Cols, saved.j1939Cols);
    if (saved.widths) {
      if (saved.widths.can) Object.assign(viewCfg.widths.can, saved.widths.can);
      if (saved.widths.j1939) Object.assign(viewCfg.widths.j1939, saved.widths.j1939);
    }
  } catch (e) { /* 配置损坏用默认 */ }
})();

function saveViewCfg() {
  try { localStorage.setItem(VIEW_CFG_KEY, JSON.stringify(viewCfg)); } catch (e) { /* ignore */ }
}

// 过滤条件 / 分类显示：按视图类型存，重启保留
const PREFS_KEY = 'af-prefs';
const prefs = { filters: { can: {}, j1939: {} }, classify: false };
(function loadPrefs() {
  try {
    const s = JSON.parse(localStorage.getItem(PREFS_KEY) || 'null');
    if (!s) return;
    if (s.filters) {
      if (s.filters.can) prefs.filters.can = s.filters.can;
      if (s.filters.j1939) prefs.filters.j1939 = s.filters.j1939;
    }
    prefs.classify = !!s.classify;
  } catch (e) { /* ignore */ }
})();

function savePrefs() {
  try { localStorage.setItem(PREFS_KEY, JSON.stringify(prefs)); } catch (e) { /* ignore */ }
}

const CAN_COLS = [
  { key: 'seq', title: '序号', w: '46px' },
  { key: 'time', title: '时间标识', w: '96px' },
  { key: 'ch', title: '源通道', w: '62px' },
  { key: 'id', title: '帧ID', w: '92px' },
  { key: 'type', title: 'CAN类型', w: '82px' },
  { key: 'dir', title: '方向', w: '50px' },
  { key: 'len', title: '长度', w: '40px' },
  { key: 'data', title: '数据', w: '' },
  { key: 'period', title: '周期(ms)', w: '72px' },
];
const J1939_COLS = [
  { key: 'seq', title: '序号', w: '46px' },
  { key: 'id', title: '帧ID', w: '116px' },
  { key: 'time', title: '时间标识', w: '96px' },
  { key: 'note', title: '解析', w: '' },
  { key: 'len', title: '长度', w: '44px' },
  { key: 'data', title: '数据', w: '170px' },
  { key: 'period', title: '周期(ms)', w: '72px' },
];

// 行时间辅助：周期（同一 通道+帧ID 相邻帧间隔）、增量（与上一行间隔）
let firstRowT = null;
let lastRowT = null;
const periodMap = new Map();

function colsFor(pane) {
  const all = pane.type === 'can' ? CAN_COLS : J1939_COLS;
  const cfg = pane.type === 'can' ? viewCfg.canCols : viewCfg.j1939Cols;
  return all.filter((c) => cfg[c.key] !== false);
}

/// 按当前时间格式设置显示时间。
function fmtTimeFor(r) {
  if (viewCfg.timeMode === 'rel') {
    const base = firstRowT === null ? r.t : firstRowT;
    return ((r.t - base) / 1000).toFixed(6);
  }
  if (viewCfg.timeMode === 'delta') {
    return (r.delta === null || r.delta === undefined) ? '' : (r.delta + ' ms');
  }
  return fmtTime(r.t);
}

/// 某列当前宽度（拖拽过的优先，否则默认）。
function colWidth(type, c) {
  const w = viewCfg.widths && viewCfg.widths[type] && viewCfg.widths[type][c.key];
  if (w) return w + 'px';
  return c.w || '';
}

/// 复制文本到剪贴板（失败只提示）。
function copyText(text) {
  if (navigator.clipboard && navigator.clipboard.writeText) {
    navigator.clipboard.writeText(text).then(
      () => toast('已复制'),
      () => toast('复制失败（剪贴板不可用）')
    );
  } else {
    toast('剪贴板不可用');
  }
}

/// 改过滤条件：同步到输入框、存 prefs、重画。
function setPaneFilters(pane, patch) {
  Object.assign(pane.filters, patch);
  prefs.filters[pane.type] = pane.filters;
  savePrefs();
  const table = pane.table;
  if (table) {
    Object.keys(pane.filters).forEach((k) => {
      const el = table.querySelector('[data-f="' + k + '"]');
      if (el && el.value !== pane.filters[k]) el.value = pane.filters[k] || '';
    });
  }
  rebuildPane(pane);
}

/// 表体右键菜单：复制该行 / 只看此 ID / 只看此通道 / 清除过滤。
function bindRowContextMenu(table, pane) {
  if (table._ctxBound) return;
  table._ctxBound = true;
  table.addEventListener('contextmenu', (ev) => {
    const tr = ev.target.closest('tbody tr');
    if (!tr || !tr.dataset.seq) return;
    ev.preventDefault();
    const r = rows.find((x) => x.seq === +tr.dataset.seq);
    if (!r) return;
    const items = [
      {
        label: '复制该行',
        fn: () => copyText([r.ch, r.id, r.ftype, r.dir, r.len, r.data, r.note]
          .filter((x) => x !== '' && x !== undefined).join('  ')),
      },
      { sep: true },
    ];
    if (r.id) {
      items.push({ label: '只看此 ID：' + r.id, fn: () => setPaneFilters(pane, { id: r.id }) });
    }
    if (r.ch) {
      items.push({ label: '只看此通道：' + r.ch, fn: () => setPaneFilters(pane, { ch: r.ch }) });
    }
    items.push({
      label: '清除过滤',
      fn: () => setPaneFilters(pane, { id: '', ch: '', data: '', note: '', time: '', len: '', ftype: '', dir: '' }),
    });
    showMenu({ getBoundingClientRect: () => ({ left: ev.clientX, bottom: ev.clientY }) }, items);
  });
}

/// 重建表头 / 过滤行（列集合按显示设置），并重画表体。
function buildTableHead(pane) {
  const table = pane.table;
  const isCan = pane.type === 'can';
  const cols = colsFor(pane);
  pane.colKeys = cols.map((c) => c.key);
  const f = pane.filters || {};
  let html = '<colgroup>' + cols.map((c) => {
    const w = colWidth(pane.type, c);
    return '<col' + (w ? ' style="width:' + w + '"' : '') + '>';
  }).join('') + '</colgroup>';
  html += '<thead><tr class="hrow">' + cols.map((c) => '<th>' + c.title + '</th>').join('') + '</tr>';
  html += '<tr class="filtrow">';
  const sel = (v, t) => '<option value="' + v + '"' + (f.ftype === v ? ' selected' : '') + '>' + t + '</option>';
  for (const c of cols) {
    if (isCan) {
      if (c.key === 'time') html += '<th><input class="finp" data-f="time" value="' + esc(f.time || '') + '"></th>';
      else if (c.key === 'id') html += '<th><input class="finp" data-f="id" value="' + esc(f.id || '') + '"></th>';
      else if (c.key === 'ch') html += '<th><input class="finp" data-f="ch" value="' + esc(f.ch || '') + '"></th>';
      else if (c.key === 'type') {
        html += '<th><select class="fsel" data-f="ftype"><option value="">全部</option>' +
          sel('STD', '标准帧') + sel('EXT', '扩展帧') + sel('ISO-TP', 'ISO-TP') + sel('KLINE', 'K线') + sel('ERR', '错误') +
          '</select></th>';
      } else if (c.key === 'dir') {
        const dsel = (v) => '<option value="' + v + '"' + (f.dir === v ? ' selected' : '') + '>' + v + '</option>';
        html += '<th><select class="fsel" data-f="dir"><option value="">全部</option>' + dsel('Rx') + dsel('Tx') + '</select></th>';
      } else if (c.key === 'len') html += '<th><input class="finp" data-f="len" value="' + esc(f.len || '') + '"></th>';
      else if (c.key === 'data') html += '<th><input class="finp" data-f="data" value="' + esc(f.data || '') + '"></th>';
      else html += '<th></th>';
    } else {
      if (c.key === 'id') html += '<th><input class="finp" data-f="id" value="' + esc(f.id || '') + '"></th>';
      else if (c.key === 'note') html += '<th><input class="finp" data-f="note" value="' + esc(f.note || '') + '"></th>';
      else if (c.key === 'data') html += '<th><input class="finp" data-f="data" value="' + esc(f.data || '') + '"></th>';
      else html += '<th></th>';
    }
  }
  html += '</tr></thead><tbody></tbody>';
  table.innerHTML = html;
  pane.tbody = table.querySelector('tbody');

  // 过滤栏
  table.querySelectorAll('.finp,.fsel').forEach((inp) => {
    const key = inp.getAttribute('data-f');
    const ev = inp.tagName === 'SELECT' ? 'change' : 'input';
    inp.addEventListener(ev, () => {
      pane.filters[key] = inp.value;
      prefs.filters[pane.type] = pane.filters;
      savePrefs();
      rebuildPane(pane);
    });
  });

  // 列宽拖拽：表头每个单元格右缘一条把手
  const colEls = table.querySelectorAll('colgroup col');
  table.querySelectorAll('thead tr.hrow th').forEach((th, i) => {
    const rz = document.createElement('span');
    rz.className = 'col-rz';
    rz.title = '拖动调整列宽';
    th.appendChild(rz);
    rz.addEventListener('mousedown', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      const col = colEls[i];
      const key = cols[i].key;
      const startX = ev.clientX;
      const startW = th.getBoundingClientRect().width;
      const move = (e) => {
        const w = Math.max(28, Math.round(startW + (e.clientX - startX)));
        if (col) col.style.width = w + 'px';
        if (!viewCfg.widths[pane.type]) viewCfg.widths[pane.type] = {};
        viewCfg.widths[pane.type][key] = w;
      };
      const up = () => {
        document.removeEventListener('mousemove', move);
        document.removeEventListener('mouseup', up);
        saveViewCfg();
      };
      document.addEventListener('mousemove', move);
      document.addEventListener('mouseup', up);
    });
  });

  bindRowContextMenu(table, pane);
  rebuildPane(pane);
}

/// 打开 / 关闭某视图的「显示设置」面板。
function toggleViewSettings(pane) {
  const vset = pane.vset;
  if (!vset) return;
  if (!vset.classList.contains('hidden')) {
    vset.classList.add('hidden');
    return;
  }
  const all = pane.type === 'can' ? CAN_COLS : J1939_COLS;
  const cfg = pane.type === 'can' ? viewCfg.canCols : viewCfg.j1939Cols;
  const timeSel = vset.querySelector('.vset-time');
  timeSel.value = viewCfg.timeMode;
  timeSel.onchange = () => {
    viewCfg.timeMode = timeSel.value;
    saveViewCfg();
    for (const p of panes) if (p.table) rebuildPane(p);
  };

  const wrap = vset.querySelector('.vset-cols');
  wrap.innerHTML = all.map((c) =>
    '<label class="vset-chk"><input type="checkbox" data-ck="' + c.key + '"' +
    (cfg[c.key] !== false ? ' checked' : '') + '>' + c.title + '</label>'
  ).join('');
  wrap.querySelectorAll('input[data-ck]').forEach((cb) => {
    cb.onchange = () => {
      const key = cb.getAttribute('data-ck');
      const next = Object.assign({}, cfg, { [key]: cb.checked });
      if (!all.some((c) => next[c.key] !== false)) {
        cb.checked = true;
        toast('至少保留一列');
        return;
      }
      cfg[key] = cb.checked;
      saveViewCfg();
      // 同类型的其它视图一起重建表头（列集合是共享配置）
      for (const p of panes) if (p.table && p.type === pane.type) buildTableHead(p);
    };
  });
  vset.classList.remove('hidden');
}

function buildTablePane(pane) {
  const isCan = pane.type === 'can';

  const bar = document.createElement('div');
  bar.className = 'pane-bar';
  bar.innerHTML =
    '<span class="lbl2">请勾选设备</span>' +
    '<select class="pb-select devsel"><option value="">请勾选设备</option></select>' +
    (isCan ? '<button class="pb-btn" data-act="recsave">实时保存</button>' +
             '<button class="pb-btn" data-act="rawsave">原始流</button>' : '') +
    '<button class="pb-btn" data-act="save">保存</button>' +
    '<button class="pb-btn" data-act="clear">清空</button>' +
    '<button class="pb-btn" data-act="pause">暂停</button>' +
    (isCan ? '<label class="pb-chk"><input type="checkbox" class="classify"' + (prefs.classify ? ' checked' : '') + '> 分类显示</label>' : '') +
    '<button class="pb-btn" data-act="setting">显示设置</button>';
  pane.el.appendChild(bar);

  const body = document.createElement('div');
  body.className = 'pane-body';
  pane.body = body;

  const table = document.createElement('table');
  table.className = 'grid';
  pane.table = table;
  body.appendChild(table);
  pane.el.appendChild(body);

  // 显示设置面板（点工具条「显示设置」切换）
  const vset = document.createElement('div');
  vset.className = 'vset hidden';
  vset.innerHTML =
    '<div class="vset-row"><span class="vset-t">时间格式</span>' +
      '<select class="pb-select vset-time">' +
        '<option value="abs">绝对（连接后秒）</option>' +
        '<option value="rel">相对首帧（秒）</option>' +
        '<option value="delta">增量（与上一行差值 ms）</option>' +
      '</select>' +
    '</div>' +
    '<div class="vset-row"><span class="vset-t">显示列</span><span class="vset-cols"></span></div>';
  pane.vset = vset;
  pane.el.appendChild(vset);

  // 设备下拉
  const sel = bar.querySelector('.devsel');
  pane.devsel = sel;
  sel.addEventListener('mousedown', (e) => {
    if (!connected) { e.preventDefault(); openView('device'); }
  });
  sel.addEventListener('change', () => {
    if (sel.value === '' || sel.value === 'manage') openView('device');
    sel.value = connected ? 'dev' : '';
  });

  // 工具条按钮
  bar.querySelectorAll('[data-act]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const act = btn.getAttribute('data-act');
      if (act === 'pause') {
        paused = !paused;
        syncPauseUi();
      } else if (act === 'clear') {
        clearRows();
      } else if (act === 'save') {
        exportCsv();
      } else if (act === 'recsave') {
        toggleRecord();
      } else if (act === 'rawsave') {
        toggleRawRecord();
      } else if (act === 'setting') {
        toggleViewSettings(pane);
      }
    });
  });
  syncPauseUi();
  syncRecUi();

  const chk = bar.querySelector('.classify');
  if (chk) {
    chk.addEventListener('change', () => {
      prefs.classify = chk.checked;
      savePrefs();
      for (const p of panes) {
        if (p.type === 'can' || p.type === 'j1939') {
          p.el.classList.toggle('classify', chk.checked);
          const c = p.el.querySelector('.classify');
          if (c) c.checked = chk.checked;
        }
      }
    });
  }

  buildTableHead(pane);
}

function updateDevSelect(pane) {
  if (!pane.devsel) return;
  const sel = pane.devsel;
  sel.innerHTML = '';
  const o = document.createElement('option');
  o.value = connected ? 'dev' : '';
  o.textContent = connected ? (connDesc || '已连接') : '请勾选设备';
  sel.appendChild(o);
  if (connected) {
    const o2 = document.createElement('option');
    o2.value = 'manage';
    o2.textContent = '设备管理…';
    sel.appendChild(o2);
  }
  sel.value = connected ? 'dev' : '';
}

// ---------------- 行分发与渲染 ----------------
function canTypeLabel(r) {
  if (r.kind === 'isotp') return 'ISO-TP';
  if (r.kind === 'kline') return 'K线';
  if (r.kind === 'err') return '错误';
  if (r.kind === 'warn') return '告警';
  return r.ftype === 'EXT' ? '扩展帧' : '标准帧';
}

function canTypeClass(r) {
  if (r.kind === 'isotp') return 't-isotp';
  if (r.kind === 'kline') return 't-kline';
  if (r.kind === 'err') return 't-err';
  if (r.kind === 'warn') return 't-warn';
  return r.ftype === 'EXT' ? 't-ext' : '';
}

function paneAccepts(pane, r) {
  if (pane.type === 'can') {
    if (r.kind === 'can' || r.kind === 'isotp' || r.kind === 'kline' || r.kind === 'warn') return true;
    return r.kind === 'err' && $('chkShowErr').checked;
  }
  if (pane.type === 'j1939') return r.kind === 'j1939';
  return false;
}

function paneMatches(pane, r) {
  const f = pane.filters || {};
  const lc = (s) => (s || '').toLowerCase();
  if (f.id && !lc(r.id).includes(lc(f.id))) return false;
  if (f.ch && (r.ch || '') !== f.ch) return false;
  if (f.data && !lc(r.data).includes(lc(f.data))) return false;
  if (f.time && !fmtTimeFor(r).includes(f.time.trim())) return false;
  if (f.len && String(r.len) !== f.len.trim()) return false;
  if (f.ftype && (r.kind === 'err' ? 'ERR' : r.ftype) !== f.ftype) return false;
  if (f.dir && r.dir !== f.dir) return false;
  if (f.note && !lc(r.note).includes(lc(f.note))) return false;
  return true;
}

/// 一行 → 各列单元格（按列 key 组织，渲染时只取可见列）。
function rowCells(pane, r) {
  const periodTxt = (r.period === null || r.period === undefined) ? '' : (r.period + ' ms');
  const timeTxt = fmtTimeFor(r);
  if (pane.type === 'can') {
    const dirCls = r.dir === 'Tx' ? 'c-tx' : (r.dir === 'Rx' ? 'c-rx' : '');
    return {
      seq: '<td>' + r.seq + '</td>',
      time: '<td>' + timeTxt + '</td>',
      ch: '<td>' + esc(r.ch || '') + '</td>',
      id: '<td>' + esc(r.id || '') + '</td>',
      type: '<td class="' + canTypeClass(r) + '">' + canTypeLabel(r) + '</td>',
      dir: '<td class="' + dirCls + '">' + esc(r.dir || '') + '</td>',
      len: '<td>' + (r.len || '') + '</td>',
      data: '<td class="c-data">' + esc(r.data || '') + '</td>',
      period: '<td>' + periodTxt + '</td>',
    };
  }
  const isDm = r.kind === 'j1939' && /^(DM1|DM2)/.test(r.note || '');
  return {
    seq: '<td>' + r.seq + '</td>',
    id: '<td class="c-ext">' + esc(r.id || '') + '</td>',
    time: '<td>' + timeTxt + '</td>',
    note: '<td' + (isDm ? ' class="c-dm1"' : '') + ' title="' + esc(r.note || '') + '">' + esc(r.note || '') + '</td>',
    len: '<td>' + (r.len || '') + '</td>',
    data: '<td class="c-data">' + esc(r.data || '') + '</td>',
    period: '<td>' + periodTxt + '</td>',
  };
}

function renderRowFor(pane, r) {
  const tr = document.createElement('tr');
  tr.dataset.seq = r.seq; // 右键菜单按 seq 找回行对象
  if (pane.type === 'can') {
    tr.className = 'r-' + r.kind; // r-can / r-isotp / r-kline / r-err / r-warn（分类显示底色用）
  } else {
    const isDm = r.kind === 'j1939' && /^(DM1|DM2)/.test(r.note || '');
    tr.className = isDm ? 'r-j1939 r-dm1' : 'r-j1939';
  }
  const cells = rowCells(pane, r);
  tr.innerHTML = (pane.colKeys || []).map((k) => cells[k] || '<td></td>').join('');
  return tr;
}

function rebuildPane(pane) {
  if (!pane.tbody) return;
  pane.tbody.innerHTML = '';
  const frag = document.createDocumentFragment();
  for (const r of rows) {
    if (!paneAccepts(pane, r)) continue;
    if (!paneMatches(pane, r)) continue;
    frag.appendChild(renderRowFor(pane, r));
  }
  pane.tbody.appendChild(frag);
  while (pane.tbody.children.length > MAX_DOM) pane.tbody.removeChild(pane.tbody.firstChild);
  if (pane.body) pane.body.scrollTop = pane.body.scrollHeight;
}

function addRows(list, isLocal) {
  if (!list || !list.length) return;
  for (const raw of list) {
    const r = Object.assign({}, raw);
    r.seq = ++seq;
    // 时间辅助量：周期 = 同一「通道+帧ID+类型」相邻两帧间隔；增量 = 与上一行（任意帧）间隔
    if (firstRowT === null) firstRowT = r.t;
    const pkey = (r.ch || '') + '|' + (r.id || '') + '|' + r.kind;
    const prev = periodMap.get(pkey);
    r.period = (prev === undefined) ? null : (r.t - prev);
    periodMap.set(pkey, r.t);
    r.delta = (lastRowT === null) ? null : (r.t - lastRowT);
    lastRowT = r.t;
    rows.push(r);

    for (const p of panes) {
      if (!p.tbody) continue;
      if (!paneAccepts(p, r)) continue;
      if (!paneMatches(p, r)) continue;
      if (!isLocal && paused) continue;
      p.tbody.appendChild(renderRowFor(p, r));
      while (p.tbody.children.length > MAX_DOM) p.tbody.removeChild(p.tbody.firstChild);
      if (p.body && !paused) p.body.scrollTop = p.body.scrollHeight;
    }
  }
  if (rows.length > MAX_ROWS) rows.splice(0, rows.length - MAX_ROWS);
}

function clearRows() {
  rows = [];
  seq = 0;
  firstRowT = null;
  lastRowT = null;
  periodMap.clear();
  for (const p of panes) {
    if (p.tbody) p.tbody.innerHTML = '';
  }
}

function exportCsv() {
  const head = '序号,时间(s),通道,帧ID,类型,方向,长度,数据,解析\n';
  const body = rows.map((r) => [r.seq, fmtTime(r.t), r.ch || '', r.id || '', r.ftype || '', r.dir || '', r.len || '', r.data || '', (r.note || '').replace(/"/g, '""')]
    .map((x) => '"' + x + '"').join(',')).join('\n');
  const blob = new Blob(['\ufeff' + head + body], { type: 'text/csv;charset=utf-8' });
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = 'arcticfarmer-' + new Date().toISOString().replace(/[:.]/g, '-') + '.csv';
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

// ---------------- 实时保存（后端流式写 CSV） ----------------
async function toggleRecord() {
  if (!hasTauri) { toast('预览模式不能实时保存'); return; }
  if (recording) {
    try {
      const n = await invoke('record_stop');
      recording = '';
      recLines = 0;
      toast('实时保存已停止，共写入 ' + n + ' 行');
    } catch (e) {
      toast(String(e));
    }
    syncRecUi();
    return;
  }
  const def = 'arcticfarmer-' + new Date().toISOString().replace(/[:.]/g, '-') + '.csv';
  const input = prompt('实时保存到 CSV 文件（同名会被覆盖）：', def);
  if (input === null) return;
  const path = input.trim();
  if (!path) { toast('保存路径不能为空'); return; }
  try {
    const used = await invoke('record_start', { path });
    recording = used;
    recLines = 0;
    toast('开始实时保存：' + used);
  } catch (e) {
    toast(String(e));
  }
  syncRecUi();
}

/// 录制原始 SLIP 字节流（给「文件回放」用；串口 / TCP 数据源才有效）。
async function toggleRawRecord() {
  if (!hasTauri) { toast('预览模式不能录制原始流'); return; }
  if (rawRecording) {
    try {
      const n = await invoke('raw_stop');
      rawRecording = '';
      rawBytes = 0;
      toast('原始流录制已停止，共写入 ' + n + ' 字节（可用「文件回放」打开）');
    } catch (e) {
      toast(String(e));
    }
    syncRecUi();
    return;
  }
  const def = 'arcticfarmer-raw-' + new Date().toISOString().replace(/[:.]/g, '-') + '.bin';
  const input = prompt('录制原始 SLIP 字节流到文件（同名会被覆盖；VCI 兼容卡数据源不录）：', def);
  if (input === null) return;
  const path = input.trim();
  if (!path) { toast('保存路径不能为空'); return; }
  try {
    const used = await invoke('raw_start', { path });
    rawRecording = used;
    rawBytes = 0;
    toast('开始录制原始流：' + used);
  } catch (e) {
    toast(String(e));
  }
  syncRecUi();
}

/// 所有 CAN 视图的「实时保存 / 原始流」按钮状态保持一致。
function syncRecUi() {
  for (const p of panes) {
    if (p.type !== 'can') continue;
    const b = p.el.querySelector('[data-act="recsave"]');
    if (b) {
      b.textContent = recording ? '停止保存' : '实时保存';
      b.classList.toggle('on', !!recording);
      b.title = recording
        ? ('正在保存到 ' + recording + '（' + recLines + ' 行）· 点击停止')
        : '把之后的每一行追加写入 CSV';
    }
    const rb = p.el.querySelector('[data-act="rawsave"]');
    if (rb) {
      rb.textContent = rawRecording ? '停止原始流' : '原始流';
      rb.classList.toggle('on', !!rawRecording);
      rb.title = rawRecording
        ? ('正在录制原始字节到 ' + rawRecording + '（' + rawBytes + ' 字节）· 点击停止')
        : '录制原始 SLIP 字节流（.bin，可给「文件回放」用）';
    }
  }
}

// ---------------- 连接状态 / 统计 ----------------
// 帧率：每秒用 (rx 增量 / 时间增量) 算一次
let rateWin = { t: 0, rx: 0, fps: 0 };
function updateRate(rx) {
  const now = performance.now();
  if (!rateWin.t) { rateWin.t = now; rateWin.rx = rx; return; }
  const dt = now - rateWin.t;
  if (dt >= 1000) {
    rateWin.fps = Math.round((rx - rateWin.rx) * 1000 / dt);
    rateWin.t = now;
    rateWin.rx = rx;
    setText($('stRate'), String(rateWin.fps));
  }
}

function updateConnUI(conn, desc) {
  connected = !!conn;
  connDesc = desc || '';
  const sb = $('sbConn');
  if (sb) {
    sb.textContent = conn ? '已连接: ' + connDesc : '未连接';
    sb.classList.toggle('on', !!conn);
  }
  for (const p of panes) {
    updateDevSelect(p);
    if (p.type === 'device' && p.statusEl) {
      p.statusEl.textContent = conn ? '已连接: ' + connDesc : '未连接';
    }
  }
}

function setStats(res) {
  $('stRx').textContent = res.rx;
  $('stTx').textContent = res.tx;
  $('stErr').textContent = res.err;
  updateRate(res.rx);
  for (const p of panes) {
    if (p.type === 'device' && p.adcEl) {
      if (res.adc && res.adc.length >= 3) {
        const vbat = (res.adc[0] * 110 / 10 / 1000).toFixed(2);
        const p1 = (res.adc[1] / 1000).toFixed(2);
        const p2 = (res.adc[2] / 1000).toFixed(2);
        p.adcEl.textContent = 'VBAT ' + vbat + 'V · CH1 ' + p1 + 'V · CH2 ' + p2 + 'V';
      } else {
        p.adcEl.textContent = '—';
      }
    }
    if (p.type === 'dash') updateDashPane(p);
    if (p.type === 'diag') updateDiagLive(p);
    if (p.type === 'device') syncDeviceExtras(p, res);
    if (p.type === 'dtc' && p.reqEl) {
      setText(p.reqEl, res.udsBusy
        ? ((res.udsSending ? '发送中 ' : '等待应答 ') + (res.udsWaitMs || 0) + ' ms')
        : '');
    }
  }
}

// ---------------- 轮询 ----------------
async function doPoll() {
  if (!hasTauri || polling) return;
  polling = true;
  try {
    const res = await invoke('poll');
    lastStats = res;
    // 实时保存 / 原始流录制状态（后端出错会自动停，这里跟着回显）
    const rec = res.recording || '';
    const recN = res.recLines || 0;
    const rawPath = res.rawRecording || '';
    const rawN = res.rawBytes || 0;
    if (rec !== recording || recN !== recLines || rawPath !== rawRecording || rawN !== rawBytes) {
      recording = rec;
      recLines = recN;
      rawRecording = rawPath;
      rawBytes = rawN;
      syncRecUi();
    }
    if (res.connected !== connected) {
      updateConnUI(res.connected, res.conn);
    } else if (res.connected && res.conn && res.conn !== connDesc) {
      updateConnUI(true, res.conn);
    }
    if (res.rows && res.rows.length) addRows(res.rows);

    // 仪表快照
    const dsig = JSON.stringify(res.dash || null);
    if (dsig !== dashSig) {
      dashSig = dsig;
      dashState = res.dash || null;
    }

    // 一键诊断快照
    const csig = JSON.stringify(res.check || null);
    if (csig !== checkSig) {
      checkSig = csig;
      checkState = res.check || null;
      for (const p of panes) if (p.type === 'dtc') renderCheck(p);
    }

    // 周期发送列表
    const psig = JSON.stringify(res.periodic || []);
    if (psig !== periodicSig) {
      periodicSig = psig;
      periodicState = res.periodic || [];
      for (const p of panes) if (p.type === 'send') renderPeriodic(p);
    }

    // 版本信息扫描（诊断功能视图）
    const vers = res.versions || [];
    const vscan = (res.verScan === undefined) ? null : res.verScan;
    const vsig = JSON.stringify([vers, vscan]);
    if (vsig !== verSig) {
      verSig = vsig;
      verState = vers;
      verScan = vscan;
      for (const p of panes) if (p.type === 'diag') renderVersions(p);
    }

    // DID 数据流监控（有变化高亮时用 300 ms 粒度重算，用来让高亮自动淡出）
    const dids = res.dids || [];
    const nowMs = res.nowMs || 0;
    const anyHl = dids.some((d) => d.changedAt && nowMs - d.changedAt < 1500);
    const didsSig = JSON.stringify(dids) + (anyHl ? '|' + Math.floor(nowMs / 300) : '');
    if (didsSig !== didSig) {
      didSig = didsSig;
      didState = dids;
      for (const p of panes) if (p.type === 'dids') renderDidPane(p);
    }

    setStats(res);

    const list = res.dtc || [];
    const sig = JSON.stringify([list, res.dtcAt || 0, res.dtcAvailability || 0]);
    if (sig !== dtcSig) {
      dtcSig = sig;
      dtcState = { list, at: res.dtcAt || 0, avail: res.dtcAvailability || 0 };
      for (const p of panes) if (p.type === 'dtc') renderDtcPane(p);
    }

    // J1939 DM1/DM2 故障汇总
    const faults = res.faults || [];
    const fsig = JSON.stringify(faults);
    if (fsig !== faultSig) {
      faultSig = fsig;
      faultState = faults;
      for (const p of panes) if (p.type === 'faults') renderFaultsPane(p);
    }

    // 设备列表（多设备）
    const dvsig = JSON.stringify(res.devs || []);
    if (dvsig !== devsSig) {
      devsSig = dvsig;
      for (const p of panes) if (p.type === 'device') renderDevList(p);
    }
  } catch (e) {
    console.error(e);
  } finally {
    polling = false;
  }
}

// ---------------- 设备管理视图 ----------------
const BPS_LIST = [
  ['10000', '10 kbps'], ['20000', '20 kbps'], ['50000', '50 kbps'], ['100000', '100 kbps'],
  ['125000', '125 kbps'], ['250000', '250 kbps (J1939)'], ['500000', '500 kbps'],
  ['800000', '800 kbps'], ['1000000', '1 Mbps'],
];

function fillBps(sel, def) {
  sel.innerHTML = '';
  for (const [v, t] of BPS_LIST) {
    const o = document.createElement('option');
    o.value = v;
    o.textContent = t;
    sel.appendChild(o);
  }
  sel.value = def;
}

function buildDevicePane(pane) {
  const body = document.createElement('div');
  body.className = 'pane-body form-body';
  body.innerHTML =
    '<div class="fgroup">' +
      '<div class="fgroup-title">数据源</div>' +
      '<div class="frow">' +
        '<label>类型</label>' +
        '<select class="pb-select ds-kind">' +
          '<option value="serial">串口</option>' +
          '<option value="vci">VCI 兼容卡（USB-CAN）</option>' +
          '<option value="tcp">TCP</option>' +
          '<option value="file">文件回放</option>' +
        '</select>' +
        '<span class="ds-s">' +
          '<select class="pb-select ds-port" style="min-width:88px"></select> ' +
          '<button class="pb-btn ds-refresh">刷新</button> ' +
          '<select class="pb-select ds-baud">' +
            '<option value="921600" selected>921600</option>' +
            '<option value="460800">460800</option>' +
            '<option value="230400">230400</option>' +
            '<option value="115200">115200</option>' +
          '</select>' +
        '</span>' +
        '<span class="ds-t hidden"><input class="tx w180 ds-addr" value="192.168.4.1:9000"></span>' +
        '<span class="ds-f hidden"><input class="tx w220 ds-path" placeholder="capture.bin"></span>' +
        '<span class="ds-vci hidden"><span class="fhint">需本机有 VCI 兼容驱动库（vci_dll.dll 或原名 ControlCAN.dll，放 exe 同目录或 vci/）；CAN1/CAN2 对应两个通道，J1939 / UDS 可用，无 ADC 与 K 线</span></span>' +
      '</div>' +
      '<div class="frow">' +
        '<button class="pb-btn ds-conn">连接</button>' +
        '<button class="pb-btn ds-disc">断开</button>' +
        '<span class="fhint">串口：USB-TTL 接 USART2（921600）；TCP：需先烧 ESP32 固件；回放：只看不发</span>' +
      '</div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">CAN 通道波特率</div>' +
      '<div class="frow"><label style="width:92px">CAN1 (J1939)</label><select class="pb-select bps1"></select> <button class="pb-btn bps1-set">设置</button></div>' +
      '<div class="frow"><label style="width:92px">CAN2 (CANEX)</label><select class="pb-select bps2"></select> <button class="pb-btn bps2-set">设置</button></div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">K 线（预留 · V1.4 U5 为 DNP）</div>' +
      '<div class="frow"><label style="width:92px">K 线波特率</label><select class="pb-select kbps"></select> <button class="pb-btn kbps-set">设置</button></div>' +
      '<div class="frow"><span class="fhint">U5（L9637D）不贴装，焊上收发器后这组设置才生效；固件默认 9600</span></div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">J1939 地址声明 / 维护</div>' +
      '<div class="frow">' +
        '<label>SA</label><input class="tx w60 c-sa" value="249">' +
        '<label>NAME</label><input class="tx w180 c-name" value="0102030405060708">' +
        '<button class="pb-btn c-claim">地址声明</button>' +
      '</div>' +
      '<div class="frow">' +
        '<button class="pb-btn d-ping">PING</button>' +
        '<button class="pb-btn d-reset">软件复位</button>' +
      '</div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">已连接设备（多设备）</div>' +
      '<div class="frow"><div class="dev-list"><span class="fhint">还没有设备 —— 选好数据源后点「连接」；可多次连接叠加多台，命令发给活动设备</span></div></div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">UDS 事务</div>' +
      '<div class="frow">' +
        '<label>超时 (ms)</label><input class="tx w60 u-timeout" value="1000">' +
        '<label>0x78 延长 (ms)</label><input class="tx w60 u-pending" value="5000">' +
        '<button class="pb-btn u-set">设置</button>' +
        '<span class="fhint">单次等待 ECU 应答的超时；收到 7F xx 78 后按延长值续等</span>' +
      '</div>' +
      '<div class="frow">' +
        '<label>P2 (ms)</label><input class="tx w60 u-p2" value="50">' +
        '<label>P2* (ms)</label><input class="tx w60 u-p2s" value="5000">' +
        '<button class="pb-btn u-p2set">设置</button>' +
        '<span class="fhint">时序告警阈值（超了只在报文表提示，不终止等待）</span>' +
      '</div>' +
      '<div class="frow">' +
        '<label>在线保活 (ms)</label><input class="tx w60 u-ka" value="0">' +
        '<button class="pb-btn u-kaset">设置</button>' +
        '<span class="fhint">0 = 关；空闲时按周期自动发 3E 00（扩展会话保持）</span>' +
      '</div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">ISO-TP 发送选项</div>' +
      '<div class="frow">' +
        '<label class="pb-chk"><input type="checkbox" class="it-ext"> 29 位寻址（0x18DAxxF1）</label>' +
        '<label>STmin 覆盖</label><input class="tx w60 it-stmin" placeholder="跟随 FC">' +
        '<label>填充</label><select class="pb-select it-fill"><option value="204">0xCC</option><option value="0">0x00</option></select>' +
        '<button class="pb-btn it-set">应用</button>' +
        '<span class="fhint">STmin 覆盖留空 = 跟随 ECU 流控帧；范围 0..127 ms</span>' +
      '</div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">DBC 信号库（可选）</div>' +
      '<div class="frow">' +
        '<input class="tx w280 dbc-path" placeholder="D:\\path\\to\\vehicle.dbc">' +
        '<button class="pb-btn dbc-load">加载</button>' +
        '<button class="pb-btn dbc-unload">卸载</button>' +
        '<span class="fhint dbc-info">未加载（加载后 J1939 解析列会追加信号值）</span>' +
      '</div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">状态</div>' +
      '<div class="frow"><span class="fhint d-status">未连接</span></div>' +
      '<div class="frow"><span class="fhint">ADC</span><span class="fhint d-adc">—</span></div>' +
    '</div>';
  pane.el.appendChild(body);

  pane.statusEl = body.querySelector('.d-status');
  pane.adcEl = body.querySelector('.d-adc');
  if (connected) pane.statusEl.textContent = '已连接: ' + connDesc;

  const q = (s) => body.querySelector(s);
  fillBps(q('.bps1'), '250000');
  fillBps(q('.bps2'), '250000');
  fillKbps(q('.kbps'), '9600');

  q('.ds-kind').addEventListener('change', () => {
    const k = q('.ds-kind').value;
    q('.ds-s').classList.toggle('hidden', k !== 'serial');
    q('.ds-t').classList.toggle('hidden', k !== 'tcp');
    q('.ds-f').classList.toggle('hidden', k !== 'file');
    q('.ds-vci').classList.toggle('hidden', k !== 'vci');
  });

  q('.ds-refresh').addEventListener('click', () => refreshPortsInto(pane));

  q('.ds-conn').addEventListener('click', async () => {
    const kind = q('.ds-kind').value;
    let target = '';
    let baud = 0;
    if (kind === 'serial') {
      target = q('.ds-port').value;
      baud = +q('.ds-baud').value || 921600;
    } else if (kind === 'tcp') {
      target = q('.ds-addr').value.trim();
    } else if (kind === 'vci') {
      target = '';
      baud = 0;
    } else {
      target = q('.ds-path').value.trim();
    }
    if (kind !== 'vci' && !target) { toast('请先填写数据源'); return; }
    try {
      const desc = await invoke('connect', { kind, target, baud });
      jsT0 = Date.now();
      updateConnUI(true, desc);
      closeView(pane);
    } catch (e) {
      toast(String(e));
    }
  });

  q('.ds-disc').addEventListener('click', async () => {
    try { await invoke('disconnect', { devId: null }); } catch (e) { /* ignore */ }
    updateConnUI(false, '');
  });

  q('.bps1-set').addEventListener('click', () => setBps(0, q('.bps1').value));
  q('.bps2-set').addEventListener('click', () => setBps(1, q('.bps2').value));
  q('.kbps-set').addEventListener('click', () => setKbps(+q('.kbps').value));

  q('.c-claim').addEventListener('click', async () => {
    const sa = parseInt(q('.c-sa').value, 10);
    if (Number.isNaN(sa) || sa < 0 || sa > 253) { toast('SA 必须是 0..253'); return; }
    const name = q('.c-name').value.trim();
    if (!/^[0-9a-fA-F]{16}$/.test(name)) { toast('NAME 必须是 16 位十六进制'); return; }
    try { await invoke('claim_address', { sa, name }); toast('已发送地址声明'); } catch (e) { toast(String(e)); }
  });

  q('.d-ping').addEventListener('click', async () => {
    try { await invoke('ping'); toast('已发送 PING'); } catch (e) { toast(String(e)); }
  });

  q('.d-reset').addEventListener('click', async () => {
    if (!confirm('软件复位会让链路断开几秒，继续吗？')) return;
    try { await invoke('reset'); toast('已发送复位'); } catch (e) { toast(String(e)); }
  });

  q('.u-set').addEventListener('click', async () => {
    const t0 = parseInt(q('.u-timeout').value, 10);
    const p0 = parseInt(q('.u-pending').value, 10);
    if (!Number.isFinite(t0) || t0 < 10 || !Number.isFinite(p0) || p0 < 50) {
      toast('超时至少 10 ms，0x78 延长至少 50 ms');
      return;
    }
    try {
      await invoke('set_uds_timeout', { timeoutMs: t0, pendingMs: p0 });
      toast('UDS 超时已设置：' + t0 + ' ms / 0x78 延长 ' + p0 + ' ms');
    } catch (e) {
      toast(String(e));
    }
  });

  q('.u-p2set').addEventListener('click', async () => {
    const p2 = parseInt(q('.u-p2').value, 10);
    const p2s = parseInt(q('.u-p2s').value, 10);
    if (!Number.isFinite(p2) || p2 < 1 || !Number.isFinite(p2s) || p2s < 10) {
      toast('P2 至少 1 ms，P2* 至少 10 ms');
      return;
    }
    try {
      await invoke('set_uds_p2', { p2Ms: p2, p2StarMs: p2s });
      toast('P2 / P2* 已设置：' + p2 + ' / ' + p2s + ' ms');
    } catch (e) {
      toast(String(e));
    }
  });

  q('.u-kaset').addEventListener('click', async () => {
    const ms = parseInt(q('.u-ka').value, 10);
    if (!Number.isFinite(ms) || ms < 0) { toast('保活周期填 0（关）或正整数 ms'); return; }
    try {
      await invoke('set_keepalive', { intervalMs: ms });
      toast(ms === 0 ? '已关闭 UDS 保活' : ('UDS 保活已开启：每 ' + ms + ' ms 发 3E 00'));
    } catch (e) {
      toast(String(e));
    }
  });

  q('.it-set').addEventListener('click', async () => {
    const ext = q('.it-ext').checked;
    const stRaw = q('.it-stmin').value.trim();
    let stmin = null;
    if (stRaw !== '') {
      const v = parseInt(stRaw, 10);
      if (!Number.isFinite(v) || v < 0 || v > 127) { toast('STmin 覆盖必须是 0..127，留空 = 跟随 ECU'); return; }
      stmin = v;
    }
    const fill = parseInt(q('.it-fill').value, 10) || 0;
    try {
      await invoke('set_isotp_opts', { extended: ext, stmin, fill });
      toast('ISO-TP 选项已应用：' + (ext ? '29 位' : '11 位') + ' / STmin ' + (stmin === null ? '跟随 FC' : stmin + ' ms') + ' / 填充 0x' + fill.toString(16).toUpperCase().padStart(2, '0'));
    } catch (e) {
      toast(String(e));
    }
  });

  q('.dbc-load').addEventListener('click', async () => {
    const path = q('.dbc-path').value.trim();
    if (!path) { toast('请填写 DBC 文件路径'); return; }
    try {
      const info = await invoke('load_dbc', { path });
      toast('已加载 DBC：' + info);
    } catch (e) {
      toast(String(e));
    }
  });
  q('.dbc-unload').addEventListener('click', async () => {
    try { await invoke('unload_dbc'); toast('已卸载 DBC'); } catch (e) { toast(String(e)); }
  });

  pane.devListEl = body.querySelector('.dev-list');
  pane.dbcInfoEl = body.querySelector('.dbc-info');
  renderDevList(pane);
  if (lastStats) syncDeviceExtras(pane, lastStats);
}

/// 同步设备管理页里由 `poll` 回传的值（DBC 摘要、ISO-TP 选项、P2、保活）。
function syncDeviceExtras(pane, res) {
  if (!pane.el) return;
  const q = (s) => pane.el.querySelector(s);
  if (pane.dbcInfoEl) setText(pane.dbcInfoEl, res.dbcInfo ? ('已加载：' + res.dbcInfo) : '未加载（加载后 J1939 解析列会追加信号值）');
  const ext = q('.it-ext');
  if (ext) ext.checked = !!res.isotpExtended;
  const st = q('.it-stmin');
  if (st && document.activeElement !== st) st.value = (res.isotpStmin === null || res.isotpStmin === undefined) ? '' : String(res.isotpStmin);
  const fill = q('.it-fill');
  if (fill) fill.value = String(res.isotpFill === 0 ? 0 : 204);
  const p2 = q('.u-p2');
  if (p2 && document.activeElement !== p2) p2.value = String(res.udsP2Ms || 50);
  const p2s = q('.u-p2s');
  if (p2s && document.activeElement !== p2s) p2s.value = String(res.udsP2StarMs || 5000);
  const ka = q('.u-ka');
  if (ka && document.activeElement !== ka) ka.value = String(res.keepaliveMs || 0);
  const out = q('.u-timeout');
  if (out && document.activeElement !== out) out.value = String(res.udsTimeoutMs || 1000);
  const pend = q('.u-pending');
  if (pend && document.activeElement !== pend) pend.value = String(res.udsPendingMs || 5000);
}

/// 渲染「已连接设备」列表（多设备）：设为活动 / 断开。
function renderDevList(pane) {
  const el = pane.devListEl;
  if (!el) return;
  const list = (lastStats && lastStats.devs) || [];
  if (!list.length) {
    el.innerHTML = '<span class="fhint">还没有设备 —— 选好数据源后点「连接」；可多次连接叠加多台，命令发给活动设备</span>';
    return;
  }
  el.innerHTML = '';
  list.forEach((d) => {
    const row = document.createElement('div');
    row.className = 'dev-item' + (d.active ? ' on' : '');
    row.innerHTML =
      '<span class="di-id">#' + d.id + (d.active ? ' ●' : '') + '</span>' +
      '<span class="di-desc">' + esc(d.desc) + '</span>' +
      (d.replay ? '<span class="fhint">回放</span>' : '') +
      (d.vci ? '<span class="fhint">VCI</span>' : '') +
      (d.active ? '' : '<button class="pb-btn di-use">设为活动</button>') +
      '<button class="pb-btn di-disc">断开</button>';
    const use = row.querySelector('.di-use');
    if (use) {
      use.addEventListener('click', () => invoke('select_device', { devId: d.id }).catch((e) => toast(String(e))));
    }
    row.querySelector('.di-disc').addEventListener('click', () => {
      invoke('disconnect', { devId: d.id }).catch((e) => toast(String(e)));
    });
    el.appendChild(row);
  });
}

async function refreshPortsInto(pane) {
  if (!hasTauri) return;
  try {
    const ports = await invoke('list_ports');
    const sel = pane.el.querySelector('.ds-port');
    if (!sel) return;
    sel.innerHTML = '';
    if (!ports.length) {
      const o = document.createElement('option');
      o.value = '';
      o.textContent = '（无串口）';
      sel.appendChild(o);
    } else {
      for (const p of ports) {
        const o = document.createElement('option');
        o.value = p;
        o.textContent = p;
        sel.appendChild(o);
      }
    }
  } catch (e) {
    console.error(e);
  }
}

async function setBps(bus, bps) {
  try {
    await invoke('set_can_bitrate', { bus, bps: +bps });
  } catch (e) {
    toast(String(e));
  }
}

// ---------------- K 线（预留） ----------------
const KLINE_BPS_LIST = [
  ['4800', '4800'], ['9600', '9600'],
  ['10400', '10400 (KWP2000)'], ['38400', '38400'],
  ['57600', '57600'], ['115200', '115200'],
];

function fillKbps(sel, def) {
  sel.innerHTML = '';
  for (const [v, t] of KLINE_BPS_LIST) {
    const o = document.createElement('option');
    o.value = v;
    o.textContent = t;
    sel.appendChild(o);
  }
  sel.value = def;
}

async function setKbps(bps) {
  try {
    await invoke('set_kline_baud', { bps: +bps });
    toast('已设置 K 线波特率 ' + bps);
  } catch (e) {
    toast(String(e));
  }
}

// ---------------- 发送数据视图 ----------------
let sendHistory = [];

function buildSendPane(pane) {
  const body = document.createElement('div');
  body.className = 'pane-body form-body';
  body.innerHTML =
    '<div class="fgroup">' +
      '<div class="fgroup-title">发送 CAN 帧</div>' +
      '<div class="frow">' +
        '<label>总线</label>' +
        '<select class="pb-select s-bus"><option value="0">CAN1</option><option value="1">CAN2</option></select>' +
        '<label class="pb-chk"><input type="checkbox" class="s-ext"> 扩展帧</label>' +
        '<label>帧ID</label><input class="tx w90 s-id" value="7DF">' +
      '</div>' +
      '<div class="frow">' +
        '<label>数据</label><input class="tx w220 s-data" placeholder="02 01 00">' +
        '<button class="pb-btn s-send">发送</button>' +
      '</div>' +
      '<div class="frow">' +
        '<button class="pb-btn s-p-uds">UDS 10 01</button>' +
        '<button class="pb-btn s-p-j1939">J1939 请求</button>' +
        '<span class="fhint s-hint"></span>' +
      '</div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">定时发送（周期帧）</div>' +
      '<div class="frow">' +
        '<label>总线</label>' +
        '<select class="pb-select p-bus"><option value="0">CAN1</option><option value="1">CAN2</option></select>' +
        '<label class="pb-chk"><input type="checkbox" class="p-ext"> 扩展帧</label>' +
        '<label>帧ID</label><input class="tx w90 p-id" value="7DF">' +
      '</div>' +
      '<div class="frow">' +
        '<label>数据</label><input class="tx w180 p-data" placeholder="02 01 00">' +
        '<label>周期</label><input class="tx w60 p-ms" value="100"> ms' +
        '<label>次数</label><input class="tx w60 p-count" value="-1">' +
        '<label class="pb-chk"><input type="checkbox" class="p-failcont"> 失败后继续重试</label>' +
        '<button class="pb-btn p-add">添加到定时</button>' +
      '</div>' +
      '<div class="frow"><span class="fhint">次数 -1 = 一直发；最小周期 20 ms；每条一次 poll 最多发一帧（不补发）；不勾「失败后继续」则发送失败即停用该条</span></div>' +
      '<div class="p-list"></div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">发送 K 线（预留 · 需焊 U5）</div>' +
      '<div class="frow">' +
        '<label>数据</label><input class="tx w220 k-data" placeholder="68 6A F1 01 00">' +
        '<button class="pb-btn k-send">发送</button>' +
        '<span class="fhint">最多 64 字节；V1.4 上 U5（L9637D）为 DNP，无物理波形</span>' +
      '</div>' +
    '</div>' +
    '<div class="fgroup">' +
      '<div class="fgroup-title">最近发送（点击回填）</div>' +
      '<div class="s-history"></div>' +
    '</div>';
  pane.el.appendChild(body);

  const q = (s) => body.querySelector(s);

  q('.s-send').addEventListener('click', () => sendCanFromPane(pane));
  q('.s-data').addEventListener('keydown', (e) => { if (e.key === 'Enter') sendCanFromPane(pane); });
  q('.s-id').addEventListener('keydown', (e) => { if (e.key === 'Enter') sendCanFromPane(pane); });

  q('.s-p-uds').addEventListener('click', () => {
    q('.s-bus').value = '0'; q('.s-ext').checked = false; q('.s-id').value = '7DF'; q('.s-data').value = '02 01 00';
  });
  q('.s-p-j1939').addEventListener('click', () => {
    q('.s-bus').value = '0'; q('.s-ext').checked = true; q('.s-id').value = '18EAFFF9'; q('.s-data').value = '00 EE 00';
  });

  q('.k-send').addEventListener('click', () => sendKlineFromPane(pane));
  q('.k-data').addEventListener('keydown', (e) => { if (e.key === 'Enter') sendKlineFromPane(pane); });

  q('.p-add').addEventListener('click', async () => {
    const bus = +q('.p-bus').value;
    const ext = q('.p-ext').checked;
    const idText = q('.p-id').value.trim().replace(/^0x/i, '');
    if (!/^[0-9a-fA-F]+$/.test(idText)) { toast('帧 ID 不是合法十六进制'); return; }
    const id = parseInt(idText, 16);
    const ms = parseInt(q('.p-ms').value, 10);
    let count = parseInt(q('.p-count').value, 10);
    if (Number.isNaN(count)) count = -1;
    try {
      await invoke('periodic_add', {
        bus, id, ext, data: q('.p-data').value, intervalMs: ms, count,
        failContinue: q('.p-failcont').checked,
      });
    } catch (e) {
      toast(String(e));
    }
  });

  pane.plist = body.querySelector('.p-list');
  renderPeriodic(pane);
  renderSendHistory(pane);
}

// ---------------- 定时发送列表 ----------------
let periodicState = [];
let periodicSig = '';

function renderPeriodic(pane) {
  const el = pane.plist;
  if (!el) return;
  if (!periodicState.length) {
    el.innerHTML = '<div class="fhint" style="padding:4px 10px">还没有定时发送 —— 填好帧与周期后点「添加到定时」</div>';
    return;
  }
  el.innerHTML = '';
  periodicState.forEach((it) => {
    const row = document.createElement('div');
    row.className = 'p-item' + (it.enabled ? ' on' : '');
    const rem = it.remaining == null ? '∞' : it.remaining;
    row.innerHTML =
      '<span class="pi-id">#' + it.id + '</span>' +
      '<span class="pi-ch">' + (it.bus === 0 ? 'CAN1' : 'CAN2') + '</span>' +
      '<span class="pi-frame">' + esc(it.canId) + (it.ext ? ' EXT' : ' STD') + '</span>' +
      '<span class="pi-data">' + esc(it.data || '') + '</span>' +
      '<span class="pi-ms">' + it.intervalMs + ' ms</span>' +
      '<span class="pi-cnt">已发 ' + it.sent + ' / ' + rem + '</span>' +
      '<span class="pi-cnt">' + (it.continueOnFail ? '失败续发' : '失败即停') + '</span>' +
      '<button class="pb-btn pi-toggle">' + (it.enabled ? '停止' : '启动') + '</button>' +
      '<button class="pb-btn pi-del">删除</button>';
    row.querySelector('.pi-toggle').addEventListener('click', () => {
      invoke('periodic_toggle', { id: it.id, enabled: !it.enabled }).catch((e) => toast(String(e)));
    });
    row.querySelector('.pi-del').addEventListener('click', () => {
      invoke('periodic_remove', { id: it.id }).catch((e) => toast(String(e)));
    });
    el.appendChild(row);
  });
}

async function sendKlineFromPane(pane) {
  const q = (s) => pane.el.querySelector(s);
  const dataStr = q('.k-data').value;
  const bytes = parseHexLocal(dataStr);
  if (!bytes.length) { toast('K 线数据不能为空'); return; }
  if (bytes.length > 64) { toast('K 线单帧最多 64 字节'); return; }
  if (bytes.some((b) => Number.isNaN(b))) { toast('数据里有非法十六进制字符'); return; }
  try {
    await invoke('send_kline', { data: dataStr });
  } catch (e) {
    toast(String(e));
    return;
  }
  const hex = bytes.map((b) => b.toString(16).toUpperCase().padStart(2, '0')).join(' ');
  addRows([{
    t: Date.now() - jsT0,
    kind: 'kline',
    ch: 'K线',
    id: '',
    ftype: 'KLINE',
    dir: 'Tx',
    len: bytes.length,
    data: hex,
    note: 'K 线发送',
  }], true);
}

async function sendCanFromPane(pane) {
  const q = (s) => pane.el.querySelector(s);
  const bus = +q('.s-bus').value;
  const ext = q('.s-ext').checked;
  const idText = q('.s-id').value.trim().replace(/^0x/i, '');
  if (!/^[0-9a-fA-F]+$/.test(idText)) { toast('帧 ID 不是合法十六进制'); return; }
  const id = parseInt(idText, 16);
  const max = ext ? 0x1FFFFFFF : 0x7FF;
  if (id > max) { toast((ext ? '扩展' : '标准') + '帧 ID 超出范围：最大 0x' + max.toString(16).toUpperCase()); return; }
  const dataStr = q('.s-data').value;
  const bytes = parseHexLocal(dataStr);
  if (bytes.length > 8) { toast('CAN 数据最多 8 字节'); return; }
  if (bytes.some((b) => Number.isNaN(b))) { toast('数据里有非法十六进制字符'); return; }

  try {
    await invoke('send_can', { bus, id, ext, data: dataStr });
  } catch (e) {
    toast(String(e));
    return;
  }
  const hex = bytes.map((b) => b.toString(16).toUpperCase().padStart(2, '0')).join(' ');
  addRows([{
    t: Date.now() - jsT0,
    kind: 'can',
    ch: bus === 0 ? 'CAN1' : 'CAN2',
    id: '0x' + id.toString(16).toUpperCase(),
    ftype: ext ? 'EXT' : 'STD',
    dir: 'Tx',
    len: bytes.length,
    data: hex,
    note: '',
  }], true);

  sendHistory.unshift({ bus, id: idText.toUpperCase(), ext, data: dataStr });
  sendHistory.length = Math.min(sendHistory.length, 8);
  renderSendHistory(pane);
}

function renderSendHistory(pane) {
  const el = pane.el.querySelector('.s-history');
  if (!el) return;
  if (!sendHistory.length) {
    el.innerHTML = '<div class="fhint" style="padding:6px 10px">还没有发送过</div>';
    return;
  }
  el.innerHTML = '';
  sendHistory.forEach((h) => {
    const d = document.createElement('div');
    d.className = 'hitem';
    d.textContent = (h.bus === 0 ? 'CAN1' : 'CAN2') + '  0x' + h.id + (h.ext ? ' (EXT)' : ' (STD)') + '   ' + h.data;
    d.addEventListener('click', () => {
      const q = (s) => pane.el.querySelector(s);
      q('.s-bus').value = String(h.bus);
      q('.s-ext').checked = h.ext;
      q('.s-id').value = h.id;
      q('.s-data').value = h.data;
    });
    el.appendChild(d);
  });
}

// ---------------- 仪表视图（HUD 风格） ----------------
// 灵感来自农机驾驶室仪表：中间大圆转速表，旁边卡片（车速 / 水温 / 油压 /
// 油耗 / 小时计 / 电压），顶部一排 DM1 故障灯 + 故障条数。
const GaugeRpmMax = 6000;

function dashCardHtml(key, label, unit) {
  return '<div class="dcard" data-k="' + key + '">' +
    '<div class="dc-label">' + label + '</div>' +
    '<div class="dc-val">—</div>' +
    '<div class="dc-unit">' + unit + '</div>' +
    '</div>';
}

function buildDashPane(pane) {
  const body = document.createElement('div');
  body.className = 'pane-body dash-body';
  body.innerHTML =
    '<div class="dash-lamps">' +
      '<span class="lamp" data-l="0"><i></i>MIL</span>' +
      '<span class="lamp" data-l="1"><i></i>停机灯</span>' +
      '<span class="lamp" data-l="2"><i></i>警告灯</span>' +
      '<span class="lamp" data-l="3"><i></i>保护灯</span>' +
      '<span class="dash-faults">DM1 —</span>' +
      '<span class="dash-age">等待 J1939 数据</span>' +
    '</div>' +
    '<div class="dash-main">' +
      '<div class="gauge">' +
        // 240° 弧（150° → 390°），pathLength=100 便于用 dasharray 控制进度
        '<svg viewBox="0 0 200 150">' +
          '<path class="g-bg" d="M 32.5 139 A 78 78 0 1 1 167.5 139" pathLength="100"/>' +
          '<path class="g-fg" d="M 32.5 139 A 78 78 0 1 1 167.5 139" pathLength="100" stroke-dasharray="0 100"/>' +
        '</svg>' +
        '<div class="g-val">—</div>' +
        '<div class="g-unit">r / min</div>' +
      '</div>' +
      '<div class="cards">' +
        dashCardHtml('speed', '车速', 'km/h') +
        dashCardHtml('coolant', '冷却液温度', '°C') +
        dashCardHtml('oilPress', '机油压力', 'kPa') +
        dashCardHtml('fuelRate', '燃油消耗', 'L/h') +
        dashCardHtml('hours', '发动机小时', 'h') +
        dashCardHtml('vbat', '电池电压', 'V') +
      '</div>' +
    '</div>' +
    '<div class="kline-res">' +
      '<div class="kr-title">K 线 ECU 数据 <span class="kr-tag">预留</span></div>' +
      '<div class="kr-body">' +
        '<span class="kr-line">波特率 <b class="kr-baud">9600</b></span>' +
        '<span class="kr-line">已收 <b class="kr-count">0</b> 帧</span>' +
        '<span class="kr-last">—</span>' +
      '</div>' +
      '<div class="fhint">KWP2000 / KWP1281 数据流（转速 / 水温等）待接入；V1.4 上 U5 是 DNP，焊上收发器后可用</div>' +
    '</div>';
  pane.el.appendChild(body);
  updateDashPane(pane);
}

function updateDashPane(pane) {
  const d = dashState || {};
  const q = (s) => pane.el.querySelector(s);

  // 转速表
  const rpm = d.rpm == null ? null : d.rpm;
  const pct = rpm == null ? 0 : Math.max(0, Math.min(1, rpm / GaugeRpmMax));
  const fg = q('.g-fg');
  if (fg) fg.setAttribute('stroke-dasharray', (pct * 100).toFixed(1) + ' 100');
  setText(q('.g-val'), rpm == null ? '—' : String(Math.round(rpm)));

  // 数值卡片
  const adc = lastStats && lastStats.adc;
  const vbat = adc && adc.length >= 3 ? (adc[0] * 11 / 1000).toFixed(1) : null;
  const vals = {
    speed: d.speed == null ? '—' : d.speed.toFixed(1),
    coolant: d.coolant == null ? '—' : d.coolant.toFixed(0),
    oilPress: d.oilPress == null ? '—' : d.oilPress.toFixed(0),
    fuelRate: d.fuelRate == null ? '—' : d.fuelRate.toFixed(1),
    hours: d.hours == null ? '—' : d.hours.toFixed(1),
    vbat: vbat == null ? '—' : vbat,
  };
  for (const k in vals) {
    const card = q('.dcard[data-k="' + k + '"]');
    if (card) setText(card.querySelector('.dc-val'), vals[k]);
  }

  // 冷却液温度着色（公开阈值：>105 °C 降扭，>110 °C 报 FMI 0 高）
  const cc = q('.dcard[data-k="coolant"]');
  if (cc) {
    const c = d.coolant;
    cc.classList.toggle('warm', c != null && c > 105 && c <= 110);
    cc.classList.toggle('hot', c != null && c > 110);
  }

  // DM1 灯与故障条数
  const lamps = d.lamps || null;
  for (let i = 0; i < 4; i++) {
    const el = q('.lamp[data-l="' + i + '"]');
    if (el) el.classList.toggle('on', !!(lamps && lamps[i]));
  }
  setText(q('.dash-faults'), d.at ? ('DM1 故障 ' + (d.faults || 0) + ' 条') : 'DM1 —');
  setText(q('.dash-age'), d.at ? ('更新 ' + (d.at / 1000).toFixed(1) + ' s') : '等待 J1939 数据');

  // K 线预留区
  const kbaud = lastStats && lastStats.klineBaud ? lastStats.klineBaud : 9600;
  setText(q('.kr-baud'), String(kbaud));
  setText(q('.kr-count'), String(d.klineCount || 0));
  setText(q('.kr-last'), d.klineLast ? ('最近帧 ' + d.klineLast) : '尚未收到 K 线数据');
}

// ---------------- UDS 诊断视图 ----------------
function buildDtcPane(pane) {
  const bar = document.createElement('div');
  bar.className = 'pane-bar';
  bar.innerHTML =
    '<button class="pb-btn d-check">一键诊断</button>' +
    '<span class="bar-sep"></span>' +
    '<button class="pb-btn d-def">默认会话</button>' +
    '<button class="pb-btn d-ext">扩展会话</button>' +
    '<button class="pb-btn d-read">读故障码</button>' +
    '<button class="pb-btn d-clear">清故障码</button>' +
    '<select class="pb-select d-svc">' +
      '<option value="">常用服务…</option>' +
      '<option value="session_default">10 01 默认会话</option>' +
      '<option value="session_extended">10 03 扩展会话</option>' +
      '<option value="session_programming">10 02 编程会话</option>' +
      '<option value="reset_soft">11 03 ECU 软复位</option>' +
      '<option value="reset_hard">11 01 ECU 硬复位</option>' +
      '<option value="reset_keyoff">11 02 点火开关复位</option>' +
      '<option value="read_dtc">19 02 FF 读故障码</option>' +
      '<option value="clear_dtc">14 FF FF FF 清故障码</option>' +
      '<option value="security_seed">27 01 请求种子</option>' +
      '<option value="tester_present">3E 00 在线保持</option>' +
    '</select>' +
    '<span class="bar-sep"></span>' +
    '<label>DID</label><input class="tx w60 d-did" value="F190">' +
    '<button class="pb-btn d-didread">读 DID</button>' +
    '<span class="bar-sep"></span>' +
    '<label>原始</label><input class="tx w180 d-raw" placeholder="22 F1 90">' +
    '<button class="pb-btn d-rawsend">发送</button>' +
    '<span class="fhint d-req"></span>' +
    '<span class="fhint d-meta">尚未读取</span>';
  pane.el.appendChild(bar);

  const body = document.createElement('div');
  body.className = 'pane-body';
  const chkPanel = document.createElement('div');
  chkPanel.className = 'chk-panel';
  body.appendChild(chkPanel);
  const table = document.createElement('table');
  table.className = 'grid';
  table.innerHTML =
    '<colgroup><col style="width:46px"><col style="width:112px"><col style="width:66px"><col></colgroup>' +
    '<thead><tr class="hrow"><th>序号</th><th>DTC</th><th>状态</th><th>状态位说明</th></tr></thead>' +
    '<tbody></tbody>';
  body.appendChild(table);
  pane.el.appendChild(body);
  pane.dtcBody = table.querySelector('tbody');
  pane.dtcMeta = bar.querySelector('.d-meta');
  pane.reqEl = bar.querySelector('.d-req');
  pane.checkEl = chkPanel;

  const uds = (kind, arg) => invoke('uds_request', { kind, arg: arg || 0 }).catch((e) => toast(String(e)));

  bar.querySelector('.d-check').addEventListener('click', async () => {
    try {
      await invoke('checkup_start');
    } catch (e) {
      toast(String(e));
    }
  });
  bar.querySelector('.d-def').addEventListener('click', () => uds('session_default', 0));
  bar.querySelector('.d-ext').addEventListener('click', () => uds('session_extended', 0));
  bar.querySelector('.d-read').addEventListener('click', () => uds('read_dtc', 0));
  bar.querySelector('.d-clear').addEventListener('click', () => {
    if (confirm('清除故障码会清掉 ECU 里已存的故障记录，继续吗？')) uds('clear_dtc', 0);
  });
  bar.querySelector('.d-svc').addEventListener('change', () => {
    const sel = bar.querySelector('.d-svc');
    const kind = sel.value;
    if (!kind) return;
    if (kind === 'clear_dtc') {
      if (confirm('清除故障码会清掉 ECU 里已存的故障记录，继续吗？')) uds(kind, 0);
    } else {
      uds(kind, 0);
    }
    sel.value = '';
  });
  bar.querySelector('.d-didread').addEventListener('click', () => {
    const t = bar.querySelector('.d-did').value.trim().replace(/^0x/i, '');
    if (!/^[0-9a-fA-F]{1,4}$/.test(t)) { toast('DID 必须是 1~4 位十六进制（如 F190）'); return; }
    uds('read_did', parseInt(t, 16));
  });
  bar.querySelector('.d-rawsend').addEventListener('click', () => {
    const raw = bar.querySelector('.d-raw').value.trim();
    if (!raw) { toast('输入 UDS 报文（如 22 F1 90；超过 7 字节自动走多帧）'); return; }
    invoke('uds_raw', { data: raw }).catch((e) => toast(String(e)));
  });
  bar.querySelector('.d-raw').addEventListener('keydown', (e) => {
    if (e.key === 'Enter') bar.querySelector('.d-rawsend').click();
  });

  renderDtcPane(pane);
  renderCheck(pane);
}

function renderDtcPane(pane) {
  if (!pane.dtcBody) return;
  const list = dtcState.list;
  pane.dtcBody.innerHTML = '';
  const frag = document.createDocumentFragment();
  list.forEach((d, i) => {
    const tr = document.createElement('tr');
    const active = (d.status & 0x09) !== 0;
    tr.innerHTML =
      '<td>' + (i + 1) + '</td>' +
      '<td>' + esc(d.code) + '</td>' +
      '<td' + (active ? ' style="color:var(--err)"' : '') + '>0x' + d.status.toString(16).toUpperCase().padStart(2, '0') + '</td>' +
      '<td>' + esc(d.statusText || '') + '</td>';
    frag.appendChild(tr);
  });
  if (!list.length) {
    const tr = document.createElement('tr');
    tr.innerHTML = '<td colspan="4" style="color:var(--muted);text-align:center;padding:10px 0">' +
      (dtcState.at ? '没有故障码（0x19 02 返回 0 条）' : '尚未读取 —— 先「扩展会话」再「读故障码」') + '</td>';
    frag.appendChild(tr);
  }
  pane.dtcBody.appendChild(frag);

  if (pane.dtcMeta) {
    pane.dtcMeta.textContent = dtcState.at
      ? list.length + ' 条 · ' + (dtcState.at / 1000).toFixed(1) + 's'
      : '尚未读取';
  }
}

// ---------------- 数据流监控（DID 轮询） ----------------
function buildDidPane(pane) {
  const bar = document.createElement('div');
  bar.className = 'pane-bar';
  bar.innerHTML =
    '<label>DID</label><input class="tx w60 d-did" value="F190">' +
    '<label>周期 (ms)</label><input class="tx w60 d-ms" value="500">' +
    '<button class="pb-btn d-add">添加</button>' +
    '<span class="bar-sep"></span>' +
    '<button class="pb-btn d-stopall">全部停止</button>' +
    '<button class="pb-btn d-clearall">清空</button>' +
    '<span class="fhint d-meta">0 条</span>';
  pane.el.appendChild(bar);

  const body = document.createElement('div');
  body.className = 'pane-body';
  const table = document.createElement('table');
  table.className = 'grid did-grid';
  table.innerHTML =
    '<colgroup>' +
      '<col style="width:62px"><col style="width:96px"><col style="width:66px">' +
      '<col style="width:52px"><col style="width:38px"><col><col style="width:110px">' +
      '<col style="width:46px"><col style="width:44px"><col style="width:52px">' +
    '</colgroup>' +
    '<thead><tr class="hrow">' +
      '<th>DID</th><th>名称</th><th>周期</th><th>状态</th><th>ON</th>' +
      '<th>值（hex）</th><th>文本</th><th>次数</th><th>变化</th><th>操作</th>' +
    '</tr></thead><tbody></tbody>';
  body.appendChild(table);
  pane.el.appendChild(body);
  pane.didBody = table.querySelector('tbody');
  pane.didMeta = bar.querySelector('.d-meta');

  const add = () => {
    const t = bar.querySelector('.d-did').value.trim().replace(/^0x/i, '');
    if (!/^[0-9a-fA-F]{1,4}$/.test(t)) { toast('DID 必须是 1~4 位十六进制（如 F190）'); return; }
    const ms = parseInt(bar.querySelector('.d-ms').value, 10);
    if (!Number.isFinite(ms) || ms < 20) { toast('周期至少 20 ms'); return; }
    invoke('did_add', { did: parseInt(t, 16), intervalMs: ms }).catch((e) => toast(String(e)));
  };
  bar.querySelector('.d-add').addEventListener('click', add);
  bar.querySelector('.d-did').addEventListener('keydown', (e) => { if (e.key === 'Enter') add(); });
  bar.querySelector('.d-stopall').addEventListener('click', () => {
    for (const d of didState) {
      if (d.enabled) invoke('did_toggle', { did: d.did, enabled: false }).catch(() => {});
    }
  });
  bar.querySelector('.d-clearall').addEventListener('click', () => {
    if (didState.length && confirm('清空全部 DID 监控？')) {
      invoke('did_clear').catch((e) => toast(String(e)));
    }
  });

  // 表格里的勾选 / 删除用事件委托（tbody 内容每次重绘会替换）
  pane.didBody.addEventListener('change', (e) => {
    const cb = e.target.closest('.did-on');
    if (cb) {
      invoke('did_toggle', { did: +cb.dataset.did, enabled: cb.checked }).catch((err) => toast(String(err)));
    }
  });
  pane.didBody.addEventListener('click', (e) => {
    const btn = e.target.closest('.did-del');
    if (btn) invoke('did_remove', { did: +btn.dataset.did }).catch((err) => toast(String(err)));
  });

  renderDidPane(pane);
}

function renderDidPane(pane) {
  if (!pane.didBody) return;
  const list = didState || [];
  const now = (lastStats && lastStats.nowMs) || 0;
  pane.didBody.innerHTML = '';
  const frag = document.createDocumentFragment();
  list.forEach((d) => {
    const tr = document.createElement('tr');
    const hl = d.changedAt && now - d.changedAt < 1500;
    if (hl) tr.className = 'did-changed';
    const valCell = d.error
      ? '<span class="did-err">' + esc(d.error) + '</span>'
      : (d.value ? esc(d.value) : '<span class="fhint">—</span>');
    const stCell = d.error
      ? '<span class="did-err">异常</span>'
      : (d.at ? '<span class="did-ok">正常</span>' : '待读');
    tr.innerHTML =
      '<td class="c-mono">0x' + d.did.toString(16).toUpperCase().padStart(4, '0') + '</td>' +
      '<td>' + esc(d.name || '—') + '</td>' +
      '<td>' + d.intervalMs + ' ms</td>' +
      '<td>' + stCell + '</td>' +
      '<td><input type="checkbox" class="did-on" data-did="' + d.did + '"' + (d.enabled ? ' checked' : '') + '></td>' +
      '<td class="c-data">' + valCell + '</td>' +
      '<td class="c-mono">' + esc(d.ascii || '') + '</td>' +
      '<td>' + d.count + '</td>' +
      '<td>' + d.changes + '</td>' +
      '<td><button class="pb-btn did-del" data-did="' + d.did + '">删除</button></td>';
    frag.appendChild(tr);
  });
  if (!list.length) {
    const tr = document.createElement('tr');
    tr.innerHTML = '<td colspan="10" style="color:var(--muted);text-align:center;padding:10px 0">' +
      '还没有监控项 —— 填 DID（如 F190 = VIN）和周期，点「添加」</td>';
    frag.appendChild(tr);
  }
  pane.didBody.appendChild(frag);
  if (pane.didMeta) pane.didMeta.textContent = list.length + ' 条';
}

// ---------------- 故障汇总（J1939 DM1 / DM2） ----------------
function buildFaultsPane(pane) {
  const bar = document.createElement('div');
  bar.className = 'pane-bar';
  bar.innerHTML =
    '<button class="pb-btn f-clear">清空汇总</button>' +
    '<span class="fhint f-meta">0 条</span>' +
    '<span class="fhint">来自 CAN1 的 DM1（0xFECA 当前）/ DM2（0xFECB 历史）；UDS 故障码看「UDS 诊断」视图</span>';
  pane.el.appendChild(bar);

  const body = document.createElement('div');
  body.className = 'pane-body';
  const table = document.createElement('table');
  table.className = 'grid fault-grid';
  table.innerHTML =
    '<colgroup>' +
      '<col style="width:44px"><col style="width:64px"><col style="width:76px">' +
      '<col style="width:150px"><col style="width:48px"><col><col style="width:44px">' +
      '<col style="width:48px"><col style="width:80px">' +
    '</colgroup>' +
    '<thead><tr class="hrow">' +
      '<th>SA</th><th>来源</th><th>SPN</th><th>名称</th><th>FMI</th><th>故障模式</th>' +
      '<th>OC</th><th>次数</th><th>最近</th>' +
    '</tr></thead><tbody></tbody>';
  body.appendChild(table);
  pane.el.appendChild(body);
  pane.faultBody = table.querySelector('tbody');
  pane.faultMeta = bar.querySelector('.f-meta');

  bar.querySelector('.f-clear').addEventListener('click', () => {
    invoke('faults_clear').catch((e) => toast(String(e)));
  });
  renderFaultsPane(pane);
}

function renderFaultsPane(pane) {
  if (!pane.faultBody) return;
  const list = faultState || [];
  pane.faultBody.innerHTML = '';
  const frag = document.createDocumentFragment();
  list.forEach((f) => {
    const tr = document.createElement('tr');
    const dm1 = f.pgn === 0xFECA;
    tr.innerHTML =
      '<td>0x' + f.sa.toString(16).toUpperCase().padStart(2, '0') + '</td>' +
      '<td' + (dm1 ? ' style="color:var(--err)"' : '') + '>' + (dm1 ? 'DM1 当前' : 'DM2 历史') + '</td>' +
      '<td class="c-mono">' + f.spn + '</td>' +
      '<td>' + esc(f.name || '未知参数') + '</td>' +
      '<td>' + f.fmi + '</td>' +
      '<td>' + esc(f.fmiText || '') + '</td>' +
      '<td>' + f.oc + '</td>' +
      '<td>' + f.count + '</td>' +
      '<td>' + (f.lastAt / 1000).toFixed(1) + 's</td>';
    frag.appendChild(tr);
  });
  if (!list.length) {
    const tr = document.createElement('tr');
    tr.innerHTML = '<td colspan="9" style="color:var(--muted);text-align:center;padding:10px 0">' +
      '还没有 J1939 故障 —— 收到 DM1 / DM2 后这里按 SA + SPN + FMI 去重累计</td>';
    frag.appendChild(tr);
  }
  pane.faultBody.appendChild(frag);
  if (pane.faultMeta) pane.faultMeta.textContent = list.length + ' 条';
}

/// 一键诊断面板（步骤进度 + 结论 + VIN）。
function renderCheck(pane) {
  const el = pane.checkEl;
  if (!el) return;
  const c = checkState;
  if (!c) {
    el.innerHTML =
      '<div class="chk-title">一键诊断</div>' +
      '<div class="fhint">尚未执行 —— 点「一键诊断」按 扩展会话 → 读故障码 → 读 VIN → 回默认会话 依次执行</div>';
    return;
  }
  let html = '<div class="chk-title">一键诊断 ' +
    (c.running
      ? '<span class="chk-run">进行中 ' + c.step + '/' + c.total + '</span>'
      : (c.verdict ? verdictLabel(c.verdict) : '')) +
    '</div><div class="chk-steps">';
  c.steps.forEach((s) => {
    const icon = s.status === 'ok' ? '✓' : (s.status === 'fail' ? '✗' : '·');
    const detail = s.detail || (s.status === 'wait' ? (c.running ? '等待' : '未执行') : '');
    html += '<div class="chk-step ' + s.status + '">' +
      '<span class="csi">' + icon + '</span>' +
      '<span class="csn">' + esc(s.name) + '</span>' +
      '<span class="csd">' + esc(detail) + '</span>' +
      '</div>';
  });
  html += '</div>';
  if (c.verdict) {
    const extra = c.vin ? (' · VIN ' + esc(c.vin)) : '';
    html += '<div class="chk-verdict ' + c.verdict + '">' + verdictLabel(c.verdict) + extra + '</div>';
  }
  el.innerHTML = html;
}

function verdictLabel(v) {
  if (v === 'ok') return '无故障码';
  if (v === 'warn') return '存在故障码';
  if (v === 'fail') return '诊断未通过';
  return '';
}

// ---------------- 诊断功能（六项基本功能入口） ----------------
// 读版本信息 / 读故障码 / 清故障码 / 读数据流 / 动作测试 / 特殊功能。
// 后端命令：read_versions / uds_request / j1939_clear / io_control / routine_control。
function buildDiagPane(pane) {
  const body = document.createElement('div');
  body.className = 'pane-body diag-wrap';
  body.innerHTML =
    '<div class="diag-grid">' +
      '<div class="diag-card wide">' +
        '<div class="dg-head"><span class="dg-title">1 · 读版本信息</span>' +
          '<button class="pb-btn dg-verread">读取版本信息</button>' +
          '<span class="fhint dg-verhint">点按钮依次读标准版本 DID（0x22）</span></div>' +
        '<table class="grid dg-vergrid">' +
          '<colgroup><col style="width:64px"><col style="width:120px"><col><col style="width:150px"><col style="width:150px"></colgroup>' +
          '<thead><tr class="hrow"><th>DID</th><th>名称</th><th>值（hex）</th><th>文本</th><th>状态</th></tr></thead>' +
          '<tbody></tbody></table>' +
      '</div>' +
      '<div class="diag-card">' +
        '<div class="dg-head"><span class="dg-title">2 · 读故障码</span></div>' +
        '<div class="dg-row">' +
          '<button class="pb-btn dg-readdtc">UDS 读故障码（19 02）</button>' +
          '<button class="pb-btn dg-openfaults">打开故障汇总</button>' +
        '</div>' +
        '<div class="fhint dg-dtcinfo">—</div>' +
        '<div class="fhint">J1939 的 DM1（当前）/ DM2（历史）随总线自动上报并累计到「故障汇总」</div>' +
      '</div>' +
      '<div class="diag-card">' +
        '<div class="dg-head"><span class="dg-title">3 · 清故障码</span></div>' +
        '<div class="dg-row">' +
          '<button class="pb-btn dg-ext">先切扩展会话</button>' +
          '<button class="pb-btn dg-cleardtc">UDS 清码（14 FF FF FF）</button>' +
        '</div>' +
        '<div class="dg-row">' +
          '<label>目标 SA</label><input class="tx w60 dg-sa" value="00">' +
          '<label>本机 SA</label><input class="tx w60 dg-own" value="F9">' +
          '<label><input type="checkbox" class="dg-hist"> 清历史（DM3）</label>' +
          '<button class="pb-btn dg-jclear">J1939 清码（请求 59904）</button>' +
        '</div>' +
        '<div class="fhint">J1939 清码：向目标 SA 发 PGN 59904 请求 DM11（65235）/ DM3（65228），ECU 回 59392 ACK/NACK；SA 填 FF 为全局请求（不保证 ACK）</div>' +
      '</div>' +
      '<div class="diag-card wide">' +
        '<div class="dg-head"><span class="dg-title">4 · 读数据流</span>' +
          '<button class="pb-btn dg-opendid">打开数据流监控（DID 轮询）</button></div>' +
        '<table class="grid dg-flowgrid"><tbody></tbody></table>' +
        '<div class="fhint">上表是 J1939 实时信号（自动更新）；UDS 数据流在「数据流」视图按 DID + 周期轮询（0x22）</div>' +
      '</div>' +
      '<div class="diag-card">' +
        '<div class="dg-head"><span class="dg-title">5 · 动作测试（0x2F）</span></div>' +
        '<div class="dg-row">' +
          '<label>DID</label><input class="tx w60 dg-iodid" placeholder="如 9B00">' +
          '<label>控制参数</label>' +
          '<select class="pb-select dg-ioopt">' +
            '<option value="3">03 短期调整（填状态值）</option>' +
            '<option value="0">00 交还控制给 ECU</option>' +
            '<option value="1">01 恢复默认值</option>' +
            '<option value="2">02 冻结当前状态</option>' +
          '</select>' +
          '<label>状态值</label><input class="tx w180 dg-iostate" placeholder="hex，如 3C">' +
          '<button class="pb-btn dg-iosend">发送</button>' +
        '</div>' +
        '<div class="fhint">按 ECU 规格填被控 DID 与目标值；需要扩展会话 / 安全访问的先切会话或解锁</div>' +
      '</div>' +
      '<div class="diag-card">' +
        '<div class="dg-head"><span class="dg-title">6 · 特殊功能（0x31 例程）</span></div>' +
        '<div class="dg-row">' +
          '<label>子功能</label>' +
          '<select class="pb-select dg-rcsub">' +
            '<option value="1">01 启动例程</option>' +
            '<option value="2">02 停止例程</option>' +
            '<option value="3">03 查询结果</option>' +
          '</select>' +
          '<label>RID</label><input class="tx w60 dg-rcrid" placeholder="如 0203">' +
          '<label>数据</label><input class="tx w120 dg-rcdata" placeholder="hex，可空">' +
          '<button class="pb-btn dg-rcsend">发送</button>' +
        '</div>' +
        '<div class="fhint">例程如 DPF 再生、学习值复位等由 ECU 规格定义 RID 与数据；正响应 71 &lt;子功能&gt; &lt;RID&gt; 数据</div>' +
      '</div>' +
      '<div class="diag-card wide">' +
        '<div class="dg-head"><span class="dg-title">最近应答</span></div>' +
        '<div class="dg-last fhint">（还没发过 UDS 请求）</div>' +
      '</div>' +
    '</div>';
  pane.el.appendChild(body);

  pane.verBody = body.querySelector('.dg-vergrid tbody');
  pane.verHint = body.querySelector('.dg-verhint');
  pane.dtcInfo = body.querySelector('.dg-dtcinfo');
  pane.flowBody = body.querySelector('.dg-flowgrid tbody');
  pane.lastEl = body.querySelector('.dg-last');

  const uds = (kind, arg) => invoke('uds_request', { kind, arg: arg || 0 }).catch((e) => toast(String(e)));
  const hexInt = (sel, label, maxLen) => {
    const t = body.querySelector(sel).value.trim().replace(/^0x/i, '');
    if (!/^[0-9a-fA-F]+$/.test(t) || t.length > maxLen) {
      toast(label + ' 必须是 1~' + maxLen + ' 位十六进制');
      return null;
    }
    return parseInt(t, 16);
  };

  body.querySelector('.dg-verread').addEventListener('click', () => {
    invoke('read_versions').then(() => toast('开始读取版本信息…')).catch((e) => toast(String(e)));
  });
  body.querySelector('.dg-readdtc').addEventListener('click', () => uds('read_dtc', 0));
  body.querySelector('.dg-openfaults').addEventListener('click', () => openView('faults'));
  body.querySelector('.dg-opendid').addEventListener('click', () => openView('dids'));
  body.querySelector('.dg-ext').addEventListener('click', () => uds('session_extended', 0));
  body.querySelector('.dg-cleardtc').addEventListener('click', () => {
    if (confirm('清除故障码会清掉 ECU 里已存的故障记录，继续吗？')) uds('clear_dtc', 0);
  });
  body.querySelector('.dg-jclear').addEventListener('click', () => {
    const sa = hexInt('.dg-sa', '目标 SA', 2);
    if (sa === null) return;
    const own = hexInt('.dg-own', '本机 SA', 2);
    if (own === null) return;
    const historical = body.querySelector('.dg-hist').checked;
    const what = historical ? 'DM3（清历史故障）' : 'DM11（清当前故障）';
    const saStr = '0x' + sa.toString(16).toUpperCase().padStart(2, '0');
    if (!confirm('将向 SA ' + saStr + ' 发 J1939 清码请求 ' + what + '，继续吗？')) return;
    invoke('j1939_clear', { sa, historical, ownSa: own }).catch((e) => toast(String(e)));
  });
  body.querySelector('.dg-iosend').addEventListener('click', () => {
    const did = hexInt('.dg-iodid', 'DID', 4);
    if (did === null) return;
    const option = parseInt(body.querySelector('.dg-ioopt').value, 10);
    const data = body.querySelector('.dg-iostate').value.trim();
    if (option === 3 && !data) { toast('短期调整（03）要在「状态值」里填目标值字节'); return; }
    if (!confirm('动作测试会主动控制 ECU 的输出/执行器，请确认现场安全后继续。')) return;
    invoke('io_control', { did, option, data }).catch((e) => toast(String(e)));
  });
  body.querySelector('.dg-rcsend').addEventListener('click', () => {
    const rid = hexInt('.dg-rcrid', 'RID', 4);
    if (rid === null) return;
    const sub = parseInt(body.querySelector('.dg-rcsub').value, 10);
    const data = body.querySelector('.dg-rcdata').value.trim();
    if (!confirm('例程控制可能触发 ECU 内部动作（再生、复位等），继续吗？')) return;
    invoke('routine_control', { sub, rid, data }).catch((e) => toast(String(e)));
  });
}

/// 版本信息表（9 个标准 DID 的扫描结果）。
function renderVersions(pane) {
  if (!pane.verBody) return;
  const list = verState || [];
  pane.verBody.innerHTML = '';
  const frag = document.createDocumentFragment();
  list.forEach((v) => {
    const tr = document.createElement('tr');
    const did = '0x' + v.did.toString(16).toUpperCase().padStart(4, '0');
    let valCell = '<span class="fhint">—</span>';
    let stCell = '<span class="fhint">' + (v.at ? '—' : '未读') + '</span>';
    if (v.error) {
      stCell = '<span class="did-err">' + esc(v.error) + '</span>';
    } else if (v.at && v.value !== null && v.value !== undefined) {
      valCell = v.value ? esc(v.value) : '<span class="fhint">（空）</span>';
      stCell = '<span class="did-ok">正常</span>';
    }
    tr.innerHTML = '<td class="c-mono">' + did + '</td>' +
      '<td>' + esc(v.name || '—') + '</td>' +
      '<td class="c-mono c-data">' + valCell + '</td>' +
      '<td class="c-mono">' + esc(v.ascii || '') + '</td>' +
      '<td>' + stCell + '</td>';
    frag.appendChild(tr);
  });
  pane.verBody.appendChild(frag);
  if (pane.verHint) {
    let hint = '点按钮依次读标准版本 DID（0x22）';
    if (verScan !== null && verScan !== undefined) {
      hint = '正在读取 ' + (verScan + 1) + ' / ' + list.length + ' …';
    } else if (list.some((v) => v.at)) {
      const ok = list.filter((v) => !v.error && v.at).length;
      hint = '读取完成：成功 ' + ok + ' / ' + list.length + ' 项';
    }
    pane.verHint.textContent = hint;
  }
}

/// 诊断功能页的实时部分（数据流表 + 故障码计数 + 最近应答）。
function updateDiagLive(pane) {
  if (!pane.flowBody) return;
  const d = dashState || null;
  const num = (v, digits, unit) => (v === null || v === undefined) ? '—' : (Number(v).toFixed(digits) + ' ' + unit);
  const adc = lastStats && lastStats.adc;
  const vbat = (adc && adc.length >= 3) ? (adc[0] * 11 / 1000).toFixed(1) + ' V' : '—';
  const items = [
    ['转速', num(d && d.rpm, 0, 'r/min')],
    ['车速', num(d && d.speed, 1, 'km/h')],
    ['冷却液温度', num(d && d.coolant, 1, '°C')],
    ['机油压力', num(d && d.oilPress, 0, 'kPa')],
    ['机油温度', num(d && d.oilTemp, 1, '°C')],
    ['燃油消耗率', num(d && d.fuelRate, 1, 'L/h')],
    ['发动机小时', num(d && d.hours, 1, 'h')],
    ['电瓶电压', vbat],
  ];
  let html = '';
  for (let i = 0; i < items.length; i += 2) {
    const a = items[i];
    const b = items[i + 1];
    html += '<tr><td class="df-name">' + esc(a[0]) + '</td><td class="df-val">' + esc(a[1]) + '</td>' +
      (b ? '<td class="df-name">' + esc(b[0]) + '</td><td class="df-val">' + esc(b[1]) + '</td>'
         : '<td></td><td></td>') + '</tr>';
  }
  if (html !== pane.flowSig) {
    pane.flowSig = html;
    pane.flowBody.innerHTML = html;
  }
  setText(pane.dtcInfo,
    'UDS 已读 ' + dtcState.list.length + ' 条（19 02）· J1939 汇总 ' + faultState.length + ' 条（DM1/DM2）');
  setText(pane.lastEl, (lastStats && lastStats.udsLast) ? lastStats.udsLast : '（还没发过 UDS 请求）');
}

// ---------------- 顶栏菜单 ----------------
const MENUS = {
  new: [
    { label: '仪表视图', fn: () => openView('dash') },
    { label: 'CAN 报文视图', fn: () => openView('can') },
    { label: 'SAE J1939 视图', fn: () => openView('j1939') },
    { label: 'UDS 诊断视图', fn: () => openView('dtc') },
    { label: '诊断功能（版本/读码/清码/数据流/动作测试/特殊功能）', fn: () => openView('diag') },
    { label: '数据流监控', fn: () => openView('dids') },
    { label: '故障汇总（DM1/DM2）', fn: () => openView('faults') },
    { sep: true },
    { label: '设备管理', fn: () => openView('device') },
    { label: '发送数据', fn: () => openView('send') },
  ],
  send: [
    { label: '发送 CAN 帧', fn: () => openView('send') },
  ],
  channel: [
    { label: '通道占用统计（暂未实现）', disabled: true },
  ],
  advance: [
    { label: '数据回放', fn: () => openView('device') },
    { label: 'UDS 诊断', fn: () => openView('dtc') },
    { label: '诊断功能', fn: () => openView('diag') },
    { label: '数据流监控', fn: () => openView('dids') },
    { label: '故障汇总（DM1/DM2）', fn: () => openView('faults') },
    { label: 'J1939 DTC 监测', fn: () => openView('j1939') },
    { label: '仪表', fn: () => openView('dash') },
    { sep: true },
    { label: '触发配置', disabled: true },
    { label: '数据统计', disabled: true },
    { label: '实时曲线分析', disabled: true },
    { label: '自动化测试', disabled: true },
    { label: '车辆识别代号', disabled: true },
    { label: 'OBD 诊断', disabled: true },
    { label: 'ECU 刷新', disabled: true },
    { label: 'LIN 数据收发', disabled: true },
    { label: '扩展脚本', disabled: true },
  ],
  tools: [
    { label: 'PING 心跳', fn: () => invoke('ping').catch((e) => toast(String(e))) },
    { label: '软件复位', fn: () => { if (confirm('软件复位会让链路断开几秒，继续吗？')) invoke('reset').catch((e) => toast(String(e))); } },
    { label: 'J1939 地址声明…', fn: () => openView('device') },
  ],
  help: [
    { label: '切换 夜间 / 日间 主题', fn: () => toggleTheme() },
    { sep: true },
    { label: '关于 ArcticFarmer', fn: () => alert('ArcticFarmer 0.1.0\nArctic603 V1.4 农机诊断') },
  ],
};

function closeMenu() {
  const layer = $('menuLayer');
  layer.classList.add('hidden');
  layer.innerHTML = '';
}

function showMenu(anchor, items) {
  const layer = $('menuLayer');
  layer.innerHTML = '';
  const m = document.createElement('div');
  m.className = 'menu';
  items.forEach((it) => {
    if (it.sep) {
      const s = document.createElement('div');
      s.className = 'sep';
      m.appendChild(s);
      return;
    }
    const d = document.createElement('div');
    d.className = 'mi' + (it.disabled ? ' disabled' : '');
    d.textContent = it.label;
    if (!it.disabled) {
      d.addEventListener('click', () => {
        closeMenu();
        if (it.fn) it.fn();
      });
    }
    m.appendChild(d);
  });
  layer.appendChild(m);

  const r = anchor.getBoundingClientRect();
  const maxLeft = Math.max(0, window.innerWidth - m.offsetWidth - 4);
  m.style.left = Math.min(r.left, maxLeft) + 'px';
  m.style.top = r.bottom + 'px';
  layer.classList.remove('hidden');
  layer.onclick = (e) => { if (e.target === layer) closeMenu(); };
}

document.querySelectorAll('#mtools .mtool').forEach((btn) => {
  btn.addEventListener('click', (e) => {
    const act = btn.getAttribute('data-act');
    if (act === 'device') { openView('device'); return; }
    const menu = btn.getAttribute('data-menu');
    if (menu && MENUS[menu]) {
      e.stopPropagation();
      showMenu(btn, MENUS[menu]);
    }
  });
});

// ---------------- 全局绑定 ----------------
$('chkShowErr').addEventListener('change', () => {
  for (const p of panes) if (p.type === 'can') rebuildPane(p);
});

// ---------------- 启动 ----------------
applyTheme(localStorage.getItem(THEME_KEY) === 'dark' ? 'dark' : 'light');

openView('dash');
openView('can');
openView('j1939');

if (!hasTauri) {
  $('sbConn').textContent = '预览模式（非 Tauri）';
}

setInterval(doPoll, 20);
