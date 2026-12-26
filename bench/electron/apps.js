// The screens of examples/scenes/apps.rs, the way the platform is fastest at them.
const el = (cls, css, text) => { const e = document.createElement('div'); if (cls) e.className = cls; if (css) e.style.cssText = css; if (text != null) e.textContent = text; return e };
const style = s => document.head.append(Object.assign(document.createElement('style'), { textContent: s }));

// ---- Chat: every message is there, but `content-visibility` leaves out those far away. New words change only the last block. ----
const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;');
const inline = s => esc(s).replace(/`([^`]+)`/g, '<code>$1</code>').replace(/\*\*([^*]+)\*\*/g, '<b>$1</b>').replace(/\*([^*]+)\*/g, '<em>$1</em>').replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a>$1</a>');
const block = b => b.startsWith('## ') ? `<h2>${inline(b.slice(3))}</h2>` : b.startsWith('- ') ? '<ul>' + b.split('\n').map(l => `<li>${inline(l.slice(2))}</li>`).join('') + '</ul>'
  : b.startsWith('```') ? `<pre>${esc(b.replace(/^```\n|\n```$/g, ''))}</pre>` : `<p>${inline(b)}</p>`;
function answer(i) {
  const s = k => PROSE[(i * 5 + k * 7) % PROSE.length];
  return [`${s(0)} ${s(1)}\n\n- ${s(2)}\n- ${s(3)}\n- ${s(4)}\n\nMore in [the guide](https://example.com).`,
    `## Part ${i}\n\n${s(0)} ${s(1)} ${s(2)}\n\n\`\`\`\nfn part_${i}(x: u32) -> u32 {\n    x.wrapping_mul(31) + ${i}\n}\n\`\`\`\n\n${s(3)}`,
    `${s(0)} ${s(1)} ${s(2)} ${s(3)} ${s(4)}`][(i >> 1) % 3];
}
function chat() {
  style(`#l{position:absolute;inset:0;overflow-y:auto}.m{content-visibility:auto;contain-intrinsic-size:auto 170px;padding:12px 24px;font:400 15px/1.55 IV}.m>div{width:760px;margin:0 auto}
.u{display:flex;justify-content:flex-end}.u span{background:#22252D;border-radius:18px;padding:10px 16px}.a>*{margin:0 0 11.25px}.a>:last-child{margin:0}.a h2{font-size:21px;line-height:1.3;font-weight:650}.a ul{padding-left:20px}.a li{margin-bottom:5px}
.a code{background:#80808029;border-radius:4px;padding:1px 4px;font:13.5px JetBrains Mono}.a pre{background:#80808029;border-radius:8px;padding:10px 14px;font:13.5px/1.5 JetBrains Mono}.a b{font-weight:700}.a a{color:#5BA0FF}`);
  const N = 10000, l = el(); l.id = 'l'; let s = '';
  for (let i = 0; i < N; i++) s += i % 2 ? `<div class=m><div class=a>${i == N - 1 ? '' : answer(i).split('\n\n').map(block).join('')}</div></div>` : `<div class=m><div class=u><span>Can you explain how part ${i} works, and what I should look at first?</span></div></div>`;
  l.innerHTML = s; document.body.append(l); l.scrollTop = 1e9;
  const words = [];
  for (let i = 0; i < 40; i++) { const all = [0, 1, 2, 3].flatMap(k => PROSE[(i * 5 + k * 7) % PROSE.length].split(' ')).slice(0, 60); all.forEach((w, k) => words.push(w + (k + 1 == all.length ? '\n\n' : ' '))) }
  const out = l.lastChild.firstChild, start = performance.now(); let n = 0, open = null, text = '';
  const tick = () => {
    const due = Math.floor((performance.now() - start) / 5);
    if (due > n) {
      for (; n < due; n++) {
        if (n % words.length == 0) { out.textContent = ''; open = null; text = '' }
        if (!open) { open = document.createElement('p'); out.append(open); text = '' }
        text += words[n % words.length];
        if (text.endsWith('\n\n')) { open.innerHTML = inline(text.trimEnd()); open = null }
      }
      if (open) open.innerHTML = inline(text);
      l.scrollTop = 1e9;
    }
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
}

// ---- Table: typed arrays, only the rows in view, and only text that changed is written. ----
function table() {
  const N = 1000000, price = new Uint32Array(N), was = new Uint32Array(N), order = new Uint32Array(N); let rnd = 1;
  for (let i = 0; i < N; i++) { price[i] = was[i] = 2000000 - i; order[i] = i }
  const random = () => (rnd = Math.imul(rnd, 1664525) + 1013904223 >>> 0) >>> 8;
  const before = (a, p, id) => price[a] > p || price[a] == p && a < id;
  const point = (lo, hi, p, id) => { while (lo < hi) { const m = lo + hi >> 1; if (before(order[m], p, id)) lo = m + 1; else hi = m } return lo };
  const change = () => { for (let k = 0; k < 100; k++) {
    const at = random() % (k % 10 ? 100 : N), by = random() % 81, id = order[at], p = Math.min(2000000, Math.max(1000, price[id] + by - 40));
    was[id] = price[id]; price[id] = p;
    const up = point(0, at, p, id), down = point(at + 1, N, p, id) - 1;
    if (up < at) { order.copyWithin(up + 1, up, at); order[up] = id } else { order.copyWithin(at, at + 1, down + 1); order[down] = id }
  } };
  const NAMES = ['Alder Works', 'Borealis', 'Cobalt Labs', 'Dune & Sons', 'Ember Systems', 'Fjord Marine', 'Granite Rail', 'Harbor Foods'], PLACES = ['Zurich', 'Tokyo', 'Oslo', 'Lisbon'];
  style(`#h,.r{display:grid;grid-template-columns:110px 130px 1fr 140px 140px 160px 120px;align-items:center;font:450 13px/18px IV}#h{height:38px;background:#16181D;color:#9AA0AC}.r{position:absolute;left:0;right:0;height:28px;contain:strict;border-bottom:1px solid #FFFFFF0D}
.r>div,#h>div{padding:0 14px;white-space:nowrap;overflow:hidden}.x{text-align:right}.qq{color:#9AA0AC}#t{position:absolute;inset:38px 0 0 0;overflow-y:auto}`);
  const head = el(); head.id = 'h'; ['Rank', 'Symbol', 'Company', 'Price', 'Change', 'Volume', 'Market'].forEach((t, i) => head.append(el([0, 3, 4, 5].includes(i) ? 'x' : '', '', t)));
  const t = el(), space = el('', `position:relative;height:${N * 28}px`); t.id = 't'; t.append(space); document.body.append(head, t);
  const rows = Array.from({ length: Math.ceil(screen.height / 28) + 2 }, () => { const r = el('r'), c = ['x qq', '', '', 'x', 'x', 'x qq', 'qq'].map(k => { const c = el(k); c.append(''); r.append(c); return c }); space.append(r); return { r, c, t: c.map(c => c.firstChild), id: -1, was: -1, now: -1, i: -1, hot: '' } });
  const show = () => {
    const first = Math.floor(t.scrollTop / 28);
    rows.forEach((r, k) => {
      const i = first + k, id = order[i], a = was[id], b = price[id];
      if (r.i != i) { r.i = i; r.r.style.top = i * 28 + 'px'; r.t[0].data = i + 1 }
      if (r.id != id) { r.id = id; const n = NAMES[id % 8]; r.t[1].data = n.slice(0, 3).toUpperCase() + id; r.t[2].data = n + ' ' + (id >> 3); r.t[5].data = id * 7919 % 9999991; r.t[6].data = PLACES[id % 4] }
      if (r.was != a || r.now != b) {
        r.was = a; r.now = b; r.t[3].data = (b / 100).toFixed(2); r.t[4].data = (b < a ? '' : '+') + ((b - a) / 100).toFixed(2);
        const hot = b < a ? '#F27A7A' : '#5BD6A2'; if (r.hot != hot) r.c[3].style.color = r.c[4].style.color = r.hot = hot;
      }
    });
  };
  const tick = () => { change(); show(); requestAnimationFrame(tick) }; requestAnimationFrame(tick);
}

// ---- Graph: everything is built once, the camera is one transform. With `will-change` the browser
// cannot keep up drawing the tiles of something this big and leaves holes, so it is without. ----
function graph() {
  const COLS = 100, place = i => { const h = Math.imul(i, 2654435761) >>> 16; return [i % COLS * 230 + h % 50, Math.floor(i / COLS) * 130 + Math.floor(h / 50) % 50] };
  style(`#w{position:absolute;left:0;top:0;width:23000px;height:6500px;transform-origin:0 0}.e{position:absolute;background:#3A3F4B}.n{position:absolute;width:160px;height:56px;border-radius:12px;padding:0 12px;display:flex;align-items:center;gap:10px;background:#1B1E25;border:1px solid #343945;contain:strict}
.n i{width:28px;height:28px;border-radius:8px;flex:none}.n b{display:block;font:620 13px/18px IV;white-space:nowrap}.n u{display:block;text-decoration:none;font:450 11px/15px IV;color:#9AA0AC;white-space:nowrap}`);
  let s = ''; const wire = (x, y, w, h) => { s += `<div class=e style="left:${x}px;top:${y}px;width:${Math.max(2, w)}px;height:${Math.max(2, h)}px"></div>` };
  for (let i = 0; i < 5000 - COLS; i++) { let [ax, ay] = place(i), [bx, by] = place(i + COLS); ax += 160; ay += 28; by += 28; const mid = Math.max(ax, bx + 160) + 14; wire(ax, ay, mid - ax, 2); wire(mid, ay, 2, by - ay); wire(bx + 160, by, mid - bx - 158, 2) }
  for (let i = 0; i < 5000; i++) { const [x, y] = place(i); s += `<div class=n style="left:${x}px;top:${y}px"><i style="background:${['#5BD6A2', '#F2B661', '#7DB8FF', '#F27A7A'][i % 4]}"></i><div><b>Node ${i}</b><u>${i * 7919 % 1000} events</u></div></div>` }
  const w = el(); w.id = 'w'; w.innerHTML = s; document.body.append(w);
  const start = performance.now();
  const tick = () => { const t = (performance.now() - start) / 1000, x = 11500 + 8000 * Math.sin(t * .31), y = 3250 + 1100 * Math.sin(t * .47), k = .65 + .35 * Math.cos(t * .8);
    w.style.transform = `translate(${innerWidth / 2 - x * k}px,${innerHeight / 2 - y * k}px) scale(${k})`; requestAnimationFrame(tick) };
  requestAnimationFrame(tick);
}

// ---- Page: plain text in a page. Blocks far away are left out by `content-visibility`. ----
function page() {
  style(`#l{position:absolute;inset:0;overflow-y:auto;color:#D5D8DE;font:400 17px/28px IV}#l>*{content-visibility:auto;contain-intrinsic-size:auto 130px;width:760px;margin:0 auto;padding:9px 0}#l h1{font:700 28px/39px IV;color:#F3F4F6;padding:18px 0}`);
  const l = el(); l.id = 'l'; let s = '';
  for (let i = 0; i < 4000; i++) s += i % 8 ? '<p>' + Array.from({ length: 4 + i % 4 }, (_, k) => PROSE[(i * 5 + k * 7) % PROSE.length].replace(/[*`]/g, '')).join(' ') + '</p>' : `<h1>Chapter ${i / 8 + 1}</h1>`;
  l.innerHTML = s; document.body.append(l);
}
