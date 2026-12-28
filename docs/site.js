'use strict';
(() => {
const $ = (s, el = document) => el.querySelector(s), $$ = (s, el = document) => [...el.querySelectorAll(s)];
const still = matchMedia('(prefers-reduced-motion: reduce)').matches;

/* ── colours: a port of palette() in src/theme.rs ── */
const mix = (a, b, t) => a.map((v, i) => Math.round(v + (b[i] - v) * t));
const lum = c => c.map(v => (v /= 255) <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4).reduce((s, v, i) => s + v * [.2126, .7152, .0722][i], 0);
const contrast = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + .05) / (y + .05); };
const toHsl = c => {
  const [r, g, b] = c.map(v => v / 255), mx = Math.max(r, g, b), mn = Math.min(r, g, b), l = (mx + mn) / 2, d = mx - mn;
  if (d < 1e-6) return [0, 0, l];
  const h = mx === r ? (g - b) / d + (g < b ? 6 : 0) : mx === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [h * 60, l > .5 ? d / (2 - mx - mn) : d / (mx + mn), l];
};
const fromHsl = (h, s, l) => [0, 8, 4].map(n => { const k = (n + h / 30) % 12; return Math.round(255 * (l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1)))); });
const WHITE = [255, 255, 255], INK = [20, 20, 26];
const label = c => contrast(c, WHITE) >= contrast(c, INK) ? WHITE : INK;
function palette(raw, dark) {
  const bg = mix(dark ? [18, 18, 22] : [246, 246, 249], raw, dark ? .07 : .06);
  const [h, s, l0] = toHsl(raw);
  let l = l0, c = raw;
  for (let i = 0; i < 70 && contrast(c, bg) < 3; i++) { l += dark ? .015 : -.015; if (l < 0 || l > 1) break; c = fromHsl(h, s, l); }
  l = toHsl(c)[2];
  for (let i = 0; i < 70 && contrast(c, label(c)) < 4.5; i++) { l += dark ? .01 : -.01; if (l < 0 || l > 1) break; c = fromHsl(h, s, l); }
  return { bg, alt: dark ? mix(bg, WHITE, .07) : mix(bg, [0, 0, 0], .05), accent: c, on: label(c) };
}
const css = c => `rgb(${c.join(' ')})`;
const hex = s => [1, 3, 5].map(i => parseInt(s.slice(i, i + 2), 16));
const root = document.documentElement;
const night = matchMedia('(prefers-color-scheme: dark)');
let accentNow = '#FFB900';
function wear(accent) {
  accentNow = accent;
  const raw = hex(accent);
  root.style.setProperty('--raw', css(raw));
  root.style.setProperty('--on-raw', css(label(raw)));
  root.style.setProperty('--logo', css(palette(raw, night.matches).accent));
  for (const [k, dark] of [['d', true], ['l', false]]) for (const [n, v] of Object.entries(palette(raw, dark))) root.style.setProperty(`--${k}-${n}`, css(v));
  $('#panel').className = 'panel ' + (night.matches ? 'dark' : 'light');
}
night.addEventListener('change', () => wear(accentNow));

/* ── the bar ── */
const STYLES = [['rewrite', 'Rewrite'], ['professional', 'Professional'], ['casual', 'Casual'], ['polite', 'Polite'], ['shorter', 'Shorter'], ['fix', 'Fix']];
const STAR = '<svg aria-hidden="true"><use href="#star"/></svg>';
for (const p of $$('[data-bar]')) {
  const live = p.id === 'demo', tag = live ? 'button' : 'span';
  p.innerHTML = `<div class="chips">${STYLES.map(([k, l], i) => `<${tag} class="chip" ${live ? 'type="button"' : ''} data-style="${k}">${i ? '' : STAR}${l}</${tag}>`).join('')}</div>
    <div class="st busy">${STAR}Rewriting<span class="dots"><i></i><i></i><i></i></span></div>
    <div class="st done"><svg class="tick" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.5 8.5l3.7 3.7L13.5 4.5"/></svg>Done<small>Ctrl+Z to undo</small></div>`;
  if (!live) p.setAttribute('aria-hidden', 'true');
}

/* ── demo: every answer is written in advance ── */
const TEXT = [
  { now: 'hey sorry i cant make it tomorow.', rewrite: 'Hey, sorry, I can’t make it tomorrow.', professional: 'Unfortunately, I am unable to attend tomorrow.', casual: 'Hey, so sorry, tomorrow’s not gonna work!', polite: 'I’m so sorry, but I won’t be able to make it tomorrow.', shorter: 'Can’t make it tomorrow, sorry.', fix: 'Hey, sorry, I can’t make it tomorrow.' },
  { now: 'something came up at work and i have to stay late agian.', rewrite: 'Something came up at work and I have to stay late again.', professional: 'A matter at work requires me to stay late again.', casual: 'Work stuff came up and I’m stuck late again.', polite: 'Something has come up at work, and I’m afraid I need to stay late again.', shorter: 'Stuck late at work again.', fix: 'Something came up at work and I have to stay late again.' },
  { now: 'can we do friday instead or is that bad for you', rewrite: 'Could we do Friday instead, or is that bad for you?', professional: 'Would Friday be a suitable alternative for you?', casual: 'Friday instead? Or is that a bad day?', polite: 'Would Friday work instead, if that isn’t a bad day for you?', shorter: 'Friday instead?', fix: 'Can we do Friday instead, or is that bad for you?' },
];
const note = $('#note'), demo = $('#demo'), status = $('#status');
const HINT = 'Click a sentence to highlight it, then open the bar.';
let shown = TEXT.map(t => t.now), history = [], timer;
const sens = TEXT.map((_, i) => {
  const s = document.createElement('span');
  s.className = 'sen'; s.tabIndex = 0; s.setAttribute('role', 'button'); s.setAttribute('aria-pressed', 'false');
  const flip = () => { s.setAttribute('aria-pressed', s.getAttribute('aria-pressed') !== 'true'); say(); };
  s.onclick = () => { if (getSelection().isCollapsed) flip(); };
  s.onkeydown = e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); flip(); } };
  if (i) note.append(' ');
  note.append(s);
  return s;
});
const picked = () => sens.map((s, i) => s.getAttribute('aria-pressed') === 'true' ? i : -1).filter(i => i >= 0);
const draw = () => sens.forEach((s, i) => { s.textContent = shown[i]; });
const mode = m => { demo.className = 'pill auto' + (m ? ' is-' + m : ''); };
function say(t) { const n = picked().length; status.textContent = t || (n ? `${n} of 3 sentences highlighted. Now open the bar.` : HINT); }
// dragging over text highlights it, like in any app
document.addEventListener('mouseup', () => {
  const sel = getSelection();
  if (sel.isCollapsed || !sel.rangeCount || !note.contains(sel.anchorNode)) return;
  sens.forEach(s => s.setAttribute('aria-pressed', sel.containsNode(s, true)));
  setTimeout(() => sel.removeAllRanges()); say();
});
const dock = $('.dock');
let busy = false;
const open = () => { if (!busy) { clearTimeout(timer); mode('open'); } };
const shut = () => { if (!busy && !demo.contains(document.activeElement)) { clearTimeout(timer); timer = setTimeout(() => mode(''), 300); } };
dock.addEventListener('pointerenter', open); dock.addEventListener('pointerleave', e => { if (e.pointerType === 'mouse') shut(); });
dock.addEventListener('click', open); demo.addEventListener('focusin', open); demo.addEventListener('focusout', () => setTimeout(shut));
// keep the chips reachable with Tab while the bar is a line
dock.tabIndex = 0; dock.setAttribute('role', 'button'); dock.setAttribute('aria-label', 'Open the bar');
dock.addEventListener('focus', () => { open(); });
dock.addEventListener('keydown', e => { if (e.target === dock && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); $('.chip', demo).focus(); } });
demo.addEventListener('click', e => {
  const chip = e.target.closest('.chip');
  if (!chip || busy) return;
  e.stopPropagation();
  const which = picked().length ? picked() : [0, 1, 2], key = chip.dataset.style;
  busy = true; mode('busy'); say('Rewriting…');
  setTimeout(() => {
    history.push([...shown]);
    which.forEach(i => { shown[i] = TEXT[i][key]; });
    draw();
    which.forEach(i => { sens[i].classList.remove('new'); void sens[i].offsetWidth; sens[i].classList.add('new'); });
    sens.forEach(s => s.setAttribute('aria-pressed', 'false'));
    mode('done'); say(`${chip.textContent}: ${which.length === 3 ? 'whole message' : which.length + (which.length > 1 ? ' sentences' : ' sentence')} replaced. Ctrl+Z brings it back.`);
    clearTimeout(timer); timer = setTimeout(() => { busy = false; mode(''); }, 1500);
  }, still ? 200 : 900);
});
function undoDemo() {
  if (!history.length) return false;
  shown = history.pop(); draw(); say('Your original is back.');
  return true;
}
const inView = el => { const r = el.getBoundingClientRect(); return r.top < innerHeight * .8 && r.bottom > innerHeight * .2; };
document.addEventListener('keydown', e => {
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === 'z' && !(e.target.matches && e.target.matches('input'))) {
    if (inView($('#desk'))) { if (undoDemo()) e.preventDefault(); } else if (inView($('.undo'))) { e.preventDefault(); pressUndo(); }
  }
});
draw(); mode(''); say();

/* ── undo keys ── */
const PAIR = ['Could you please send me the report today?', 'hey can u send me the report today?'];
let side = 0;
function pressUndo() {
  const b = $('#undo'); b.classList.add('down'); setTimeout(() => b.classList.remove('down'), 160);
  side ^= 1; $('#sample').textContent = PAIR[side];
}
$('#undo').onclick = pressUndo;

/* ── accent swatches (Windows' own colours) ── */
const SW = [['#FFB900', 'Yellow gold'], ['#F7630C', 'Orange bright'], ['#E81123', 'Red'], ['#E3008C', 'Plum light'], ['#744DA9', 'Purple'], ['#0078D7', 'Default blue'], ['#00B7C3', 'Seafoam'], ['#10893E', 'Green'], ['#515C6B', 'Steel blue']];
const box = $('#swatches');
SW.forEach(([c, n], i) => {
  const b = document.createElement('button');
  b.type = 'button'; b.setAttribute('role', 'radio'); b.setAttribute('aria-label', n); b.style.setProperty('--c', c);
  b.setAttribute('aria-checked', !i); b.tabIndex = i ? -1 : 0;
  b.onclick = () => { $$('button', box).forEach(x => { x.setAttribute('aria-checked', x === b); x.tabIndex = x === b ? 0 : -1; }); wear(c); };
  b.onkeydown = e => {
    const d = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (d) { e.preventDefault(); const t = box.children[(i + d + SW.length) % SW.length]; t.focus(); t.click(); }
  };
  box.append(b);
});

/* ── settings list, with the words of src/win/settings.rs ── */
const PROV = [['gemini', 'Google Gemini (has a free tier)', 'gemini-3.5-flash-lite'], ['openai', 'OpenAI (ChatGPT)', 'gpt-4o-mini'], ['anthropic', 'Anthropic (Claude)', 'claude-haiku-5-5'], ['local', 'Local model (Ollama, LM Studio, llama.cpp...)', 'llama3.2']];
const st = { p: 0, pulse: true, game: true, start: false };
const onoff = b => b ? 'on' : 'off';
const ROWS = [
  ['Provider', () => PROV[st.p][0], () => `${PROV[st.p][1]}. Press enter to switch to the next provider.`, () => { st.p = (st.p + 1) % 4; }],
  ['API key', () => st.p === 3 ? 'none' : 'not set', () => 'Your key for this provider. It is kept in your config file on this PC.'],
  ['Model', () => PROV[st.p][2], () => 'Leave as is unless you know you want a different one.'],
  ['Pulse while typing', () => onoff(st.pulse), () => 'Pulse the bar when you pause while typing.', () => { st.pulse = !st.pulse; }],
  ['Pulse after characters', () => '15', () => 'Only pulse after at least this many characters (3 to 500).'],
  ['Game mode', () => onoff(st.game), () => 'Pause in fullscreen apps and borderless-windowed games. Hides the bar and frees the shortcuts.', () => { st.game = !st.game; }],
  ['Start with Windows', () => onoff(st.start), () => 'Start AI Rewriter when you sign in to Windows.', () => { st.start = !st.start; }],
  ['Test connection', () => 'ctrl+t', () => 'Sends a test sentence with the current provider, key and model.'],
  ['Save and close', () => 'ctrl+s', () => 'Save everything and close.'],
];
const panel = $('#panel');
panel.innerHTML = `<header>AI Rewriter - Settings</header><input type="text" role="combobox" aria-expanded="true" aria-controls="rows" aria-label="Search settings" placeholder="search settings..." autocomplete="off" spellcheck="false"><ul id="rows" role="listbox" aria-label="Settings"></ul><footer aria-live="polite"></footer>`;
const q = $('input', panel), list = $('ul', panel);
let at = 0, seen = ROWS;
function rows() {
  const t = q.value.trim().toLowerCase();
  seen = ROWS.filter(r => r[0].toLowerCase().includes(t) || r[1]().toLowerCase().includes(t));
  at = Math.max(0, Math.min(at, seen.length - 1));
  list.innerHTML = seen.map((r, i) => `<li role="option" id="row${i}" data-i="${i}" aria-selected="${i === at}">${STAR}${r[0]}<span>${r[1]()}</span></li>`).join('');
  $('footer', panel).textContent = seen.length ? seen[at][2]() : 'Nothing matches that.';
  if (seen.length) q.setAttribute('aria-activedescendant', 'row' + at);
}
const use = () => { const r = seen[at]; if (!r || !r[3]) return; r[3](); if (q.value) { q.value = ''; at = ROWS.indexOf(r); } rows(); };
q.oninput = () => { at = 0; rows(); };
q.onkeydown = e => {
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); at = (at + (e.key === 'ArrowDown' ? 1 : -1) + seen.length) % (seen.length || 1); rows(); }
  if (e.key === 'Enter') { e.preventDefault(); use(); }
  if (e.key === 'Escape') { q.value = ''; at = 0; rows(); }
};
const rowAt = e => { const li = e.target.closest('li'); return li ? +li.dataset.i : -1; };
list.onmousemove = e => { const i = rowAt(e); if (i >= 0 && i !== at) { at = i; rows(); } };
list.onclick = e => { const i = rowAt(e); if (i >= 0) { at = i; use(); } };
rows();
wear(accentNow);

/* ── the film: one GSAP timeline, everything a function of its time ── */
const film = $('#film'), stage = $('.stage'), world = $('.world');
const fit = () => { const r = film.getBoundingClientRect(); stage.style.setProperty('--fit', Math.max(r.width / 1200, r.height / 1000)); view = { w: r.width, h: r.height }; };
let view; fit(); addEventListener('resize', () => { fit(); if (tl) aim(); });
const cam = { x: 600, y: 400, z: .97 };
/* camera: point (x, y) of the desktop in the middle, z times as large; never narrower than the text */
function aim() {
  const f = Math.max(view.w / 1200, view.h / 1000), vw = view.w / f, vh = view.h / f;
  const z = cam.z * Math.min(1, vw / 1060);
  const x = z * 1060 <= vw + 1 ? 600 : cam.x;
  world.style.transform = `translate(${600 - x * z}px, ${500 - Math.min(cam.y, 1010 - vh / 2 / z) * z}px) scale(${z})`;
}
let tl;
function shoot() {
  const words = p => { const el = p.firstElementChild || p, t = el.textContent; el.innerHTML = t.split(' ').map(w => `<span class="w">${w}</span>`).join(' '); return $$('.w', el); };
  const from = words($('.from')), to = words($('.to')), mark = $('.mark'), cur = $('.cursor'), pill = $('.film .pill');
  pill.style.setProperty('--u', '2px');
  const chips = $('.chips', pill), busyEl = $('.busy', pill), done = $('.done', pill), polite = $('[data-style=polite]', pill), keys = $('.keys'), caps = $$('.keys kbd');
  $$('.dots i', pill).forEach(d => { d.style.animation = 'none'; });
  gsap.set(to, { autoAlpha: 0 }); gsap.set(keys, { autoAlpha: 0 }); gsap.set(cur, { x: 900, y: 520 });
  const size = (w, h, t, d = .42, ease = 'power3.out') => tl.to(pill, { width: w * 2, height: h * 2, duration: d, ease }, t);
  const show = (el, t) => tl.to(el, { autoAlpha: 1, duration: .22 }, t), hide = (el, t) => tl.to(el, { autoAlpha: 0, duration: .12 }, t);
  const go = (x, y, z, t, d) => tl.to(cam, { x, y, z, duration: d, ease: 'power2.inOut' }, t);
  const move = (x, y, t, d) => tl.to(cur, { x, y, duration: d, ease: 'power2.inOut' }, t);
  const swap = (out, into, t) => {
    tl.to(out, { autoAlpha: 0, y: -26, filter: 'blur(7px)', duration: .26, stagger: .016, ease: 'power2.in' }, t);
    tl.fromTo(into, { autoAlpha: 0, y: 30, filter: 'blur(7px)' }, { autoAlpha: 1, y: 0, filter: 'blur(0px)', duration: .42, stagger: .028, ease: 'power3.out', immediateRender: false }, t + .2);
  };
  tl = gsap.timeline({ paused: true, repeat: -1, onUpdate: aim });
  // highlight one sentence
  move(166, 318, .3, .7);
  tl.to(cur, { keyframes: { x: [166, 960, 166, 380], y: [318, 318, 378, 378], times: [0, .62, .66, 1] }, duration: 1, ease: 'none' }, 1.05);
  tl.to(mark, { '--sel': '100%', duration: 1, ease: 'none' }, 1.05);
  // down to the line above the taskbar: it opens
  go(600, 540, 1, 2.1, .9); move(610, 890, 2.2, .85);
  size(452, 46, 2.95); show(chips, 3.08);
  go(600, 790, 1.2, 3.2, .9);
  move(708, 862, 3.55, .6);
  tl.set(polite, { className: 'chip hot' }, 3.95).to(polite, { scale: .92, duration: .09 }, 4.4).to(polite, { scale: 1, duration: .16 }, 4.49).set(polite, { className: 'chip' }, 4.7);
  // working, done
  hide(chips, 4.62); size(158, 40, 4.66, .34); show(busyEl, 4.76);
  $$('.dots i', pill).forEach((d, i) => tl.to(d, { opacity: .3, duration: .22, repeat: 5, yoyo: true, ease: 'sine.inOut' }, 4.8 + i * .12));
  tl.to($('.busy svg', pill), { rotation: 180, duration: 1.2, ease: 'power1.inOut', transformOrigin: '50% 50%' }, 4.75);
  go(600, 560, 1.02, 5.1, .9); move(860, 700, 5.1, .9);
  hide(busyEl, 5.95); size(180, 40, 5.95, .3); show(done, 6.05);
  swap(from, to, 6); tl.set(mark, { '--sel': '0%' }, 6.35);
  go(600, 400, .97, 6.35, 1);
  // Ctrl+Z
  go(600, 500, 1.02, 8.5, .8);
  hide(done, 8.4); size(48, 6, 8.45, .4, 'power2.inOut');
  tl.set(keys, { autoAlpha: 1 }, 8.75).from(caps, { y: 90, autoAlpha: 0, duration: .4, stagger: .08, ease: 'back.out(1.7)', immediateRender: false }, 8.75);
  tl.to(caps[0], { y: 9, boxShadow: '0 1px 0 #0003', duration: .09 }, 9.45).to(caps[1], { y: 9, boxShadow: '0 1px 0 #0003', duration: .09 }, 9.6).to(caps, { y: 0, boxShadow: '0 10px 0 #0003', duration: .16 }, 9.85);
  swap(to, from, 9.68);
  tl.to(caps, { y: 60, autoAlpha: 0, duration: .3, stagger: .05, ease: 'power2.in' }, 10.6);
  go(600, 400, .97, 10.9, 1); move(900, 520, 10.7, 1.1);
  tl.to({}, { duration: .5 }, 12);
  // the wallpaper never stands still
  tl.fromTo('.big.a', { rotation: 0 }, { rotation: 90, duration: 12.5, ease: 'none' }, 0).fromTo('.big.b', { rotation: 0 }, { rotation: -90, duration: 12.5, ease: 'none' }, 0);
}
if (window.gsap) {
  document.fonts.ready.then(() => {
    shoot(); window.__film = tl;
    const pause = $('#pause');
    if (still || /[?&]still/.test(location.search)) { tl.time(7.9); aim(); return; }
    aim(); pause.hidden = false;
    let held = false;
    pause.onclick = () => { held = !held; pause.setAttribute('aria-label', held ? 'Play animation' : 'Pause animation'); pause.classList.toggle('held', held); held ? tl.pause() : tl.play(); };
    new IntersectionObserver(([e]) => { if (!held) e.isIntersecting ? tl.play() : tl.pause(); }).observe(film);
  });
} else aim();
})();
