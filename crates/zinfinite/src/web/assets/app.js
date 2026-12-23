// The browser half: an xterm.js screen fed by the server's terminal bytes, and a picture.
// Everything about the game is decided on the server.
(() => {
  'use strict';
  const $ = (id) => document.getElementById(id);
  const touch = matchMedia('(pointer: coarse)').matches;
  const term = new Terminal({
    scrollback: 0,
    fontFamily: 'ui-monospace, "DejaVu Sans Mono", Menlo, Consolas, monospace',
    fontSize: matchMedia('(max-width: 600px)').matches ? 13 : 16,
    theme: { background: '#000000' },
  });
  const fit = new FitAddon.FitAddon();
  term.loadAddon(fit);
  term.open($('term'));

  let ws = null;
  let done = false;
  let boot = null; // set while the program restarts
  let delay = 500;
  const send = (m) => { if (ws && ws.readyState === 1) ws.send(JSON.stringify(m)); };
  const resize = () => send({ t: 'resize', cols: term.cols, rows: term.rows });
  // After leaving, any key or a tap comes back.
  const comeBack = () => { if (done) { done = false; connect(); return true; } return false; };
  term.onData((d) => { if (!comeBack()) send({ t: 'data', d }); });
  $('term').addEventListener('click', comeBack);
  term.onResize(resize);
  new ResizeObserver(() => fit.fit()).observe($('term'));
  fit.fit();

  // Without this xterm turns the wheel into arrow keys, which would walk the history.
  let wheel = 0;
  const scrollBy = (dy) => {
    wheel += dy;
    for (; Math.abs(wheel) >= 40; wheel -= Math.sign(wheel) * 40) send({ t: 'wheel', up: wheel < 0 });
  };
  term.attachCustomWheelEventHandler((e) => {
    scrollBy(e.deltaMode === 1 ? e.deltaY * 20 : e.deltaY);
    return false;
  });
  let lastY = null;
  $('term').addEventListener('touchstart', (e) => { lastY = e.touches[0].clientY; }, { passive: true });
  $('term').addEventListener('touchmove', (e) => {
    const y = e.touches[0].clientY;
    if (lastY !== null) scrollBy((lastY - y) * 2);
    lastY = y;
  }, { passive: true });

  // Phones: a real text field, because soft keyboards do not send dependable key events.
  // It holds a sentinel space so that backspace on an "empty" field is still noticed.
  if (touch) {
    const keys = $('keys');
    let sent = ' ';
    const reset = () => { keys.value = sent = ' '; };
    reset();
    $('keyform').hidden = false;
    term.textarea.setAttribute('inputmode', 'none');
    term.textarea.readOnly = true;
    $('term').addEventListener('click', () => keys.focus());
    keys.addEventListener('input', () => {
      const now = keys.value;
      let same = 0;
      while (same < now.length && same < sent.length && now[same] === sent[same]) same++;
      const d = '\x7f'.repeat([...sent.slice(same)].length) + now.slice(same);
      if (d && !comeBack()) send({ t: 'data', d });
      if (now === '') reset(); else sent = now;
    });
    $('keyform').addEventListener('submit', (e) => {
      e.preventDefault();
      if (!comeBack()) send({ t: 'data', d: '\r' });
      reset();
      keys.focus();
    });
  } else {
    term.focus();
  }

  const backgrounds = { blue: '#0000aa' };
  const theme = (name) => {
    const bg = backgrounds[name] || '#000000';
    term.options.theme = { background: bg };
    document.documentElement.style.setProperty('--bg', bg);
    const fg = { green: '#33ff66', amber: '#ffb000', blue: '#ffffff' }[name] || '#cccccc';
    document.documentElement.style.setProperty('--fg', fg);
  };

  // Two stacked images; the new one fades in over the old once it has loaded.
  const layers = document.querySelectorAll('#frame img');
  let front = 0;
  let wanted = null;
  const picture = (id, caption) => {
    wanted = id;
    if (!id) {
      $('frame').hidden = $('caption').hidden = true;
      showPane();
      layers.forEach((l) => { l.classList.remove('shown'); l.removeAttribute('src'); });
      return;
    }
    const next = layers[1 - front];
    next.onload = () => {
      if (wanted !== id) return;
      $('frame').hidden = $('caption').hidden = false;
      showPane();
      next.classList.add('shown');
      layers[front].classList.remove('shown');
      front = 1 - front;
      $('caption').textContent = caption || '';
      next.alt = caption || '';
    };
    next.src = '/picture/' + encodeURIComponent(id);
  };

  const showPane = () => { $('pane').hidden = $('frame').hidden && $('map').hidden; };
  $('pane').addEventListener('click', () => { if (!$('map').hidden) { $('pane').classList.toggle('map'); center(); } });

  // The map: boxes on the grid the server chose, joined from the side each exit leaves by.
  const W = 116, H = 46, DX = 156, DY = 86, PAD = 34;
  const svgEl = (tag, attrs, parent, text) => {
    const e = document.createElementNS('http://www.w3.org/2000/svg', tag);
    for (const k in attrs) e.setAttribute(k, attrs[k]);
    if (text !== undefined) e.textContent = text;
    if (parent) parent.append(e);
    return e;
  };
  const SIDE = {
    north: [0, -1], south: [0, 1], east: [1, 0], west: [-1, 0],
    northeast: [1, -1], northwest: [-1, -1], southeast: [1, 1], southwest: [-1, 1],
    up: [0.5, -1], down: [-0.5, 1],
  };
  const middle = (r) => [PAD + r.x * DX + W / 2, PAD + r.y * DY + H / 2];
  // Where an exit meets the wall, and the way it points. Named ways ("the hut") use the nearest side.
  const port = (r, label, to) => {
    const [x, y] = middle(r);
    let s = SIDE[label];
    if (!s) {
      const dx = to ? to.x - r.x : 1, dy = to ? to.y - r.y : 0;
      s = Math.abs(dy) >= Math.abs(dx) && dy ? [-0.4 * Math.sign(dy), Math.sign(dy)] : [Math.sign(dx) || 1, 0.5];
    }
    const p = [x + s[0] * W / 2, y + s[1] * H / 2];
    const flat = Math.abs(s[1]) === 1 && Math.abs(s[0]) < 1;
    const d = flat ? [0, s[1]] : Math.abs(s[1]) < 1 ? [s[0], 0] : [s[0] * 0.7, s[1] * 0.7];
    return { p, d };
  };
  const names = (label) => label && !(label in SIDE && label !== 'up' && label !== 'down') && label !== 'back';
  const tag = (svg, { p, d }, label) => {
    if (names(label)) svgEl('text', { class: 'tag', x: p[0] + d[0] * 16 + 8, y: p[1] + d[1] * 12 }, svg, label === 'up' ? 'U' : label === 'down' ? 'D' : label.length > 14 ? label.slice(0, 13) + '.' : label);
  };
  const fold = (name) => {
    const lines = [''];
    for (const word of name.split(' ')) {
      const last = lines[lines.length - 1];
      if (last && (last + ' ' + word).length > 13) lines.push(word); else lines[lines.length - 1] = (last + ' ' + word).trim();
    }
    const short = lines.slice(0, 2).map((l) => (l.length > 14 ? l.slice(0, 13) + '.' : l));
    if (lines.length > 2) short[1] = short[1].slice(0, 13).replace(/( of| the| and)?\W*$/, '') + '.';
    return short;
  };
  const center = () => {
    const here = $('map').querySelector('.here');
    if (!here) return;
    const box = $('map').getBoundingClientRect(), r = here.getBoundingClientRect();
    $('map').scrollLeft += r.left + r.width / 2 - box.left - box.width / 2;
    $('map').scrollTop += r.top + r.height / 2 - box.top - box.height / 2;
  };
  let latest = null;
  const drawMap = (m) => {
    latest = m;
    $('map').hidden = !m;
    showPane();
    if (!m) { $('pane').classList.remove('map'); $('map').replaceChildren(); return; }
    const w = Math.max(...m.rooms.map((r) => r.x)) * DX + W + PAD * 2;
    const h = Math.max(...m.rooms.map((r) => r.y)) * DY + H + PAD * 2;
    // Shrink to fit, but not until it can't be read; after that it scrolls.
    const room = $('map').getBoundingClientRect();
    const scale = Math.min(1, Math.max(0.6, Math.min((room.width - 4) / w, (room.height - 4) / h)));
    const svg = svgEl('svg', { viewBox: `0 0 ${w} ${h}`, width: w * scale, height: h * scale });
    for (const l of m.links) {
      const a = m.rooms[l.a], b = m.rooms[l.b];
      const s = port(a, l.out, b), t = port(b, l.back, a);
      if (l.tag) {
        for (const [q, label] of [[s, l.out], [t, l.back]]) {
          const e = [q.p[0] + q.d[0] * 14, q.p[1] + q.d[1] * 14];
          const g = svgEl('g', {}, svg);
          svgEl('path', { d: `M${q.p} L${e}` }, g);
          svgEl('text', { class: 'tag far', x: e[0] + q.d[0] * 7, y: e[1] + q.d[1] * 7 }, g, l.tag);
          svgEl('title', {}, g, `${label || 'from'}: ${(q === s ? b : a).name}${l.shut ? ' (shut)' : ''}`);
        }
        continue;
      }
      const gap = Math.hypot(t.p[0] - s.p[0], t.p[1] - s.p[1]);
      const pull = Math.min(90, gap * 0.45);
      const c = [s.p[0] + s.d[0] * pull, s.p[1] + s.d[1] * pull, t.p[0] + t.d[0] * pull, t.p[1] + t.d[1] * pull];
      const line = svgEl('path', { d: `M${s.p} C${c} ${t.p}` }, svg);
      if (l.shut) {
        line.setAttribute('stroke-dasharray', '8 4');
        svgEl('title', {}, line, 'shut');
      }
      tag(svg, s, l.out);
      tag(svg, t, l.back);
    }
    for (const y of m.ways) {
      const s = port(m.rooms[y.room], y.label);
      const e = [s.p[0] + s.d[0] * 18, s.p[1] + s.d[1] * 18];
      const g = svgEl('g', {}, svg);
      svgEl('path', { class: 'way', d: `M${s.p} L${e}` }, g);
      svgEl('text', { class: 'tag', x: e[0] + s.d[0] * 6, y: e[1] + s.d[1] * 6 }, g, '?');
      svgEl('title', {}, g, y.label + (y.hint ? ': ' + y.hint : '') + (y.shut ? ' (shut)' : ''));
    }
    for (const r of m.rooms) {
      const g = svgEl('g', r.here ? { class: 'here' } : {}, svg);
      const [x, y] = middle(r);
      svgEl('rect', { x: x - W / 2, y: y - H / 2, width: W, height: H }, g);
      const lines = fold(r.name);
      lines.forEach((t, i) => svgEl('text', { x, y: y + (i - (lines.length - 1) / 2) * 16 }, g, t));
      svgEl('title', {}, g, r.name);
    }
    const box = document.createElement('div');
    box.append(svg);
    for (const l of m.links.filter((l) => l.tag)) {
      const line = document.createElement('div');
      line.className = 'key';
      line.textContent = `${l.tag}: ${m.rooms[l.a].name} \u2013 ${m.rooms[l.b].name}, too far apart to draw`;
      box.append(line);
    }
    $('map').replaceChildren(box);
    center();
  };
  new ResizeObserver(() => { if (latest) drawMap(latest); }).observe($('left'));

  const connect = () => {
    ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/ws');
    ws.binaryType = 'arraybuffer';
    ws.onopen = () => {
      delay = 500;
      term.reset();
      // Alternate screen, as in a real terminal (the normal one reflows on resize
      // and can push the status line down), and bracketed paste.
      term.write('\x1b[?1049h\x1b[?2004h');
      fit.fit();
      resize();
    };
    ws.onmessage = (e) => {
      if (typeof e.data !== 'string') {
        term.write(new Uint8Array(e.data));
        return;
      }
      const m = JSON.parse(e.data);
      if (m.t === 'theme') theme(m.name);
      else if (m.t === 'picture') picture(m.id, m.caption);
      else if (m.t === 'map') drawMap(m.map);
      else if (m.t === 'bye') {
        done = true;
        term.write('\x1b[0m\x1b[2J\x1b[H\x1b[?25l' + m.reason.replace(/[\x00-\x1f\x7f-\x9f]/g, '') + '\r\nPress a key or tap here to come back.');
      }
    };
    ws.onclose = async () => {
      if (done || boot) return;
      term.write('\x1b7\x1b[1;1H\x1b[0;7m Reconnecting... \x1b[0m\x1b8');
      // A refused socket gives no status, so ask whether we are still signed in.
      try {
        if ((await fetch('/ping')).status === 401) { location.reload(); return; }
      } catch { /* the server is away; keep trying */ }
      setTimeout(connect, delay);
      delay = Math.min(delay * 2, 8000);
    };
  };
  connect();

  // Restarting. The page itself may be new too, so it is loaded again once a different run answers.
  const run = async () => {
    try {
      const r = await fetch('/ping', { cache: 'no-store' });
      if (r.status === 401) return 'signed out';
      return r.ok ? await r.text() : null;
    } catch { return null; }
  };
  const reboot = async () => {
    if (!ws || ws.readyState !== 1) return;
    boot = await run() || 'unknown';
    send({ t: 'reboot' });
    term.write('\x1b7\x1b[1;1H\x1b[0;7m Restarting... \x1b[0m\x1b8');
    for (;;) {
      await new Promise((r) => setTimeout(r, 400));
      const now = await run();
      if (now && now !== boot) { location.reload(); return; }
    }
  };
  $('more').addEventListener('click', () => { $('again').returnValue = ''; $('again').showModal(); });
  $('again').addEventListener('close', () => {
    const what = $('again').returnValue;
    if (what === 'reboot') reboot();
    else if (what) { if (!comeBack()) send({ t: what }); }
    (touch ? $('keys') : term).focus();
  });
})();
