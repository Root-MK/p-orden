import '@fontsource/ibm-plex-sans/latin-400.css';
import '@fontsource/ibm-plex-sans/latin-500.css';
import '@fontsource/ibm-plex-sans/latin-600.css';
import '@fontsource/ibm-plex-mono/latin-400.css';
import '@fontsource/ibm-plex-mono/latin-500.css';
import './styles.css';
import { api } from './api';
import { BoardView } from './board';

// The webview's own context menu (Reload, Inspect…) never belongs on the board.
document.addEventListener('contextmenu', (e) => {
  const t = e.target as HTMLElement;
  if (!t.closest('input,textarea')) e.preventDefault();
});

void api.then(async (a) => {
  // Card heights are measured when cards are placed, so the real fonts must
  // be in first. Fonts load only when asked for, so ask for each face.
  const faces = ['400 14px "IBM Plex Sans"', '500 14px "IBM Plex Sans"', '600 14px "IBM Plex Sans"', '400 11px "IBM Plex Mono"', '500 11px "IBM Plex Mono"'];
  await Promise.all(faces.map((f) => document.fonts.load(f))).catch(() => {});
  await document.fonts.ready;
  const view = new BoardView(a);
  await view.load();
});
