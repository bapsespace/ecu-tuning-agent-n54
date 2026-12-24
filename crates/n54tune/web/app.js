/* The pages. Every text goes into the page as text (never as HTML): names from XDFs and logs come from outside. */
'use strict';
const $ = (id) => document.getElementById(id);
function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith('on')) el.addEventListener(k.slice(2), v); else if (k === 'class') el.className = v; else if (k === 'value') el.value = v; else el.setAttribute(k, v === true ? '' : v);
  }
  el.append(...kids.flat(Infinity).filter((k) => k !== null && k !== undefined && k !== false).map((k) => (k instanceof Node ? k : String(k))));
  return el;
}
const fill = (el, kids) => el.replaceChildren(...kids.flat(Infinity).filter(Boolean));
let csrf = null;
async function api(path, body) {
  let r;
  try {
    r = await fetch('/api' + path, body === undefined ? {} : { method: 'POST', headers: { 'content-type': 'application/json', 'x-csrf-token': csrf }, body: JSON.stringify(body) });
  } catch (e) { throw new Error('The viewer is not running any more. Open it again: run “n54tune view”, or ask Claude to open it.'); }
  const data = await r.json().catch(() => ({ error: 'The viewer gave no usable answer.' }));
  if (!r.ok) throw new Error(data.error || 'That did not work.');
  return data;
}
const url = (...p) => '/' + p.map(encodeURIComponent).join('/');
const num = (x, d = 2) => (typeof x === 'number' ? String(+x.toFixed(d)) : '–');
const WHO = { llm: 'the AI', viewer: 'you, in the viewer', cli: 'a person, in a terminal', program: 'the log’s own stamp' };
const STATE = { proposed: ['Waits for you', 'warn'], outdated: ['Outdated', 'quiet'], approved: ['Approved', 'ok'], rejected: ['Rejected', 'quiet'], exported: ['Exported', 'ok'] };
const chip = (text, kind) => h('span', { class: 'chip ' + (kind || '') }, text);
function toast(text) { const t = $('toast'); t.textContent = text; t.hidden = false; clearTimeout(toast.timer); toast.timer = setTimeout(() => { t.hidden = true; }, 5000); }
function crumbs(...parts) { $('crumbs').replaceChildren(...parts.map(([text, to]) => (to ? h('a', { href: to }, text) : h('span', {}, text)))); document.title = [...parts.map((p) => p[0]).reverse(), 'N54 AutoTune'].join(' · '); }

/* Asks before anything that counts. `run` gets the dialog's fields; an error stays in the dialog. */
function ask({ title, text, fields, button, run }) {
  const d = $('ask'), err = h('p', { class: 'error', role: 'alert' }), inputs = {};
  const go = h('button', { class: 'main', onclick: async () => {
    go.disabled = true; err.textContent = '';
    try { await run(Object.fromEntries(Object.entries(inputs).map(([k, i]) => [k, i.value]))); d.close(); } catch (e) { err.textContent = e.message; }
    go.disabled = false;
  } }, button);
  fill(d, [h('h2', {}, title), ...[text].flat().map((t) => h('p', {}, t)),
    ...(fields || []).map((f) => { inputs[f.name] = h(f.tall ? 'textarea' : 'input', { value: f.value || '', placeholder: f.hint, rows: f.tall ? 3 : null, spellcheck: 'false' }); return h('label', {}, h('span', {}, f.label), inputs[f.name]); }),
    err, h('div', { class: 'row' }, h('button', { onclick: () => d.close() }, 'Cancel'), go)]);
  d.showModal();
}

/* ---------- pages ---------- */
let page = 0, watch = 0;
async function route() {
  const mine = ++page; clearInterval(watch); if ($('ask').open) $('ask').close();
  const at = location.hash.replace(/^#\/?/, '').split('/').map(decodeURIComponent), show = (...n) => { if (mine === page) fill($('main'), n); };
  try {
    if (!csrf) csrf = (await api('/session')).csrf;
    if (at[0] === 'p' && at[2] === 'r') await revisionPage(at[1], at[3], show, () => mine === page);
    else if (at[0] === 'p') await projectPage(at[1], show, () => mine === page);
    else await homePage(show);
    if (mine === page) scrollTo(0, 0);
  } catch (e) { show(h('div', { class: 'box stop' }, h('p', {}, e.message))); }
}

async function homePage(show) {
  crumbs();
  const all = await api('/projects');
  if (all.length === 1 && !all[0].error) { location.replace('#' + url('p', all[0].id)); return; }
  show(h('h1', {}, 'Projects'), all.length ? null : h('div', { class: 'card' }, h('p', {}, 'No project yet. Ask Claude to start one, or run “n54tune project new”.')),
    ...all.map((p) => h('div', { class: 'card' }, h('h2', {}, h('a', { href: '#' + url('p', p.id) }, p.name)), p.error ? h('p', { class: 'error' }, p.error) : [h('p', { class: 'muted' }, `ECU ${p.ecu || 'unknown'}, current revision r${p.head}, ${p.logs} logs`), h('p', {}, p.next.for_person)])));
}

const PROFILE = [
  ['turbo', 'Turbochargers', { unknown: 'Don’t know', stock: 'Original', '17t': '17T', other: 'Other' }],
  ['hpfp', 'High-pressure fuel pump', { unknown: 'Don’t know', stock: 'Original', upgraded: 'Upgraded' }],
  ['lpfp', 'Low-pressure fuel pump', { unknown: 'Don’t know', stock: 'Original', upgraded: 'Upgraded' }],
  ['injectors', 'Injectors', { unknown: 'Don’t know', stock: 'Original', other: 'Other' }],
  ['fuel', 'Fuel', { unknown: 'Don’t know', ron95: '95 RON', ron98: '98 RON or better', ethanol_blend: 'Ethanol blend', other: 'Other' }],
  ['map_sensor', 'Boost (MAP) sensor', { unknown: 'Don’t know', stock: 'Original, 2.5 bar', bar_3_5: '3.5 bar (N20)' }],
  ['bottom_end', 'Pistons and rods', { unknown: 'Don’t know', stock: 'Original', built: 'Forged' }],
  ['gearbox', 'Gearbox', { unknown: 'Don’t know', manual: 'Manual', automatic: 'Automatic' }],
  ['slot', 'Map slot you drive', { '': 'Read it from the logs', 1: 'Map 1', 2: 'Map 2', 3: 'Map 3', 4: 'Map 4' }],
  ['cats', 'Catalytic converters', { unknown: 'Don’t know', yes: 'Fitted', no: 'Removed' }],
];
function profileCard(p, done) {
  const from = p.profile_suggested ? p.profile_suggested.profile : p.profile || {}, inputs = {};
  const fields = PROFILE.map(([key, label, options]) => {
    inputs[key] = h('select', {}, ...Object.entries(options).map(([v, t]) => h('option', { value: v }, t))); inputs[key].value = from[key] === null || from[key] === undefined ? (key === 'slot' ? '' : 'unknown') : String(from[key]);
    return h('label', {}, h('span', {}, label), inputs[key]);
  });
  const date = h('input', { type: 'date', value: from.changed_on || '' }), mods = h('textarea', { rows: 3, placeholder: '2020-01-31 intercooler' });
  mods.value = (from.mods || []).map((m) => [m.date, m.what].filter(Boolean).join(' ')).join('\n');
  const err = h('p', { class: 'error', role: 'alert' });
  const save = async () => {
    const out = Object.fromEntries(PROFILE.map(([k]) => [k, inputs[k].value])); out.slot = out.slot ? Number(out.slot) : null; out.changed_on = date.value || null;
    out.mods = mods.value.split('\n').map((l) => l.trim()).filter(Boolean).map((l) => { const m = /^(\d{4}-\d\d-\d\d)\s+(.+)$/.exec(l); return m ? { date: m[1], what: m[2] } : { date: null, what: l }; });
    try { await api(url('p', p.id, 'profile'), out); toast('Car profile confirmed.'); done(); } catch (e) { err.textContent = e.message; }
  };
  const form = [h('div', { class: 'form' }, fields, h('label', {}, h('span', {}, 'Last change of parts (older logs don’t count for timing)'), date), h('label', { class: 'wide' }, h('span', {}, 'Other parts, one per line, with the date if you know it'), mods)), err, h('button', { class: 'main', onclick: save }, 'Yes, this is my car')];
  if (p.profile && !p.profile_suggested) return h('section', { class: 'card' }, h('details', {}, h('summary', {}, 'Car profile: confirmed. Look at it or change it'), form));
  return h('section', { class: 'card' }, h('h2', {}, 'Is this your car?'), h('p', {}, p.profile_suggested ? `Suggested by ${WHO[p.profile_suggested.by]}. Check every field: the limits depend on it.` : 'The limits depend on it. Whatever you don’t know counts as original.'), form);
}

/* Which revision the logs ran on: one answer per bin name, single logs can differ. Nothing is chosen beforehand. */
const span = (s) => (s >= 5400 ? `${num(s / 3600, 1)} hours` : s >= 90 ? `${num(s / 60, 0)} minutes` : `${num(s, 0)} seconds`);
function logsCard(p, done) {
  if (!p.logs.length) return null;
  const err = h('p', { class: 'error', role: 'alert' }), byId = new Map(p.logs.map((l) => [l.id, l]));
  const picker = (label, first, stuck) => h('select', { 'aria-label': label }, h('option', { value: '' }, first), stuck ? null : [...p.can_run].reverse().map((r) => h('option', { value: r }, r ? `r${r}` : 'r0, the first bin')), h('option', { value: 'none' }, 'Leave out'));
  const save = async (out) => {
    err.textContent = ''; if (!out.length) { err.textContent = 'Nothing is chosen yet.'; return; }
    const post = async (seen) => {
      const a = await api(url('p', p.id, 'logs'), { logs: out, seen });
      if (!a.ask) { toast(`${out.length} log(s) noted.`); done(); return; }
      if (seen.length) throw new Error('Something changed meanwhile. Cancel and look again.');
      ask({ title: 'Are you sure?', text: [...a.ask.map((x) => x.replace(/: ([a-z]+(?:_[a-z]+)+): /, (_, w) => `: ${w.replace(/_/g, ' ')}: `)), out.some((x) => x[1] === null) ? 'Leave a log out only if it ran on a bin that is not in this project, or can’t be used. This stays noted.' : 'A wrong answer here makes every result wrong.'], button: 'Yes, it is so', run: () => post(a.ask) });
    };
    try { await post([]); } catch (e) { err.textContent = e.message; }
  };
  const answer = (v) => (v === 'none' ? null : Number(v));
  const groups = p.undecided.map((g) => {
    const stuck = !!g.cant_count, all = picker(`Revision of ${g.ids}`, 'Choose…', stuck);
    const single = g.logs.length > 1 ? g.logs.map((id) => ({ l: byId.get(id), pick: picker(`Revision of ${id}`, 'As above', stuck) })) : [];
    const said = g.logs.map((id) => byId.get(id).suggested).filter((x) => x && x.by !== 'program'), same = said.length && said.every((x) => x.rev === said[0].rev && x.by === said[0].by) ? said[0] : null;
    const hint = stuck ? null : g.hint !== null ? `Hint: r${g.hint}’s bin has this name.` : g.stamp ? 'No revision here has this name.' : null;
    const read = () => (g.logs.length > 1 ? single.map((x) => [x.l.id, x.pick.value || all.value]) : [[g.logs[0], all.value]]).filter((x) => x[1] !== '').map(([id, v]) => [id, answer(v)]);
    return { read, el: h('div', { class: 'group' }, h('div', {}, h('p', { class: 'name' }, h('b', {}, g.stamp || 'No bin name in the log')), h('p', { class: 'small muted' }, `${g.logs.length} log(s), ${span(g.seconds)}: ${g.ids}`),
      hint ? h('p', { class: 'small' }, hint) : null, same && !stuck ? h('p', { class: 'small' }, `${same.by === 'llm' ? 'The AI' : 'Someone in a terminal'} says: r${same.rev}${said.length < g.logs.length ? `, for ${said.length} of them` : ''}.`) : null, stuck ? h('p', { class: 'small warn' }, 'Can’t count: ', g.ecu ? `they are from ECU ${g.ecu}, this bin is ${p.ecu || 'unknown'}.` : 'no ECU is named.', ' Leave out.') : null,
      single.length ? h('details', { class: 'small' }, h('summary', {}, 'One by one'), h('table', { class: 'logs' }, h('tbody', {}, single.map(({ l, pick }) => h('tr', {}, h('td', {}, h('b', {}, l.id)), h('td', { class: 'name' }, `${l.name}, ${span(l.seconds)}`), h('td', {}, pick)))))) : null), all) };
  });
  const known = p.logs.filter((l) => l.decided).map((l) => {
    const now = l.rev === null ? 'none' : String(l.rev), pick = picker(`Revision of ${l.id}`, 'Choose…', !!l.cant_count && l.rev === null); pick.value = now; pick.firstChild.disabled = true;
    return { l, now, pick, tr: h('tr', {}, h('td', {}, h('b', {}, l.id)), h('td', { class: 'name' }, `${l.name}, ${span(l.seconds)}`, l.cant_count ? h('div', { class: 'small warn' }, l.cant_count) : null, l.showed.length ? h('div', { class: 'small warn' }, `Left out, although: ${l.showed.join('; ')}`) : null), h('td', {}, pick)) };
  });
  const out = known.filter((x) => x.l.rev === null).length;
  return h('section', { class: 'card' }, groups.length ? [h('h2', {}, 'Which revision was in the car?'), h('p', {}, 'Say it for each bin name below. Until every log has an answer, nothing new is proposed, approved or exported, except less load and the way back. Leave out what ran on a bin that is not in this project.'), groups.map((g) => g.el), err, h('div', { class: 'row' }, h('button', { class: 'main', onclick: () => save(groups.flatMap((g) => g.read())) }, 'Confirm these'))] : err,
    known.length ? h('details', {}, h('summary', {}, `${known.length} log(s) with an answer${out ? `, ${out} of them left out` : ''}`), h('table', { class: 'logs' }, h('tbody', {}, known.map((x) => x.tr))), h('button', { onclick: () => save(known.filter((x) => x.pick.value !== x.now).map((x) => [x.l.id, answer(x.pick.value)])) }, 'Save changes')) : null);
}
const leftOut = (list) => (list.length ? h('div', { class: 'box warn' }, h('p', {}, h('b', {}, 'A person left out logs that show something:')), h('ul', {}, list.map((x) => h('li', {}, x.replace(/^[a-z_]+(?=:)/, (w) => w.replace(/_/g, ' ')))))) : null);

const findings = (list) => list.map((f) => h('div', { class: 'finding' }, chip({ stop: 'Stop', warn: 'Watch', info: 'Info' }[f.severity] || f.severity, { stop: 'stop', warn: 'warn', info: 'quiet' }[f.severity]),
  h('div', {}, h('p', {}, f.what), f.evidence && f.evidence.length ? h('details', { class: 'small' }, h('summary', {}, `Where: ${f.events} time(s)`), h('ul', {}, f.evidence.slice(0, 12).map((e) => h('li', {}, `${num(e.t_start, 1)} s in ${e.log}: `, Object.entries(e.values).map(([k, v]) => `${k.replace(/_/g, ' ')} ${num(v)}`).join(', '))))) : null)));

async function projectPage(id, show, alive) {
  const p = await api(url('p', id)); crumbs([p.name]);
  const again = () => route(), before = JSON.stringify(p);
  const review = h('section', { class: 'card' }, h('h2', {}, 'What the logs say'), h('p', { class: 'muted' }, 'Reading the logs…'));
  const revs = [...p.revisions].reverse().map((r) => h('li', {}, h('span', { class: 'num' }, `r${r.rev}`), h('div', {}, h('a', { href: '#' + url('p', id, 'r', r.rev) }, r.title), r.current ? [' ', chip('current')] : null, r.override ? [' ', chip('Limits switched off', 'stop')] : null, h('div', {}, r.summary), h('div', { class: 'small muted' }, `${r.cells} cells, ${r.time} UTC`, r.note ? `. Rejected: ${r.note}` : '')), chip(...STATE[r.state])));
  revs.push(h('li', {}, h('span', { class: 'num' }, 'r0'), h('div', {}, h('b', {}, 'The bin you started with'), p.head === 0 ? [' ', chip('current')] : null, h('div', { class: 'small muted' }, p.base)), h('span')));
  const head = p.revisions.find((r) => r.current), wait = p.revisions.find((r) => r.state === 'proposed');
  const never = head && !head.not_driven && !p.logs.some((l) => l.rev === head.rev) ? h('button', { class: 'link', onclick: () => ask({ title: `r${head.rev} was never driven?`, text: 'Then there is nothing to judge, and the next change is computed from the older logs.', button: 'Never driven', run: async () => { await api(url('p', id, 'r', head.rev, 'not_driven'), {}); toast('Noted.'); again(); } }) }, `r${head.rev} was never driven`) : null;
  show(h('div', { class: 'head' }, h('h1', {}, p.name), h('p', { class: 'muted' }, `ECU ${p.ecu || 'unknown'}, current revision r${p.head}`)),
    h('div', { class: 'box row between' }, h('div', {}, h('h3', {}, 'Next'), h('p', {}, p.next.for_person)), wait ? h('a', { href: '#' + url('p', id, 'r', wait.rev) }, `Look at r${wait.rev}`) : never),
    p.profile_suggested || !p.profile ? profileCard(p, again) : null, logsCard(p, again), h('section', { class: 'card' }, h('h2', {}, 'Revisions'), h('ul', { class: 'plain revs' }, revs)), review,
    p.profile && !p.profile_suggested ? profileCard(p, again) : null, h('p', { class: 'small muted' }, `Definition: ${p.xdf}`));
  let touched = false; $('main').addEventListener('input', () => { touched = true; }, { once: true });
  watch = setInterval(async () => { try { if (!touched && !$('ask').open && JSON.stringify(await api(url('p', id))) !== before && alive()) route(); } catch (e) { clearInterval(watch); if (alive()) toast(e.message); } }, 4000);
  if (!p.logs.length) { review.lastChild.textContent = 'No logs yet.'; return; }
  if (!p.logs.some((l) => l.rev !== null)) { review.lastChild.textContent = 'No log counts yet: first say above which revision they ran on.'; return; }
  try {
    const { review: r, verdict: v, log_problems: bad, unsettled } = await api(url('p', id, 'review'));
    const word = v && { better: ['Better', 'ok'], unchanged: ['No clear effect', 'quiet'], worse: ['Worse', 'stop'], not_comparable: ['Not comparable', 'warn'], too_little_data: ['Too little data', 'quiet'] }[v.result];
    fill(review, [h('h2', {}, 'What the logs say'), v ? h('p', {}, `r${p.head}: `, chip(...word), ' ', v.what) : null,
      r.findings.some((f) => f.severity === 'stop' && !['unknown_bin', 'wrong_ecu'].includes(f.id)) ? h('div', { class: 'box stop' }, h('p', {}, h('b', {}, 'No full throttle on this revision'), ' until the points marked Stop are understood.')) : null,
      unsettled ? h('div', { class: 'box warn' }, h('p', {}, h('b', {}, 'Not the whole picture: '), unsettled, '.')) : null,
      ...findings(r.findings), r.findings.length || unsettled ? null : h('p', {}, 'Nothing found. That is no proof of a healthy engine: a log with 10 rows a second misses short events.'),
      h('p', { class: 'small muted' }, `${r.pulls} full-throttle pulls, ${r.logs.filter((l) => l.used).length} of ${r.logs.length} logs used.`), [...r.notes, ...bad.filter((x) => x !== unsettled)].map((n) => h('p', { class: 'small muted' }, n))]);
  } catch (e) { review.lastChild.textContent = e.message; }
}

/* One changed table: grid, surface, and the evidence of the cell that was clicked. */
function tableCard(t, reasons, twins) {
  const { before: a, after: b } = t, rows = a.cells.length, cols = a.x.text.length, key = (r, c) => r + '|' + c, changed = new Set(t.changed.map(([r, c]) => key(r, c)));
  const why = new Map(reasons.filter((r) => r.table === a.id).map((r) => [key(r.row, r.col), r]));
  const diff = a.cells.map((row, r) => row.map((v, c) => (changed.has(key(r, c)) ? b.cells[r][c] - v : 0)));
  const all = [...a.cells, ...b.cells].flat().filter(finite), lo = Math.min(...all), hi = Math.max(...all), most = Math.max(...diff.flat().map(Math.abs)) || 1;
  const digits = Math.min(4, Math.max(a.decimals, most < 0.1 ? 3 : most < 1 ? 2 : 1));
  let mode = 'after', at = null;
  const wrap = h('div', { class: 'tablewrap', tabindex: '0', 'aria-label': `${a.title}, values` }), host = h('div', { class: 'graph' }), info = h('div', {}), key2 = h('p', { class: 'small muted' }), hint = h('p', { class: 'small muted' });
  const surface = rows > 1 && cols > 1 ? new Surface(host, (r, c) => pick(r, c)) : null; if (!surface) host.hidden = true;
  const tabs = h('div', { class: 'seg', role: 'group', 'aria-label': 'What to show' }, [['before', 'Before'], ['after', 'After'], ['diff', 'Difference']].map(([m, text]) => h('button', { 'data-m': m, onclick: () => { mode = m; draw(); } }, text)));
  let cells = new Map();
  function pick(r, c) {
    if (at) cells.get(key(...at))?.classList.remove('on'); at = [r, c]; cells.get(key(r, c)).classList.add('on'); if (surface) surface.select(r, c);
    const w = why.get(key(r, c)), ch = changed.has(key(r, c)), unit = a.units && a.units !== '-' ? ' ' + a.units : '';
    info.replaceChildren(h('h3', {}, 'This cell'), h('p', { class: 'muted small' }, `${a.y.label || 'Row'} ${a.y.text[r]}, ${a.x.label || 'column'} ${a.x.text[c]}`),
      h('p', { class: 'big' }, ch ? `${a.text[r][c]} → ${b.text[r][c]}` : a.text[r][c], h('span', { class: 'small muted' }, unit, ch ? '' : ', stays')),
      w ? h('dl', { class: 'facts' }, h('dt', {}, 'The logs asked for'), h('dd', {}, num(w.wish, digits)), h('dt', {}, 'Samples'), h('dd', {}, num(w.samples, 0)), h('dt', {}, 'Pulls or events'), h('dd', {}, w.events), h('dt', {}, 'Logs'), h('dd', {}, w.logs), w.limited_by ? [h('dt', {}, 'Held back by'), h('dd', {}, w.limited_by)] : null, w.mirrored ? [h('dt', {}, 'Note'), h('dd', {}, 'Same change as in the map you drove')] : null)
        : h('p', { class: 'muted' }, ch ? 'It goes back to its earlier value.' : 'Not changed. Usually there are too few samples here, or it is fine as it is.'));
  }
  function draw() {
    for (const x of tabs.children) x.setAttribute('aria-pressed', x.dataset.m === mode);
    const v = mode === 'before' ? a : b, scroll = [wrap.scrollLeft, wrap.scrollTop]; cells = new Map();
    const color = (r, c) => (mode === 'diff' ? Heat.at('diff', 0.5 + diff[r][c] / most / 2) : finite(v.cells[r][c]) ? Heat.at('value', (v.cells[r][c] - lo) / (hi - lo || 1)) : null);
    wrap.replaceChildren(h('table', { class: 'heat' }, h('thead', {}, h('tr', {}, h('th', {}), a.x.text.map((x) => h('th', { scope: 'col' }, x)))), h('tbody', {}, a.cells.map((row, r) => h('tr', {}, h('th', { scope: 'row' }, a.y.text[r]), row.map((_, c) => {
      const k = key(r, c), text = mode === 'diff' ? (changed.has(k) ? (diff[r][c] > 0 ? '+' : '−') + Math.abs(diff[r][c]).toFixed(digits) : '·') : v.text[r][c];
      const td = h('td', { class: [changed.has(k) && 'changed', !changed.has(k) && why.has(k) && 'held', at && key(...at) === k && 'on'].filter(Boolean).join(' ') }, h('button', { onclick: () => pick(r, c), title: `${a.y.text[r]} / ${a.x.text[c]}` }, text)), col = color(r, c);
      if (col) { td.style.background = Heat.css(col); td.style.color = Heat.ink(col); } cells.set(k, td); return td;
    }))))));
    [wrap.scrollLeft, wrap.scrollTop] = scroll;
    if (surface) surface.set({ z: mode === 'diff' ? diff : v.cells, ghost: mode === 'after' ? a.cells : null, changed: t.changed, xt: a.x.text, yt: a.y.text, xv: a.x.values, yv: a.y.values, xl: a.x.label, yl: a.y.label, kind: mode === 'diff' ? 'diff' : 'value', lo: mode === 'diff' ? -most : lo, hi: mode === 'diff' ? most : hi, fmt: (x) => num(x, digits) });
    hint.textContent = `Drag to turn, double-click to reset.${mode === 'after' ? ' Dashed: before.' : ''} Click a point to see its cell.`;
    key2.textContent = (mode === 'diff' ? 'Blue: lower than before. Red: higher.' : 'Darker or lighter blue: higher or lower value; before and after share one scale.') + ' Outlined: changed.' + (why.size > changed.size ? ' Dotted underline: the logs had something to say, but it stays.' : '');
  }
  draw(); if (t.changed.length) { pick(...t.changed.reduce((m, x) => (Math.abs(diff[x[0]][x[1]]) > Math.abs(diff[m[0]][m[1]]) ? x : m))); requestAnimationFrame(() => { const el = cells.get(key(...at)); if (el.offsetLeft + el.offsetWidth > wrap.clientWidth) wrap.scrollLeft = el.offsetLeft - wrap.clientWidth / 2; }); }
  redraws.push(draw);
  return h('section', { class: 'card' }, h('div', { class: 'row between' }, h('div', {}, h('h2', {}, a.title), h('p', { class: 'muted small' }, `${a.id}, ${t.changed.length} of ${rows * cols} cells change${a.units && a.units !== '-' ? ', ' + a.units : ''}. Down: ${a.y.label || 'rows'}. Across: ${a.x.label || 'columns'}.`), twins.length ? h('p', { class: 'small' }, `These tables are the same and change alike: ${twins.map((x) => `${x.before.title} (${x.before.id})`).join(', ')}.`) : null), tabs),
    h('div', { class: 'split' }, h('div', { class: 'grid' }, wrap, key2), h('div', { class: 'info' }, info), h('div', { class: 'solid' }, host, surface ? hint : null)));
}
let redraws = [];

/* The driven map first, tables that are equal in every cell once, and maps that only follow it folded away. */
function tableCards(tables, reasons) {
  const lead = new Set(reasons.filter((r) => !r.mirrored).map((r) => r.table)), follows = (t) => !lead.has(t.before.id) && reasons.some((r) => r.table === t.before.id);
  const groups = new Map(); for (const t of [...tables].sort((x, y) => follows(x) - follows(y))) { const k = JSON.stringify([t.before.cells, t.after.cells, t.before.x.text, t.before.y.text]); groups.set(k, [...(groups.get(k) || []), t]); }
  const all = [...groups.values()], card = ([t, ...twins]) => tableCard(t, reasons, twins), main = all.filter((g) => !follows(g[0])), rest = all.filter((g) => follows(g[0]));
  return [...main.map(card), rest.length ? h('details', { class: 'more' }, h('summary', {}, `The same change in ${rest.flat().length} other map(s)`), rest.map(card)) : null];
}

const PANELS = {
  boost: ['Boost', 'psi', [['boost', 'Boost'], ['boost_target', 'Target']]], load: ['Load', '%', [['load_actual', 'Load'], ['load_req', 'Request']]],
  knock: ['Knock correction', '°', [1, 2, 3, 4, 5, 6].map((n) => [`cyl${n}_timing_cor`, `Cyl. ${n}`])], wgdc: ['Wastegate duty', '%', [['wgdc_after_pid', 'After control'], ['wgdc_base', 'Base']]],
  trims: ['Fuel trims', '%', [['stft_b1', 'Bank 1'], ['stft_b2', 'Bank 2']]], lambda: ['Air/fuel ratio', '', [['lambda_b1', 'Bank 1'], ['lambda_b2', 'Bank 2']]], rail: ['Rail pressure', 'psi', [['rail_pressure', 'Rail']]], rpm: ['Engine speed', 'rpm', [['rpm', 'rpm']]],
};
const FIRST = { timing: ['knock', 'load', 'rpm'], fuel: ['trims', 'lambda', 'load'], wgdc: ['boost', 'wgdc', 'rpm'], load_target: ['load', 'boost', 'rail'] };
function pullCard(id, rev, pulls) {
  if (!pulls.length) return null;
  const score = (x) => (rev.rule === 'timing' ? -Math.min(0, ...x.pull.knock.filter(finite)) : rev.rule === 'wgdc' ? Math.abs(x.pull.boost_error_mean || 0) : x.pull.boost_peak || 0);
  const pick = h('select', { 'aria-label': 'Pull' }, pulls.map((x, i) => h('option', { value: i }, `${x.name}, ${num(x.pull.t_start, 0)} s: ${num(x.pull.rpm_from, 0)} to ${num(x.pull.rpm_to, 0)} rpm, gear ${num(x.pull.gear, 0)}`)));
  pick.value = String(pulls.indexOf(pulls.reduce((a, b) => (score(b) > score(a) ? b : a))));
  const strips = h('div', {}), more = h('button', { class: 'link', onclick: () => { full = !full; load(); } }); let full = false, turn = 0;
  async function load() {
    const mine = ++turn, x = pulls[pick.value]; more.textContent = full ? 'Fewer channels' : 'All channels';
    try {
      const d = await api(url('p', id, 'pull', x.log, x.n)); if (mine !== turn) return;
      const first = FIRST[rev.rule] || ['boost', 'load', 'knock'], names = (full ? [...first, ...Object.keys(PANELS).filter((k) => !first.includes(k))] : first).filter((k) => PANELS[k][2].some(([c]) => d.channels[c]));
      const made = [], move = (t) => made.forEach((m) => { m.strip.cursor(t); const i = t === null ? -1 : d.time.reduce((b, v, j) => (Math.abs(v - t) < Math.abs(d.time[b] - t) ? j : b), 0); m.outs.forEach(([o, vals]) => { o.textContent = i < 0 ? '' : num(vals[i], 1); }); });
      strips.replaceChildren(); names.forEach((k, n) => {
        const [title, unit, list] = PANELS[k], series = list.filter(([c]) => d.channels[c]).map(([c, name], i) => ({ name, color: `--s${i + 1}`, values: d.channels[c].values })), host = h('div', { class: 'panel' });
        const outs = [], legend = h('div', { class: 'legend' }, h('b', {}, `${title}${unit ? ', ' + unit : ''}`), series.map((s) => { const o = h('output'), i = h('i'); i.style.background = `var(${s.color})`; outs.push([o, s.values]); return h('span', {}, series.length > 1 ? [i, s.name, ' '] : null, o); }));
        strips.append(legend, host); made.push({ outs, strip: new Strip(host, { title, series, time: d.time, from: d.t_start, to: d.t_end, last: n === names.length - 1 }, move) });
      });
      redraws = redraws.filter((f) => !f.pull); const f = () => made.forEach((m) => m.strip.redraw()); f.pull = true; redraws.push(f);
    } catch (e) { strips.replaceChildren(h('p', { class: 'error' }, e.message)); }
  }
  pick.addEventListener('change', load); load();
  return h('section', { class: 'card' }, h('h2', {}, 'A pull from the logs behind it'), h('div', { class: 'row' }, h('div', { class: 'say' }, pick), more), strips, h('p', { class: 'small muted' }, 'Shaded: the pull. Time counts from its start.'));
}

async function revisionPage(id, n, show, alive) {
  redraws = [];
  const d = await api(url('p', id, 'r', n)); if (!alive()) return;
  const r = d.revision, name = `r${r.rev}`; crumbs([d.project.name, '#' + url('p', id)], [name]);
  const cells = d.tables.reduce((s, t) => s + t.changed.length, 0), done = () => route();
  const left = d.left, open = ['proposed', 'approved', 'exported'].includes(r.state) && (r.current || r.state === 'proposed'), reasons = [...(d.logs_first ? [`First the logs: ${d.logs_first}.`] : []), ...new Set(left.map((v) => v.what))];
  const notes = r.notes.filter((x) => !(open && d.left_out.length && x.startsWith('logs that a person left out')));
  const approve = h('button', { class: 'main', disabled: reasons.length > 0, onclick: () => ask({ title: `Approve ${name}?`, text: [r.summary, `${cells} cells change. It becomes the current revision; you can then export it.`], button: 'Approve', run: async () => { await api(url('p', id, 'r', r.rev, 'approve'), { bin: r.bin }); toast(`${name} is approved. Export it to flash it.`); done(); } }) }, 'Approve');
  const reject = h('button', { onclick: () => ask({ title: `Reject ${name}?`, text: 'It stays in the history. The AI sees your reason.', fields: [{ name: 'note', label: 'Why? (optional)', tall: true }], button: 'Reject', run: async (f) => { await api(url('p', id, 'r', r.rev, 'reject'), f); toast(`${name} is rejected.`); done(); } }) }, 'Reject');
  const save = h('button', { class: 'main', disabled: reasons.length > 0, onclick: () => ask({ title: `Export ${name}`, text: ['A new file is written; an existing one is never replaced.', 'The checksum is not corrected. Your flash tool has to do that before you flash.'], fields: [{ name: 'folder', label: 'Folder (full path)', value: localStorage.getItem('folder') || '', hint: '~/Desktop' }, { name: 'name', label: 'File name', value: d.export_name }], button: 'Write the file', run: async (f) => { const w = await api(url('p', id, 'r', r.rev, 'export'), f); localStorage.setItem('folder', f.folder); await done(); toast(`Written: ${w.path}. Fix the checksum before flashing.`); } }) }, r.exports.length ? 'Export again' : 'Export');
  const bar = r.state === 'proposed' ? [h('div', { class: 'say' }, reasons.length ? 'Can’t be approved: see the reasons above.' : `${cells} cells in ${d.tables.length} table(s). Nothing changes in the car until you flash.`), reject, approve]
    : (r.state === 'approved' || r.state === 'exported') && r.current ? [h('div', { class: 'say' }, reasons.length ? 'Can’t be exported: see the reasons above.' : r.exports.length ? `Exported as ${r.exports[r.exports.length - 1][0]}.` : 'Approved. Export writes a new bin for your flash tool.'), save] : null;
  show(h('div', { class: 'head' }, h('div', { class: 'row' }, h('h1', {}, `${name}: ${r.title}`), chip(...STATE[r.state]), r.current ? chip('current') : null), h('p', { class: 'muted small' }, `Changes r${r.parent}. Asked for by ${WHO[r.by]}, ${r.time} UTC.`, r.decided ? ` Decided by ${WHO[r.decided.by]}, ${r.decided.time} UTC.` : '')),
    r.override ? h('div', { class: 'box stop' }, h('p', {}, h('b', {}, 'A person switched off hard limits for this revision:')), h('ul', {}, [...new Set(r.override.what)].slice(0, 12).map((w) => h('li', {}, w)))) : null,
    open ? leftOut(d.left_out) : null,
    reasons.length && open ? h('div', { class: 'box stop' }, h('p', {}, h('b', {}, left.length ? `Not allowed right now, it breaks ${left.length} limit(s):` : 'Not possible right now:')), h('ul', {}, reasons.slice(0, 12).map((w) => h('li', {}, w)), reasons.length > 12 ? h('li', {}, `and ${reasons.length - 12} more`) : null)) : null,
    h('section', { class: 'card' }, h('p', { class: 'lead' }, r.about || r.summary), r.wish ? h('p', {}, h('b', {}, 'The wish: '), `map ${r.wish.slot}, ${r.wish.peak_load ? `highest load ${num(r.wish.peak_load)} %` : `${num(r.wish.boost_psi)} psi of boost`}.`) : null, r.about ? h('p', {}, r.summary) : null, r.note ? h('p', {}, h('b', {}, 'Your reason to reject it: '), r.note) : null, notes.length ? h('ul', {}, notes.map((x) => h('li', {}, x))) : null, d.outside ? h('p', { class: 'error' }, `${d.outside} bytes change outside every table.`) : null),
    d.findings.length ? h('section', { class: 'card' }, h('h2', {}, 'What the logs said when it was made'), findings(d.findings)) : null, ...tableCards(d.tables, d.reasons), pullCard(id, r, d.pulls), bar ? h('div', { class: 'decide' }, h('div', { class: 'row' }, bar)) : null);
}

addEventListener('hashchange', route);
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => redraws.forEach((f) => f()));
route();
