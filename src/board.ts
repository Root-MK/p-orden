// The board: a free canvas with cards (sessions) and outline boxes.
//
// DOM elements are created once per card and box and updated in place. While
// dragging, only `transform` changes, once per animation frame, so nothing is
// re-laid out per pointer event. Box membership is derived from geometry: a
// card belongs to the smallest box that holds its centre.

import type { Api, BoardBox, CardPos, CardState, CardTag, Session, Source, WritebackStatus } from './api';

const W = 218;
const PAD = 16;
const GAP = 10;
const HEAD = 42;
const DEF_H = 96;
const MIN_BOX_W = W + PAD * 2;
const DEFAULT_STATUSES = ['I gang', 'Afventer', 'Til review', 'Blokeret', 'Færdig'];
const SRC: Record<Source, string> = { claude: 'Claude Code', copilot: 'Copilot' };
const INBOX = 'indbakke';
const THEMES = ['auto', 'light', 'dark'] as const;
const THEME_ICON: Record<string, string> = { auto: '◐', light: '☀', dark: '☾' };
const THEME_NAME: Record<string, string> = { auto: 'følger systemet', light: 'lyst', dark: 'mørkt' };

interface Card {
  key: string;
  source: Source;
  id: string;
  title: string;
  project: string | null;
  last: number;
  x: number;
  y: number;
  z: number;
  status: string;
  sub: string;
  note: string;
  name: string;
  h: number;
  tag: string;
  el: HTMLElement;
  agoEl: HTMLElement;
  sig: string;
}

interface Box extends BoardBox {
  el: HTMLElement;
  nEl: HTMLElement;
  headEl: HTMLElement;
}

type Sorter = [string, (a: Card, b: Card) => number];

function h<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}

export const cardKey = (source: string, id: string) => source + ':' + id;

const MONTHS = ['jan.', 'feb.', 'mar.', 'apr.', 'maj', 'jun.', 'jul.', 'aug.', 'sep.', 'okt.', 'nov.', 'dec.'];

/** Danish relative time: "lige nu", "4 min", "2 t", "i går", "3 dage", "4. dec.". */
export function ago(ms: number, now = Date.now()): string {
  const d = Math.max(0, now - ms);
  const min = Math.floor(d / 60_000);
  if (min < 1) return 'lige nu';
  if (min < 60) return `${min} min`;
  const then = new Date(ms);
  const today = new Date(now);
  const startToday = new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime();
  if (ms >= startToday || min < 6 * 60) return `${Math.floor(min / 60)} t`;
  const days = Math.ceil((startToday - ms) / 86_400_000);
  if (days <= 1) return 'i går';
  if (days < 7) return `${days} dage`;
  return `${then.getDate()}. ${MONTHS[then.getMonth()]}`;
}

export function shortPath(p: string | null): string {
  if (!p) return '';
  // Claude desktop's chats without a project live in a scratch folder.
  if (/[\\/]scratch-workspaces[\\/]/.test(p)) return 'chat uden projekt';
  const parts = p.split(/[\\/]+/).filter(Boolean);
  return parts.length > 2 ? '…/' + parts.slice(-2).join('/') : p;
}

const sClass = (s: string) => {
  const i = DEFAULT_STATUSES.indexOf(s);
  return i < 0 ? 'sx' : 's' + i;
};
const nm = (c: Card) => c.name || c.title;
const rank = (c: Card) => {
  if (!c.status) return 99;
  const i = DEFAULT_STATUSES.indexOf(c.status);
  return i < 0 ? 50 : i;
};
const byName = (a: Card, b: Card) => nm(a).localeCompare(nm(b), 'da');

const SORTS: Sorter[] = [
  ['Stil pænt op (behold rækkefølge)', (a, b) => a.y - b.y || a.x - b.x],
  ['Sortér efter navn', byName],
  ['Sortér efter status', (a, b) => rank(a) - rank(b) || byName(a, b)],
  ['Sortér efter kilde', (a, b) => a.source.localeCompare(b.source) || byName(a, b)],
  ['Sortér efter seneste aktivitet', (a, b) => b.last - a.last || byName(a, b)],
];

export class BoardView {
  private api: Api;
  private wrap = document.getElementById('wrap') as HTMLElement;
  private canvas = document.getElementById('canvas') as HTMLElement;
  private menu = document.getElementById('menu') as HTMLElement;
  private veil = document.getElementById('veil') as HTMLElement;
  private sheet = document.getElementById('sheet') as HTMLFormElement;
  private toastEl = document.getElementById('toast') as HTMLElement;
  private cards = new Map<string, Card>();
  /** Card state of every session seen, kept when a card leaves the board. */
  private saved = new Map<string, CardState>();
  private boxes: Box[] = [];
  private recent: string[] = [];
  private statuses: string[] = [...DEFAULT_STATUSES];
  private maxZ = 0;
  private theme = 'auto';
  private staleDays = 30;
  private writeback: WritebackStatus = { enabled: false, pending: 0 };
  /** Box tags last sent to the core; null until the first send. */
  private tagSig: string | null = null;
  private tagTimer = 0;
  private pendingPos = new Set<string>();
  private posTimer = 0;
  private boxTimer = 0;
  private onSave: (() => void) | null = null;
  private emptyEl = h('div', 'empty');

  constructor(api: Api) {
    this.api = api;
  }

  async load() {
    const b = await this.api.board();
    this.recent = b.recent;
    this.statuses = b.statuses;
    this.staleDays = b.stale_days;
    this.writeback = b.writeback;
    this.setTheme(b.theme, false);
    for (const c of b.cards) {
      this.saved.set(cardKey(c.source, c.id), c);
      this.maxZ = Math.max(this.maxZ, c.z);
    }
    for (const bx of b.boxes) this.addBox(bx);
    // First start with many chats: widen the inbox instead of one long column,
    // then lay the board out so the other boxes make room.
    const firstRun = this.saved.size === 0 && b.sessions.length > 6;
    const inbox = this.inbox();
    if (firstRun && inbox) {
      const cols = Math.min(3, Math.ceil(b.sessions.length / 6));
      const oldRight = inbox.x + inbox.w;
      inbox.w = Math.max(inbox.w, PAD * 2 + cols * (W + GAP) - GAP);
      // Boxes to the right of the inbox move along, so none overlap it.
      for (const o of this.boxes) {
        if (o !== inbox && o.x >= oldRight) {
          o.x += inbox.x + inbox.w - oldRight;
          this.drawBox(o);
        }
      }
      this.drawBox(inbox);
    }
    this.sync(b.sessions, false);
    if (firstRun) this.organize();
    this.api.onSessions((s) => this.sync(s, true));
    this.api.onWriteback((w) => {
      this.writeback = w;
      this.updateCount();
    });
    this.wireGlobal();
    setInterval(() => this.tickAgo(), 30_000);
  }

  // ---------- sessions ----------

  /** Brings the board in line with the source's open sessions. */
  private sync(sessions: Session[], animate: boolean) {
    const seen = new Set<string>();
    const added: Card[] = [];
    const measure: Card[] = [];
    for (const s of sessions) {
      const k = cardKey(s.source, s.id);
      seen.add(k);
      const c = this.cards.get(k);
      if (c) {
        c.title = s.title;
        c.project = s.project;
        c.last = s.last_active;
        c.agoEl.textContent = ago(c.last);
        if (this.paint(c)) measure.push(c);
      } else {
        added.push(this.createCard(s));
      }
    }
    for (const [k, c] of this.cards) {
      if (seen.has(k)) continue;
      this.cards.delete(k);
      c.el.classList.add('gone');
      setTimeout(() => c.el.remove(), 260);
    }
    // Measure every new or changed card in one layout pass.
    for (const c of [...added, ...measure]) c.h = c.el.offsetHeight || DEF_H;
    const unplaced = added.filter((c) => Number.isNaN(c.x));
    for (const c of added) if (!Number.isNaN(c.x)) this.position(c);
    if (unplaced.length) this.placeInInbox(unplaced, animate);
    this.refreshDerived();
  }

  private createCard(s: Session): Card {
    const k = cardKey(s.source, s.id);
    const st = this.saved.get(k);
    const el = h('article', 'card ' + s.source);
    el.tabIndex = 0;
    const c: Card = {
      key: k,
      source: s.source,
      id: s.id,
      title: s.title,
      project: s.project,
      last: s.last_active,
      x: st?.x ?? NaN,
      y: st?.y ?? NaN,
      z: st?.z ?? 0,
      status: st?.status ?? '',
      sub: st?.sub ?? '',
      note: st?.note ?? '',
      name: st?.name ?? '',
      h: DEF_H,
      tag: '',
      el,
      agoEl: h('span', 'ago'),
      sig: '',
    };
    el.style.zIndex = String(c.z);
    this.paint(c);
    el.addEventListener('pointerdown', (ev) => this.startCard(ev, c));
    el.addEventListener('dblclick', () => this.editCard(c));
    el.addEventListener('contextmenu', (ev) => {
      ev.preventDefault();
      this.cardMenu(c, ev.clientX, ev.clientY);
    });
    el.addEventListener('keydown', (ev) => {
      if (ev.target !== el) return;
      if (ev.key === 'Enter') this.editCard(c);
      else if (ev.key === 'ContextMenu' || (ev.key === 'F10' && ev.shiftKey)) {
        ev.preventDefault();
        const r = el.getBoundingClientRect();
        this.cardMenu(c, r.left + 20, r.top + 20, true);
      }
    });
    this.canvas.appendChild(el);
    this.cards.set(k, c);
    return c;
  }

  /** Re-renders a card's content if anything shown changed. Returns true if it did. */
  private paint(c: Card): boolean {
    const sig = [c.title, c.name, c.project, c.status, c.sub, c.note, c.tag].join('\u0001');
    if (sig === c.sig) return false;
    c.sig = sig;
    const e = c.el;
    e.textContent = '';
    const top = h('div', 'top');
    top.append(h('span', 'src', SRC[c.source]));
    c.agoEl.textContent = ago(c.last);
    top.append(c.agoEl);
    const d = h('button', 'dots', '⋯');
    d.type = 'button';
    d.setAttribute('aria-label', 'Menu for ' + nm(c));
    d.addEventListener('pointerdown', (ev) => ev.stopPropagation());
    d.addEventListener('click', () => {
      const r = d.getBoundingClientRect();
      this.cardMenu(c, r.left, r.bottom, true);
    });
    top.append(d);
    e.append(top, h('h3', '', nm(c)));
    if (c.name) e.append(h('div', 'orig', 'fra: ' + c.title));
    if (c.project) {
      const p = h('div', 'proj', shortPath(c.project));
      p.title = c.project;
      e.append(p);
    }
    const ch = h('div', 'chips');
    if (c.tag) ch.append(h('span', 'chip bt', '[' + c.tag + ']'));
    if (c.status) ch.append(h('span', 'chip st ' + sClass(c.status), c.status));
    if (c.sub) ch.append(h('span', 'chip sub', '↳ ' + c.sub));
    e.append(ch);
    if (c.note) e.append(h('div', 'note', c.note));
    e.setAttribute('aria-label', `${SRC[c.source]}: ${nm(c)}${c.status ? ', ' + c.status : ''}`);
    return true;
  }

  private position(c: Card) {
    c.el.style.transform = `translate(${c.x}px,${c.y}px)`;
    c.el.style.zIndex = String(c.z);
  }

  private tickAgo() {
    const now = Date.now();
    for (const c of this.cards.values()) {
      const t = ago(c.last, now);
      if (c.agoEl.textContent !== t) c.agoEl.textContent = t;
    }
  }

  /** New cards go into the inbox box, in the column with the most room. */
  private placeInInbox(list: Card[], animate: boolean) {
    const b = this.inbox();
    list.sort((a, b2) => b2.last - a.last);
    if (!b) {
      // No boxes at all: line them up top left.
      let y = 16;
      for (const c of list) {
        c.x = 16;
        c.y = y;
        y += c.h + GAP;
        this.finishPlace(c, animate);
      }
      return;
    }
    const cols = Math.max(1, Math.floor((b.w - PAD * 2 + GAP) / (W + GAP)));
    const next: number[] = [];
    for (let i = 0; i < cols; i++) {
      const x0 = b.x + PAD + i * (W + GAP);
      let y = b.y + HEAD;
      for (const c of this.cards.values()) {
        if (Number.isNaN(c.x) || this.boxOf(c) !== b) continue;
        if (c.x < x0 + W && c.x + W > x0) y = Math.max(y, c.y + c.h + GAP);
      }
      next.push(y);
    }
    for (const c of list) {
      let col = 0;
      for (let i = 1; i < cols; i++) if (next[i] < next[col]) col = i;
      c.x = b.x + PAD + col * (W + GAP);
      c.y = next[col];
      next[col] += c.h + GAP;
      this.finishPlace(c, animate);
    }
    const need = Math.max(...next) - GAP + PAD - b.y;
    if (need > b.h) {
      b.h = need;
      this.drawBox(b);
      this.queueBoxes();
    }
  }

  private inbox(): Box | undefined {
    return this.boxes.find((x) => x.name.trim().toLowerCase() === INBOX) ?? this.boxes[0];
  }

  private finishPlace(c: Card, animate: boolean) {
    c.z = ++this.maxZ;
    this.position(c);
    if (animate) {
      c.el.classList.add('new');
      setTimeout(() => c.el.classList.remove('new'), 400);
    }
    this.queuePos(c);
  }

  // ---------- boxes ----------

  private addBox(bx: BoardBox): Box {
    const el = h('section', 'box');
    const headEl = h('header');
    const nEl = h('span', 'n', '0');
    const b: Box = { ...bx, el, nEl, headEl };
    const grip = h('div', 'grip');
    el.append(headEl, grip);
    this.drawBoxHead(b);
    headEl.addEventListener('pointerdown', (ev) => this.startBox(ev, b, false));
    headEl.addEventListener('dblclick', () => this.editBox(b));
    el.addEventListener('contextmenu', (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      this.boxMenu(b, ev.clientX, ev.clientY);
    });
    grip.addEventListener('pointerdown', (ev) => this.startBox(ev, b, true));
    this.drawBox(b);
    // Boxes sit under every card.
    this.canvas.prepend(el);
    this.boxes.push(b);
    return b;
  }

  private drawBoxHead(b: Box) {
    const hd = b.headEl;
    hd.textContent = '';
    hd.append(h('h2', '', b.name));
    if (b.tag) hd.append(h('span', 'tag', '[' + b.tag + ']'));
    hd.append(b.nEl);
    const d = h('button', 'dots', '⋯');
    d.type = 'button';
    d.setAttribute('aria-label', 'Rediger kasse ' + b.name);
    d.addEventListener('pointerdown', (ev) => ev.stopPropagation());
    d.addEventListener('click', () => {
      const r = d.getBoundingClientRect();
      this.boxMenu(b, r.left, r.bottom, true);
    });
    hd.append(d);
  }

  private drawBox(b: Box) {
    const s = b.el.style;
    s.left = b.x + 'px';
    s.top = b.y + 'px';
    s.width = b.w + 'px';
    s.height = b.h + 'px';
  }

  private boxAt(cx: number, cy: number, skip?: Box): Box | null {
    let best: Box | null = null;
    for (const b of this.boxes) {
      if (b === skip) continue;
      if (cx >= b.x && cx <= b.x + b.w && cy >= b.y && cy <= b.y + b.h && (!best || b.w * b.h < best.w * best.h)) best = b;
    }
    return best;
  }

  private boxOf(c: Card): Box | null {
    return this.boxAt(c.x + W / 2, c.y + c.h / 2);
  }

  /** Box counts, box tags on cards, the header count and the canvas size. */
  private refreshDerived() {
    const counts = new Map<Box, number>();
    let tagged = 0;
    const remeasure: Card[] = [];
    for (const c of this.cards.values()) {
      const b = this.boxOf(c);
      if (b) counts.set(b, (counts.get(b) ?? 0) + 1);
      const tag = b?.tag ?? '';
      if (tag) tagged++;
      if (tag !== c.tag) {
        c.tag = tag;
        if (this.paint(c)) remeasure.push(c);
      }
    }
    for (const c of remeasure) c.h = c.el.offsetHeight || DEF_H;
    for (const b of this.boxes) {
      const n = String(counts.get(b) ?? 0);
      if (b.nEl.textContent !== n) b.nEl.textContent = n;
    }
    this.tagged = tagged;
    this.updateCount();
    this.queueTags();
    const n = this.cards.size;
    if (n === 0) {
      this.emptyEl.textContent =
        'Ingen åbne chats fundet. Nye sessioner i Claude Code eller GitHub Copilot dukker op her af sig selv.';
      if (!this.emptyEl.isConnected) this.canvas.append(this.emptyEl);
    } else this.emptyEl.remove();
    this.sizeCanvas();
  }

  private tagged = 0;

  private updateCount() {
    const n = this.cards.size;
    const el = document.getElementById('count') as HTMLElement;
    let t = `${n} ${n === 1 ? 'åben chat' : 'åbne chats'} · ${this.tagged} med kasse-tag`;
    const p = this.writeback.enabled ? this.writeback.pending : 0;
    if (p) t += ` · ${p} ${p === 1 ? 'navn venter' : 'navne venter'} på at Claude lukkes`;
    el.textContent = t;
    el.title = p
      ? 'Claude-appen holder chat-navne i hukommelsen og ville overskrive dem. Tags skrives i navnene, så snart appen er lukket, og vises, når den startes igen.'
      : '';
  }

  /** Sends every card's box tag to the core, which writes them into the chats' titles when that is on. */
  private queueTags() {
    const list: CardTag[] = [];
    for (const c of this.cards.values()) if (c.tag) list.push({ source: c.source, id: c.id, tag: c.tag });
    list.sort((a, b) => (a.source + a.id).localeCompare(b.source + b.id));
    const sig = list.map((t) => `${t.source}:${t.id}=${t.tag}`).join('|');
    if (sig === this.tagSig) return;
    this.tagSig = sig;
    clearTimeout(this.tagTimer);
    this.tagTimer = window.setTimeout(() => {
      this.api.setBoxTags(list).catch((e) => this.toast('Kunne ikke gemme tags: ' + e));
    }, 300);
  }

  private sizeCanvas() {
    let r = 0;
    let bt = 0;
    for (const b of this.boxes) {
      r = Math.max(r, b.x + b.w);
      bt = Math.max(bt, b.y + b.h);
    }
    for (const c of this.cards.values()) {
      r = Math.max(r, c.x + W);
      bt = Math.max(bt, c.y + c.h);
    }
    this.canvas.style.width = r + 200 + 'px';
    this.canvas.style.height = bt + 200 + 'px';
  }

  // ---------- dragging ----------

  private startCard(ev: PointerEvent, c: Card) {
    if (ev.button > 0) return;
    this.closeMenu();
    const el = c.el;
    const sx = ev.clientX;
    const sy = ev.clientY;
    const from = this.boxOf(c);
    let dx = 0;
    let dy = 0;
    let drag = false;
    let done = false;
    let frame = 0;
    let hot: Box | null = null;
    const lp =
      ev.pointerType === 'touch'
        ? window.setTimeout(() => {
            if (!drag) {
              done = true;
              this.cardMenu(c, sx, sy);
            }
          }, 480)
        : 0;
    const paint = () => {
      frame = 0;
      el.style.transform = `translate(${c.x + dx}px,${c.y + dy}px)`;
      const b = this.boxAt(c.x + dx + W / 2, c.y + dy + c.h / 2);
      if (b !== hot) {
        hot?.el.classList.remove('hot');
        b?.el.classList.add('hot');
        hot = b;
      }
    };
    const mv = (m: PointerEvent) => {
      dx = m.clientX - sx;
      dy = m.clientY - sy;
      if (!drag) {
        if (Math.abs(dx) + Math.abs(dy) < 5) return;
        drag = true;
        clearTimeout(lp);
        el.classList.add('drag');
        try {
          el.setPointerCapture(ev.pointerId);
        } catch {
          /* pointer already gone */
        }
      }
      if (done) return;
      if (!frame) frame = requestAnimationFrame(paint);
    };
    const up = (m: PointerEvent) => {
      clearTimeout(lp);
      cancelAnimationFrame(frame);
      window.removeEventListener('pointermove', mv);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
      hot?.el.classList.remove('hot');
      el.classList.remove('drag');
      if (!drag || done) return;
      c.x = Math.max(0, Math.round(c.x + m.clientX - sx));
      c.y = Math.max(0, Math.round(c.y + m.clientY - sy));
      c.z = ++this.maxZ;
      this.position(c);
      if (this.boxOf(c) !== from) {
        el.classList.add('landed');
        setTimeout(() => el.classList.remove('landed'), 400);
      }
      this.queuePos(c);
      this.refreshDerived();
    };
    window.addEventListener('pointermove', mv);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
  }

  private startBox(ev: PointerEvent, b: Box, resize: boolean) {
    if (ev.button > 0) return;
    ev.preventDefault();
    ev.stopPropagation();
    this.closeMenu();
    const sx = ev.clientX;
    const sy = ev.clientY;
    const kids = resize ? [] : [...this.cards.values()].filter((c) => this.boxOf(c) === b);
    let dx = 0;
    let dy = 0;
    let moved = false;
    let frame = 0;
    b.el.classList.add('drag');
    for (const c of kids) c.el.style.zIndex = String(100000 + c.z);
    const paint = () => {
      frame = 0;
      if (resize) {
        b.el.style.width = Math.max(MIN_BOX_W - 100, b.w + dx) + 'px';
        b.el.style.height = Math.max(90, b.h + dy) + 'px';
      } else {
        b.el.style.transform = `translate(${dx}px,${dy}px)`;
        for (const c of kids) c.el.style.transform = `translate(${c.x + dx}px,${c.y + dy}px)`;
      }
    };
    const mv = (m: PointerEvent) => {
      dx = m.clientX - sx;
      dy = m.clientY - sy;
      moved = true;
      if (!frame) frame = requestAnimationFrame(paint);
    };
    const up = (m: PointerEvent) => {
      cancelAnimationFrame(frame);
      window.removeEventListener('pointermove', mv);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
      b.el.classList.remove('drag');
      b.el.style.transform = '';
      dx = m.clientX - sx;
      dy = m.clientY - sy;
      if (resize) {
        b.w = Math.round(Math.max(MIN_BOX_W - 100, b.w + dx));
        b.h = Math.round(Math.max(90, b.h + dy));
      } else if (moved) {
        const nx = Math.max(0, Math.round(b.x + dx));
        const ny = Math.max(0, Math.round(b.y + dy));
        dx = nx - b.x;
        dy = ny - b.y;
        b.x = nx;
        b.y = ny;
        for (const c of kids) {
          c.x += dx;
          c.y += dy;
          this.queuePos(c);
        }
      }
      for (const c of kids) this.position(c);
      this.drawBox(b);
      if (moved) {
        this.queueBoxes();
        this.refreshDerived();
      }
    };
    window.addEventListener('pointermove', mv);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
  }

  // ---------- saving ----------

  private queuePos(c: Card) {
    this.pendingPos.add(c.key);
    this.saved.set(c.key, this.stateOf(c));
    clearTimeout(this.posTimer);
    this.posTimer = window.setTimeout(() => this.flushPos(), 250);
  }

  private flushPos() {
    const list: CardPos[] = [];
    for (const k of this.pendingPos) {
      const c = this.cards.get(k);
      if (c) list.push({ source: c.source, id: c.id, x: c.x, y: c.y, z: c.z });
    }
    this.pendingPos.clear();
    if (list.length) this.api.savePositions(list).catch((e) => this.toast('Kunne ikke gemme: ' + e));
  }

  private queueBoxes() {
    clearTimeout(this.boxTimer);
    this.boxTimer = window.setTimeout(() => {
      const list = this.boxes.map(({ id, name, tag, x, y, w, h: bh }) => ({ id, name, tag, x, y, w, h: bh }));
      this.api.saveBoxes(list).catch((e) => this.toast('Kunne ikke gemme: ' + e));
    }, 250);
  }

  private stateOf(c: Card): CardState {
    return { source: c.source, id: c.id, x: c.x, y: c.y, z: c.z, status: c.status, sub: c.sub, note: c.note, name: c.name };
  }

  // ---------- menus ----------

  private closeMenu() {
    this.menu.classList.remove('on');
  }

  private place(x: number, y: number, focus: boolean) {
    const m = this.menu;
    m.style.left = '0px';
    m.style.top = '0px';
    m.classList.add('on');
    const r = m.getBoundingClientRect();
    m.style.left = Math.max(8, Math.min(x, innerWidth - r.width - 8)) + 'px';
    m.style.top = Math.max(8, Math.min(y, innerHeight - r.height - 8)) + 'px';
    if (focus) (m.querySelector('button') as HTMLButtonElement | null)?.focus();
  }

  private act(label: string, f: () => void, cls = '') {
    const b = h('button', cls, label);
    b.type = 'button';
    b.setAttribute('role', 'menuitem');
    b.addEventListener('click', () => {
      this.closeMenu();
      f();
    });
    this.menu.append(b);
    return b;
  }

  private cardMenu(c: Card, x: number, y: number, focus = false) {
    const m = this.menu;
    m.textContent = '';
    const item = (s: string) => {
      const cur = c.status === s;
      const b = h('button', cur ? 'cur' : '');
      b.type = 'button';
      b.setAttribute('role', 'menuitem');
      b.append(h('span', 'dot ' + sClass(s)), h('span', '', s + (cur ? ' ✓' : '')));
      b.addEventListener('click', () => this.setStatus(c, s));
      if (!DEFAULT_STATUSES.includes(s)) {
        const x2 = h('span', 'x', '×');
        x2.title = 'Glem status';
        x2.setAttribute('aria-label', 'Glem status ' + s);
        x2.addEventListener('click', (ev) => {
          ev.stopPropagation();
          this.api.forgetStatus(s).then((l) => {
            this.recent = l.recent;
            this.statuses = l.statuses;
            this.cardMenu(c, parseFloat(m.style.left), parseFloat(m.style.top));
          });
        });
        b.append(x2);
      }
      m.append(b);
    };
    const recent = this.recent.filter((s) => s);
    if (recent.length) {
      m.append(h('div', 'lbl', 'Senest anvendte'));
      recent.forEach(item);
    }
    const rest = this.statuses.filter((s) => !recent.includes(s));
    if (rest.length) {
      m.append(h('div', 'lbl', recent.length ? 'Alle' : 'Status'));
      rest.forEach(item);
    }
    const row = h('div', 'row');
    const inp = h('input');
    inp.placeholder = 'Ny status…';
    inp.setAttribute('aria-label', 'Ny status');
    inp.maxLength = 40;
    const add = h('button', '', 'Sæt');
    add.type = 'button';
    const go = () => {
      const v = inp.value.trim();
      if (v) this.setStatus(c, v);
    };
    add.addEventListener('click', go);
    inp.addEventListener('keydown', (k) => {
      if (k.key === 'Enter') go();
    });
    row.append(inp, add);
    m.append(row, h('hr'));
    if (c.status) this.act('Fjern status', () => this.setStatus(c, ''));
    this.act('Navn, subtag og kommentar…', () => this.editCard(c));
    if (c.project) this.act('Kopiér projektsti', () => this.copy(c.project!, 'Projektsti kopieret'));
    this.act('Kopiér session-id', () => this.copy(c.id, 'Session-id kopieret'));
    this.place(x, y, focus);
  }

  private setStatus(c: Card, s: string) {
    this.closeMenu();
    c.status = s;
    if (this.paint(c)) c.h = c.el.offsetHeight || DEF_H;
    this.saved.set(c.key, this.stateOf(c));
    this.api
      .setStatus(c.source, c.id, s)
      .then((l) => {
        this.recent = l.recent;
        this.statuses = l.statuses;
      })
      .catch((e) => this.toast('Kunne ikke gemme: ' + e));
    this.refreshDerived();
  }

  private boxMenu(b: Box, x: number, y: number, focus = false) {
    this.menu.textContent = '';
    this.menu.append(h('div', 'lbl', b.name));
    for (const [label, cmp] of SORTS) this.act(label, () => this.tidy(b, cmp));
    this.menu.append(h('hr'));
    this.act('Navn og tag…', () => this.editBox(b));
    this.act('Slet kasse', () => this.deleteBox(b), 'danger');
    this.place(x, y, focus);
  }

  private copy(text: string, msg: string) {
    navigator.clipboard.writeText(text).then(
      () => this.toast(msg),
      () => this.toast('Kunne ikke kopiere'),
    );
  }

  private toast(msg: string) {
    const t = this.toastEl;
    t.textContent = msg;
    t.classList.add('on');
    clearTimeout(Number(t.dataset.timer));
    t.dataset.timer = String(setTimeout(() => t.classList.remove('on'), 1800));
  }

  // ---------- layout: sort, tidy, organise ----------

  /** Lays cards out in a grid; returns the bottom of the last row. */
  private grid(kids: Card[], x0: number, y0: number, cols: number): number {
    let y = y0;
    let rowH = 0;
    kids.forEach((c, i) => {
      const col = i % cols;
      if (i && !col) {
        y += rowH + GAP;
        rowH = 0;
      }
      c.x = x0 + col * (W + GAP);
      c.y = y;
      rowH = Math.max(rowH, c.h);
    });
    return y + rowH;
  }

  private lay(b: Box, kids: Card[], shrink: boolean) {
    if (b.w < MIN_BOX_W) b.w = MIN_BOX_W;
    const cols = Math.max(1, Math.floor((b.w - PAD * 2 + GAP) / (W + GAP)));
    const need = kids.length ? this.grid(kids, b.x + PAD, b.y + HEAD, cols) + PAD - b.y : 110;
    b.h = shrink ? Math.max(110, need) : Math.max(b.h, need);
  }

  private animate(moved: Iterable<Card>) {
    this.canvas.classList.add('tidy');
    for (const b of this.boxes) this.drawBox(b);
    for (const c of moved) {
      this.position(c);
      this.queuePos(c);
    }
    this.queueBoxes();
    setTimeout(() => {
      this.canvas.classList.remove('tidy');
      this.refreshDerived();
    }, 300);
  }

  private tidy(b: Box, cmp: Sorter[1]) {
    const kids = [...this.cards.values()].filter((c) => this.boxOf(c) === b).sort(cmp);
    if (!kids.length) return;
    this.lay(b, kids, false);
    this.animate(kids);
  }

  /** "Ryd op": boxes in rows, cards in a grid in each box, loose cards gathered below. */
  private organize() {
    this.closeMenu();
    const pos = SORTS[0][1];
    const kids = new Map<Box, Card[]>();
    const loose: Card[] = [];
    for (const c of this.cards.values()) {
      const b = this.boxOf(c);
      if (b) {
        if (!kids.has(b)) kids.set(b, []);
        kids.get(b)!.push(c);
      } else loose.push(c);
    }
    const limit = Math.max(300, this.wrap.clientWidth) - 16;
    const order = [...this.boxes].sort((a, b) => Math.round(a.y / 150) - Math.round(b.y / 150) || a.x - b.x);
    let x = 16;
    let y = 16;
    let rowH = 0;
    for (const b of order) {
      const k = (kids.get(b) ?? []).sort(pos);
      b.w = Math.max(b.w, MIN_BOX_W);
      if (x > 16 && x + b.w > limit) {
        x = 16;
        y += rowH + 16;
        rowH = 0;
      }
      b.x = x;
      b.y = y;
      this.lay(b, k, true);
      x += b.w + 16;
      rowH = Math.max(rowH, b.h);
    }
    if (loose.length) {
      y += order.length ? rowH + 24 : 0;
      this.grid(loose.sort(pos), 16, y, Math.max(1, Math.floor((limit - 16 + GAP) / (W + GAP))));
    }
    this.animate(this.cards.values());
  }

  // ---------- sheets ----------

  private open(title: string) {
    this.closeMenu();
    this.sheet.textContent = '';
    this.sheet.append(h('h4', '', title));
    this.veil.classList.add('on');
  }

  private shut() {
    this.veil.classList.remove('on');
    this.onSave = null;
  }

  private field(label: string, value: string, area = false): HTMLInputElement | HTMLTextAreaElement {
    const l = h('label', '', label);
    const i = area ? h('textarea') : h('input');
    i.value = value;
    l.append(i);
    this.sheet.append(l);
    return i;
  }

  private acts(extra?: HTMLElement) {
    const a = h('div', 'acts');
    if (extra) a.append(extra);
    a.append(h('span', 'sp'));
    const c = h('button', 'btn', 'Annullér');
    c.type = 'button';
    c.addEventListener('click', () => this.shut());
    const s = h('button', 'btn pri', 'Gem');
    s.type = 'submit';
    a.append(c, s);
    this.sheet.append(a);
  }

  private editCard(c: Card) {
    this.open('Rediger kort');
    const n = this.field('Navn på boardet', c.name || c.title);
    this.sheet.append(h('small', '', `Originalt navn i ${SRC[c.source]}: ${c.title}`));
    const s = this.field('Subtag', c.sub);
    s.placeholder = 'fx afventer UX';
    const t = this.field('Kommentar', c.note, true);
    const r = h('button', 'btn', 'Brug originalt navn');
    r.type = 'button';
    r.addEventListener('click', () => {
      n.value = c.title;
    });
    this.acts(r);
    this.onSave = () => {
      const v = n.value.trim();
      c.name = v && v !== c.title ? v : '';
      c.sub = s.value.trim();
      c.note = t.value.trim();
      if (this.paint(c)) c.h = c.el.offsetHeight || DEF_H;
      this.saved.set(c.key, this.stateOf(c));
      this.api.updateCard(c.source, c.id, c.name, c.sub, c.note).catch((e) => this.toast('Kunne ikke gemme: ' + e));
      this.refreshDerived();
    };
    n.focus();
    n.select();
  }

  private editBox(b: Box) {
    this.open('Rediger kasse');
    const n = this.field('Navn', b.name);
    const t = this.field('Tag til kort i kassen (tom = intet tag)', b.tag);
    t.placeholder = 'fx AFVENTER';
    const d = h('button', 'btn danger', 'Slet kasse');
    d.type = 'button';
    d.addEventListener('click', () => {
      this.shut();
      this.deleteBox(b);
    });
    this.acts(d);
    this.onSave = () => {
      b.name = n.value.trim() || 'Kasse';
      b.tag = t.value.trim().replace(/^\[|\]$/g, '').toUpperCase();
      this.drawBoxHead(b);
      this.api.upsertBox(this.plainBox(b)).catch((e) => this.toast('Kunne ikke gemme: ' + e));
      this.refreshDerived();
    };
    n.focus();
    n.select();
  }

  private settings() {
    this.open('Indstillinger');
    const d = this.field('Skjul sessioner, der ikke kan arkiveres, efter dage uden aktivitet', String(this.staleDays));
    d.setAttribute('type', 'number');
    d.setAttribute('min', '0');
    d.setAttribute('max', '3650');
    this.sheet.append(
      h(
        'p',
        '',
        'Gælder Claude Code-sessioner fra terminalen og Copilot-sessioner, som kilden ikke selv kan arkivere. 0 slår grænsen fra. Chats fra Claude desktop-appen følger appens egen arkivering.',
      ),
    );
    const wl = h('label', 'check');
    const wb = h('input');
    wb.type = 'checkbox';
    wb.checked = this.writeback.enabled;
    wl.append(wb, h('span', '', 'Skriv kasse-tag i chattens navn i Claude og Copilot'));
    this.sheet.append(
      wl,
      h(
        'p',
        '',
        'Et kort i kassen "Afventer" får navnet "[AFVENTER] …" i Claude og Copilot. Tagget skiftes, når kortet flyttes til en anden kasse, og fjernes, når det trækkes ud. Slås det fra, fjernes alle tags igen. Claude-appen holder navne i hukommelsen, så dens chats får tagget, når appen lukkes, og viser det ved næste start.',
      ),
    );
    this.acts();
    this.onSave = () => {
      const v = Math.max(0, Math.min(3650, Math.round(Number(d.value) || 0)));
      if (v !== this.staleDays) {
        this.staleDays = v;
        this.api.setStaleDays(v).catch((e) => this.toast('Kunne ikke gemme: ' + e));
      }
      if (wb.checked !== this.writeback.enabled) {
        this.writeback = { ...this.writeback, enabled: wb.checked };
        this.api.setWriteback(wb.checked).catch((e) => this.toast('Kunne ikke gemme: ' + e));
        this.toast(wb.checked ? 'Kasse-tags skrives nu i chat-navnene' : 'Kasse-tags fjernes fra chat-navnene');
        this.updateCount();
      }
    };
    d.focus();
  }

  private plainBox(b: Box): BoardBox {
    return { id: b.id, name: b.name, tag: b.tag, x: b.x, y: b.y, w: b.w, h: b.h };
  }

  private deleteBox(b: Box) {
    this.boxes = this.boxes.filter((x) => x !== b);
    b.el.remove();
    this.api.deleteBox(b.id).catch((e) => this.toast('Kunne ikke slette: ' + e));
    this.refreshDerived();
    this.toast(`Kassen "${b.name}" er slettet`);
  }

  private async newBox() {
    const bx: BoardBox = {
      id: 0,
      name: 'Ny kasse',
      tag: '',
      x: Math.round(this.wrap.scrollLeft + 24),
      y: Math.round(this.wrap.scrollTop + 24),
      w: 250,
      h: 220,
    };
    bx.id = await this.api.upsertBox(bx);
    const b = this.addBox(bx);
    this.refreshDerived();
    this.editBox(b);
  }

  private setTheme(t: string, save: boolean) {
    this.theme = (THEMES as readonly string[]).includes(t) ? t : 'auto';
    const root = document.documentElement;
    if (this.theme === 'auto') delete root.dataset.theme;
    else root.dataset.theme = this.theme;
    const btn = document.getElementById('theme') as HTMLElement;
    btn.textContent = THEME_ICON[this.theme];
    btn.title = 'Tema: ' + THEME_NAME[this.theme];
    btn.setAttribute('aria-label', btn.title);
    if (save) this.api.setTheme(this.theme).catch(() => {});
  }

  private wireGlobal() {
    document.getElementById('addBox')!.addEventListener('click', () => void this.newBox());
    document.getElementById('tidyAll')!.addEventListener('click', () => this.organize());
    document.getElementById('settings')!.addEventListener('click', () => this.settings());
    document.getElementById('theme')!.addEventListener('click', () => {
      const i = THEMES.indexOf(this.theme as (typeof THEMES)[number]);
      this.setTheme(THEMES[(i + 1) % THEMES.length], true);
    });
    document.addEventListener(
      'pointerdown',
      (ev) => {
        if (!this.menu.contains(ev.target as Node)) this.closeMenu();
      },
      true,
    );
    document.addEventListener('keydown', (k) => {
      if (k.key === 'Escape') {
        this.closeMenu();
        this.shut();
      }
    });
    this.sheet.addEventListener('submit', (ev) => {
      ev.preventDefault();
      const f = this.onSave;
      this.shut();
      f?.();
    });
    this.veil.addEventListener('pointerdown', (ev) => {
      if (ev.target === this.veil) this.shut();
    });
    window.addEventListener('beforeunload', () => this.flushPos());
    // A late font changes text wrapping: measure the cards again.
    document.fonts.addEventListener('loadingdone', () => {
      for (const c of this.cards.values()) c.h = c.el.offsetHeight || DEF_H;
      this.refreshDerived();
    });
  }
}
