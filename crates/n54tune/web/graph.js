/* Drawing on canvas: the heat colours, the 3-D surface (before against after) and the log chart. No libraries. */
'use strict';
const Heat = (() => {
  const rgb = (h) => { const n = parseInt(h.slice(1), 16); return [n >> 16, (n >> 8) & 255, n & 255]; };
  const ramps = {
    light: { value: ['#eef5fe', '#b6d5f8', '#6aabf1', '#2370cd', '#0e3d7e'], diff: ['#1b64be', '#84b9f3', '#efefef', '#f3a49b', '#c63233'] },
    dark: { value: ['#1b2836', '#0f4a96', '#257de0', '#84b9f3', '#dcebfd'], diff: ['#6aabf1', '#1b56a0', '#383838', '#9c3a38', '#f28a84'] },
  };
  const dark = () => matchMedia('(prefers-color-scheme: dark)').matches;
  const at = (kind, f) => {
    const s = ramps[dark() ? 'dark' : 'light'][kind], p = Math.max(0, Math.min(1, f)) * (s.length - 1), k = Math.min(Math.floor(p), s.length - 2);
    const a = rgb(s[k]), b = rgb(s[k + 1]); return a.map((v, i) => Math.round(v + (b[i] - v) * (p - k)));
  };
  const lin = (c) => { c /= 255; return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; };
  const lum = (c) => 0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2]);
  const ink = (c) => (1.05 / (lum(c) + 0.05) >= (lum(c) + 0.05) / 0.053 ? '#fff' : '#0b0b0b');
  const css = (c) => `rgb(${c.join(',')})`;
  return { at, ink, css, dark };
})();

/* A canvas that fills its host, sharp on every screen, redrawn on resize and when the colours change. */
class Sheet {
  constructor(host, label) {
    this.host = host; this.cv = document.createElement('canvas'); this.cv.setAttribute('role', 'img'); this.cv.setAttribute('aria-label', label);
    host.append(this.cv); this.raf = 0; this.ro = new ResizeObserver(() => this.redraw()); this.ro.observe(host);
  }
  redraw() { if (!this.raf) this.raf = requestAnimationFrame(() => { this.raf = 0; this.start(); }); }
  color(name) { return getComputedStyle(this.host).getPropertyValue(name).trim(); }
  start() {
    const w = this.host.clientWidth, h = this.host.clientHeight, r = devicePixelRatio || 1; if (!w || !h) return;
    if (this.cv.width !== Math.round(w * r) || this.cv.height !== Math.round(h * r)) { this.cv.width = Math.round(w * r); this.cv.height = Math.round(h * r); }
    this.W = w; this.H = h; const c = this.cv.getContext('2d'); c.setTransform(r, 0, 0, r, 0, 0); c.clearRect(0, 0, w, h);
    c.font = '11px system-ui, sans-serif'; this.draw(c);
  }
}

const finite = (x) => typeof x === 'number' && Number.isFinite(x);
const YAW = -0.68, PITCH = 0.62;

/* The surface. set({z, ghost, changed, xt, yt, xv, yv, xl, yl, kind, lo, hi, fmt}): `z` drawn in heat colours, `ghost` (before) as a wire mesh,
   and a post from before to after on each changed cell. */
class Surface extends Sheet {
  constructor(host, onPick) {
    super(host, '3D graph of the table'); this.yaw = YAW; this.pitch = PITCH; this.zoom = 1; this.pick = null; this.points = [];
    let g = null;
    this.cv.addEventListener('pointerdown', (e) => { g = { x: e.clientX, y: e.clientY, yaw: this.yaw, pitch: this.pitch, far: 0 }; this.cv.setPointerCapture(e.pointerId); });
    this.cv.addEventListener('pointermove', (e) => {
      if (!g) return;
      const dx = e.clientX - g.x, dy = e.clientY - g.y; g.far = Math.max(g.far, Math.hypot(dx, dy)); if (g.far < 4) return;
      this.yaw = g.yaw + dx * 0.008; if (e.pointerType !== 'touch') this.pitch = Math.max(0.05, Math.min(1.5, g.pitch + dy * 0.008)); this.redraw();
    });
    this.cv.addEventListener('pointerup', (e) => {
      if (g && g.far < 4) {
        const b = this.cv.getBoundingClientRect(), x = e.clientX - b.left, y = e.clientY - b.top;
        const near = this.points.map((p) => ({ p, d: Math.hypot(p.x - x, p.y - y) })).sort((a, c) => a.d - c.d)[0];
        if (near && near.d < 18) onPick(near.p.r, near.p.c);
      }
      g = null;
    });
    this.cv.addEventListener('pointercancel', () => { g = null; });
    this.cv.addEventListener('dblclick', () => { this.yaw = YAW; this.pitch = PITCH; this.zoom = 1; this.redraw(); });
    this.cv.addEventListener('wheel', (e) => { if (!e.ctrlKey && document.activeElement !== this.cv) return; e.preventDefault(); this.zoom = Math.max(0.6, Math.min(3, this.zoom * (e.deltaY < 0 ? 1.1 : 0.91))); this.redraw(); }, { passive: false });
  }
  set(d) { this.d = d; this.redraw(); }
  select(r, c) { this.pick = { r, c }; this.redraw(); }
  project(x, y, z) {
    const ca = Math.cos(this.yaw), sa = Math.sin(this.yaw), cp = Math.cos(this.pitch), sp = Math.sin(this.pitch);
    const x1 = x * ca + z * sa, z1 = -x * sa + z * ca; return [this.W / 2 + x1 * this.sc, this.H / 2 - 4 - (y * cp - z1 * sp) * this.sc, y * sp + z1 * cp];
  }
  draw(ctx) {
    const d = this.d; if (!d) return;
    const rows = d.z.length, cols = d.z[0].length, HT = 0.72, fy = -HT / 2;
    this.sc = Math.min((this.W - 90) / 1.42, (this.H - 50) / 1.35) * this.zoom;
    const place = (v, n) => { const ok = v.length === n && v.every((x, i) => finite(x) && (i === 0 || x > v[i - 1])); return Array.from({ length: n }, (_, i) => (n === 1 ? 0 : (ok ? (v[i] - v[0]) / (v[n - 1] - v[0]) : i / (n - 1)) - 0.5)); };
    const X = place(d.xv, cols), Z = place(d.yv, rows), span = d.hi - d.lo || 1, norm = (v) => (finite(v) ? (v - d.lo) / span : 0), Y = (v) => norm(v) * HT + fy;
    const mesh = (t) => t.map((row, r) => row.map((v, c) => this.project(X[c], Y(v), Z[r])));
    const line = this.color('--line2'), ink = this.color('--ink2'), mark = this.color('--mark');
    const path = (ps) => { ctx.beginPath(); ps.forEach((p, i) => (i ? ctx.lineTo(p[0], p[1]) : ctx.moveTo(p[0], p[1]))); };
    const corners = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(([x, z]) => ({ x, z, p: this.project(x, fy, z) }));
    const near = corners.reduce((a, b) => (b.p[2] > a.p[2] ? b : a)), left = corners.reduce((a, b) => (b.p[0] < a.p[0] ? b : a));
    // floor and the two back walls
    ctx.lineWidth = 1; ctx.strokeStyle = line; ctx.globalAlpha = 0.6;
    path([...corners, corners[0]].map((c) => c.p)); ctx.stroke();
    for (const [x0, z0, x1, z1] of [[-near.x, -near.z, near.x, -near.z], [-near.x, -near.z, -near.x, near.z]]) {
      for (const f of [0.5, 1]) { path([this.project(x0, fy + f * HT, z0), this.project(x1, fy + f * HT, z1)]); ctx.stroke(); }
      path([this.project(x0, fy, z0), this.project(x0, fy + HT, z0)]); ctx.stroke(); path([this.project(x1, fy, z1), this.project(x1, fy + HT, z1)]); ctx.stroke();
    }
    ctx.globalAlpha = 1;
    // the surface, far pieces first
    const P = mesh(d.z), quads = [];
    for (let r = 0; r < rows - 1; r++) for (let c = 0; c < cols - 1; c++) {
      const q = [P[r][c], P[r][c + 1], P[r + 1][c + 1], P[r + 1][c]], v = (norm(d.z[r][c]) + norm(d.z[r][c + 1]) + norm(d.z[r + 1][c + 1]) + norm(d.z[r + 1][c])) / 4;
      quads.push({ q, v, far: q.reduce((s, p) => s + p[2], 0) });
    }
    quads.sort((a, b) => a.far - b.far); ctx.lineJoin = 'round';
    for (const k of quads) { path([...k.q, k.q[0]]); ctx.fillStyle = Heat.css(Heat.at(d.kind, k.v)); ctx.fill(); ctx.strokeStyle = Heat.dark() ? 'rgba(0,0,0,.45)' : 'rgba(20,40,80,.25)'; ctx.lineWidth = 0.7; ctx.stroke(); }
    if (d.ghost) {
      const G = mesh(d.ghost); ctx.strokeStyle = mark; ctx.lineWidth = 1.6;
      for (const [r, c] of d.changed) {
        // only around what changed: the old mesh lines, and a post from old to new
        ctx.globalAlpha = 0.5; ctx.setLineDash([4, 3]);
        for (const [a, b] of [[r, c - 1], [r, c + 1], [r - 1, c], [r + 1, c]]) if (G[a] && G[a][b]) { path([G[r][c], G[a][b]]); ctx.stroke(); }
        ctx.setLineDash([]); ctx.globalAlpha = 1; path([G[r][c], P[r][c]]); ctx.stroke();
      }
    }
    ctx.fillStyle = mark; for (const [r, c] of d.changed) { ctx.beginPath(); ctx.arc(P[r][c][0], P[r][c][1], 2.6, 0, 7); ctx.fill(); }
    this.points = P.flatMap((row, r) => row.map((p, c) => ({ r, c, x: p[0], y: p[1] })));
    if (this.pick && P[this.pick.r] && P[this.pick.r][this.pick.c]) { const p = P[this.pick.r][this.pick.c]; ctx.beginPath(); ctx.arc(p[0], p[1], 7, 0, 7); ctx.strokeStyle = this.color('--s2'); ctx.lineWidth = 3; ctx.stroke(); }
    // labels: value scale at the left, ticks along the two near edges
    ctx.fillStyle = ink; ctx.textBaseline = 'middle'; const taken = [];
    const put = (t, x, y, align) => {
      const w = ctx.measureText(t).width, x0 = align === 'center' ? x - w / 2 : align === 'right' ? x - w : x, b = [x0 - 4, y - 7, x0 + w + 4, y + 7];
      if (b[0] < 0 || b[2] > this.W || taken.some((q) => b[0] < q[2] && q[0] < b[2] && b[1] < q[3] && q[1] < b[3])) return; taken.push(b); ctx.textAlign = align; ctx.fillText(t, x, y);
    };
    for (const f of [0, 0.5, 1]) { const p = this.project(left.x, fy + f * HT, left.z); put(d.fmt(d.lo + f * span), p[0] - 8, p[1], 'right'); }
    const ox = Math.sign(near.x), oz = Math.sign(near.z);
    const edge = (n, at, text, name, end) => { for (const i of [0, n - 1, ...Array.from({ length: n }, (_, k) => k)]) { const p = at(i); put(text[i] || '', p[0], p[1] + 6, 'center'); } if (name) put(name, end[0], end[1] + 24, 'center'); };
    edge(cols, (i) => this.project(X[i], fy, near.z + oz * 0.05), d.xt, d.xl, this.project(0, fy, near.z + oz * 0.12));
    edge(rows, (i) => this.project(near.x + ox * 0.07, fy, Z[i]), d.yt, d.yl, this.project(near.x + ox * 0.16, fy, 0));
  }
}

/* One strip of the log chart: lines of one unit over time. A shared cursor `t` runs through all strips. */
class Strip extends Sheet {
  constructor(host, d, onMove) {
    super(host, d.title + ' over time'); this.d = d; this.t = null;
    const move = (e) => { const b = this.cv.getBoundingClientRect(), x = e.clientX - b.left; onMove(this.t0 + Math.max(0, Math.min(1, (x - this.L) / this.w)) * (this.t1 - this.t0)); };
    this.cv.addEventListener('pointermove', move); this.cv.addEventListener('pointerdown', move); this.cv.addEventListener('pointerleave', () => onMove(null)); this.redraw();
  }
  cursor(t) { this.t = t; this.redraw(); }
  draw(ctx) {
    const { time, series, from, to } = this.d, B = this.d.last ? 22 : 8, T = 8; this.L = 48; this.w = this.W - this.L - 10; const h = this.H - T - B;
    this.t0 = time[0]; this.t1 = time[time.length - 1];
    const all = series.flatMap((s) => s.values.filter(finite)); if (!all.length || this.t1 <= this.t0) return;
    let lo = Math.min(...all), hi = Math.max(...all); if (hi === lo) { lo -= 1; hi += 1; }
    const raw = (hi - lo) / 4, mag = 10 ** Math.floor(Math.log10(raw)), step = [1, 2, 2.5, 5, 10].map((k) => k * mag).find((k) => k >= raw); lo = Math.floor(lo / step) * step; hi = Math.ceil(hi / step) * step;
    const x = (t) => this.L + ((t - this.t0) / (this.t1 - this.t0)) * this.w, y = (v) => T + h - ((v - lo) / (hi - lo)) * h;
    ctx.fillStyle = this.color('--shade'); ctx.fillRect(x(from), T, x(to) - x(from), h);
    ctx.textBaseline = 'middle'; ctx.textAlign = 'right'; ctx.lineWidth = 1;
    for (let v = lo; v <= hi + step / 2; v += step) { ctx.strokeStyle = this.color('--grid'); ctx.beginPath(); ctx.moveTo(this.L, y(v)); ctx.lineTo(this.L + this.w, y(v)); ctx.stroke(); ctx.fillStyle = this.color('--ink2'); ctx.fillText(String(+v.toFixed(3)), this.L - 7, y(v)); }
    if (this.d.last) { ctx.textAlign = 'center'; const s = this.t1 - this.t0, k = s > 20 ? 5 : s > 8 ? 2 : 1; for (let t = 0; t + from <= this.t1; t += k) ctx.fillText(`${t} s`, x(from + t), this.H - 8); }
    ctx.lineWidth = 2; ctx.lineJoin = 'round';
    for (const s of series) { ctx.strokeStyle = this.color(s.color); ctx.beginPath(); let pen = false; s.values.forEach((v, i) => { if (!finite(v)) { pen = false; return; } if (pen) ctx.lineTo(x(time[i]), y(v)); else ctx.moveTo(x(time[i]), y(v)); pen = true; }); ctx.stroke(); }
    if (this.t !== null) { ctx.strokeStyle = this.color('--ink2'); ctx.lineWidth = 1; ctx.beginPath(); ctx.moveTo(x(this.t), T); ctx.lineTo(x(this.t), T + h); ctx.stroke(); }
  }
}
