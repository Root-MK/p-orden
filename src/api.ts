// Bridge to the Rust core. Outside Tauri (plain `npm run dev` in a browser)
// a small in-memory mock with sample data stands in, so the UI can be worked
// on without the desktop shell.

export type Source = 'claude' | 'copilot';

export interface Session {
  id: string;
  source: Source;
  title: string;
  project: string | null;
  last_active: number;
  archived: boolean;
}

export interface CardState {
  source: Source;
  id: string;
  x: number | null;
  y: number | null;
  z: number;
  status: string;
  sub: string;
  note: string;
  name: string;
}

export interface BoardBox {
  id: number;
  name: string;
  tag: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface WritebackStatus {
  enabled: boolean;
  /** Titles waiting for their app (Claude, Copilot) to close. */
  pending: number;
}

export interface CardTag {
  source: Source;
  id: string;
  tag: string;
}

export interface Board {
  sessions: Session[];
  cards: CardState[];
  boxes: BoardBox[];
  recent: string[];
  statuses: string[];
  theme: string;
  stale_days: number;
  writeback: WritebackStatus;
}

export interface CardPos {
  source: Source;
  id: string;
  x: number;
  y: number;
  z: number;
}

export interface StatusLists {
  recent: string[];
  statuses: string[];
}

export interface Api {
  board(): Promise<Board>;
  savePositions(cards: CardPos[]): Promise<void>;
  updateCard(source: Source, id: string, name: string, sub: string, note: string): Promise<void>;
  setStatus(source: Source, id: string, status: string): Promise<StatusLists>;
  forgetStatus(name: string): Promise<StatusLists>;
  upsertBox(b: BoardBox): Promise<number>;
  saveBoxes(boxes: BoardBox[]): Promise<void>;
  deleteBox(id: number): Promise<void>;
  setTheme(theme: string): Promise<void>;
  setStaleDays(days: number): Promise<void>;
  onSessions(cb: (s: Session[]) => void): void;
  setBoxTags(tags: CardTag[]): Promise<void>;
  setWriteback(enabled: boolean): Promise<void>;
  onWriteback(cb: (w: WritebackStatus) => void): void;
}

const inTauri = '__TAURI_INTERNALS__' in window;

async function tauriApi(): Promise<Api> {
  const { invoke } = await import('@tauri-apps/api/core');
  const { listen } = await import('@tauri-apps/api/event');
  return {
    board: () => invoke('board'),
    savePositions: (cards) => invoke('save_positions', { cards }),
    updateCard: (source, id, name, sub, note) => invoke('update_card', { source, id, name, sub, note }),
    setStatus: (source, id, status) => invoke('set_status', { source, id, status }),
    forgetStatus: (name) => invoke('forget_status', { name }),
    upsertBox: (b) => invoke('upsert_box', { b }),
    saveBoxes: (boxes) => invoke('save_boxes', { boxes }),
    deleteBox: (id) => invoke('delete_box', { id }),
    setTheme: (theme) => invoke('set_theme', { theme }),
    setStaleDays: (days) => invoke('set_stale_days', { days }),
    onSessions: (cb) => {
      void listen<Session[]>('sessions', (e) => cb(e.payload));
    },
    setBoxTags: (tags) => invoke('set_box_tags', { tags }),
    setWriteback: (enabled) => invoke('set_writeback', { enabled }),
    onWriteback: (cb) => {
      void listen<WritebackStatus>('writeback', (e) => cb(e.payload));
    },
  };
}

function mockApi(): Api {
  const DEFAULTS = ['I gang', 'Afventer', 'Til review', 'Blokeret', 'Færdig'];
  const now = Date.now();
  const min = 60_000;
  const s = (id: string, source: Source, title: string, project: string, ago: number): Session => ({
    id, source, title, project, last_active: now - ago, archived: false,
  });
  let sessions: Session[] = [
    s('c1', 'claude', 'Fix flaky CI-tests', 'C:\\src\\platform', 4 * min),
    s('c2', 'copilot', 'Refaktor import-pipeline', '/home/dev/src/services', 22 * min),
    s('c3', 'claude', 'session-7f3a: filter ui', 'C:\\src\\webapp', 120 * min),
    s('c4', 'copilot', 'Opgradér til .NET 9', '/home/dev/src/platform', 26 * 60 * min),
    s('c5', 'claude', 'CSV-eksport: kolonnevalg', 'C:\\src\\webapp', 11 * min),
    s('c6', 'copilot', 'Eksport-API endpoint', '/home/dev/src/services', 60 * min),
    s('c7', 'claude', 'Dokumentér eksportformat', 'C:\\src\\docs', 3 * 60 * min),
    s('c8', 'claude', 'Undersøg langsom opstart', 'C:\\src\\platform', min),
    s('c9', 'copilot', 'New session', '/home/dev/src/webapp', 0),
  ];
  const cards = new Map<string, CardState>();
  let boxes: BoardBox[] = [
    { id: 1, name: 'Indbakke', tag: '', x: 16, y: 16, w: 250, h: 440 },
    { id: 2, name: 'I gang', tag: '', x: 282, y: 16, w: 250, h: 330 },
    { id: 3, name: 'Afventer', tag: 'AFVENTER', x: 282, y: 362, w: 250, h: 320 },
    { id: 4, name: 'Eksport-feature', tag: '', x: 548, y: 16, w: 476, h: 330 },
    { id: 5, name: 'Til review', tag: 'REVIEW', x: 548, y: 362, w: 250, h: 320 },
  ];
  const used = new Map<string, number>([['Afventer', now - 2], ['I gang', now - 1]]);
  let nextBox = 6;
  let listener: ((s: Session[]) => void) | null = null;
  const writeback = { enabled: false, pending: 0 };
  let wbListener: ((w: { enabled: boolean; pending: number }) => void) | null = null;
  const card = (source: Source, id: string) => {
    const k = source + ':' + id;
    let c = cards.get(k);
    if (!c) {
      c = { source, id, x: null, y: null, z: 0, status: '', sub: '', note: '', name: '' };
      cards.set(k, c);
    }
    return c;
  };
  const lists = (): StatusLists => {
    const recent = [...used.entries()].sort((a, b) => b[1] - a[1]).slice(0, 3).map((e) => e[0]);
    const statuses = [...DEFAULTS, ...[...used.keys()].filter((x) => !DEFAULTS.includes(x))];
    return { recent, statuses };
  };
  // A board like the prototype's, so the mock looks lived in.
  const put = (id: string, x: number, y: number, extra: Partial<CardState> = {}) => {
    const src = sessions.find((x2) => x2.id === id)!.source;
    cards.set(src + ':' + id, { source: src, id, x, y, z: 1, status: '', sub: '', note: '', name: '', ...extra });
  };
  put('c1', 298, 58, { status: 'I gang' });
  put('c2', 298, 176, { status: 'I gang', sub: 'mangler testdata' });
  put('c3', 298, 404, { name: 'Nyt filterpanel', sub: 'afventer UX', note: 'UX sender mockups torsdag' });
  put('c4', 298, 552, { sub: 'afventer release-vindue' });
  put('c5', 564, 58, { status: 'I gang' });
  put('c6', 790, 58, { status: 'Til review' });
  put('c7', 564, 176);
  // Simulate a new chat and an archived one, so the live paths can be seen.
  setTimeout(() => {
    sessions = [s('c10', 'claude', 'Tilføj logging til sync-job', 'C:\\src\\services', 0), ...sessions];
    listener?.(sessions);
  }, 4000);
  return {
    board: async () => ({
      sessions, cards: [...cards.values()], boxes: boxes.map((b) => ({ ...b })), ...lists(), theme: new URLSearchParams(location.search).get('theme') ?? 'auto', stale_days: 30,
      writeback: { ...writeback },
    }),
    savePositions: async (list) => {
      for (const p of list) Object.assign(card(p.source, p.id), { x: p.x, y: p.y, z: p.z });
    },
    updateCard: async (source, id, name, sub, note) => {
      Object.assign(card(source, id), { name, sub, note });
    },
    setStatus: async (source, id, status) => {
      card(source, id).status = status;
      if (status) used.set(status, Date.now());
      return lists();
    },
    forgetStatus: async (name) => {
      used.delete(name);
      return lists();
    },
    upsertBox: async (b) => {
      if (!b.id) {
        const nb = { ...b, id: nextBox++ };
        boxes.push(nb);
        return nb.id;
      }
      boxes = boxes.map((x) => (x.id === b.id ? { ...b } : x));
      return b.id;
    },
    saveBoxes: async (list) => {
      for (const b of list) boxes = boxes.map((x) => (x.id === b.id ? { ...x, x: b.x, y: b.y, w: b.w, h: b.h } : x));
    },
    deleteBox: async (id) => {
      boxes = boxes.filter((b) => b.id !== id);
    },
    setTheme: async () => {},
    setStaleDays: async () => {},
    onSessions: (cb) => {
      listener = cb;
    },
    setBoxTags: async () => {},
    setWriteback: async (enabled) => {
      writeback.enabled = enabled;
      wbListener?.({ ...writeback });
    },
    onWriteback: (cb) => {
      wbListener = cb;
    },
  };
}

export const api: Promise<Api> = inTauri ? tauriApi() : Promise.resolve(mockApi());
