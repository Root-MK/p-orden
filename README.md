<div align="center">

# p-orden

**A local whiteboard for your open AI coding chats.**

Every open session in **Claude Code** and **GitHub Copilot** becomes a card on a
free canvas. Drag cards into boxes, give them a status, a sub-tag and a note,
and always know what is waiting, what is in review and what is done.

[Download for Windows](https://github.com/Root-MK/p-orden/releases/latest) ·
[How it works](#how-it-works) ·
[Build from source](#build-from-source)

![p-orden in the light theme](docs/screenshot-light.png)

</div>

## Why

If you run several AI coding agents at once, the chat list in each tool turns
into a pile: which one was waiting for me, which one is blocked on UX, which
one is ready for review? p-orden reads the sessions your tools already keep on
disk and puts them on one board that you arrange the way you think.

- **Fully local.** No account, no network calls, no telemetry. Your board lives
  in a SQLite file on your machine.
- **Live.** New chats appear in the *Indbakke* (inbox) box within a second or
  two. Chats you archive or delete in Claude or Copilot leave the board.
- **Read-only by default.** p-orden never touches the tools' files unless you
  turn on [box tags in chat titles](#box-tags-in-chat-titles).

## Features

| | |
| --- | --- |
| **Cards** | One per open chat: source, name, project folder, last activity. Rename a card on the board without renaming the chat; the original name stays visible. |
| **Boxes** | Named outline boxes. Move them (cards come along), resize, delete. A card belongs to the smallest box that holds its centre. |
| **Box tags** | Give a box a tag such as `AFVENTER` and every card in it shows `[AFVENTER]` until you drag it out. |
| **Status** | Right-click a card (long-press on touch, or the menu key): recent statuses first, built-in ones, and your own. Plus a sub-tag (`afventer UX`) and a note. |
| **Sorting** | Right-click a box: line cards up, or sort by name, status, source or latest activity. |
| **Ryd op** | Tidies the whole board: boxes in rows, cards in a grid inside each box, loose cards gathered below. |
| **Box tags in chat titles** | Optional: the chat itself is renamed `[AFVENTER] Lore planner` in Claude or Copilot. [Details](#box-tags-in-chat-titles). |
| **Themes** | Light and dark, following the system or set by hand. |

The interface is in Danish, like the [original prototype](docs/demo.html).

<details>
<summary>Dark theme</summary>

![p-orden in the dark theme](docs/screenshot-dark.png)

</details>

## Install

### Windows

Download `p-orden_x.y.z_x64_en-US.msi` from the
[latest release](https://github.com/Root-MK/p-orden/releases/latest) and run it.
The installer is not code-signed yet, so Windows SmartScreen may ask you to
confirm (*More info* → *Run anyway*). p-orden needs the WebView2 runtime, which
is part of Windows 10 and 11.

### macOS and Linux

The code is cross-platform, and CI builds `.dmg`, `.deb`, `.rpm` and
`.AppImage` packages on every push; download them from the run's artifacts, or
[build from source](#build-from-source). These builds are not tested on real
hardware yet.

## How it works

### Where the chats come from

| Tool | Files read |
| --- | --- |
| **Claude Code** (terminal and the Claude desktop app) | `~/.claude/projects/<project>/<session>.jsonl` (or `$CLAUDE_CONFIG_DIR`), and the desktop app's per-chat metadata for titles and archiving |
| **GitHub Copilot** (CLI and desktop app) | `~/.copilot/session-state/<id>/workspace.yaml` and `events.jsonl`, the older `session-state/<id>.jsonl`, and `~/.copilot/session-store.db` (or `$COPILOT_HOME`) |

Both formats are undocumented. [`docs/kilder.md`](docs/kilder.md) (Danish)
records exactly where each field comes from and how it was found.

**Which chats count as open?** Claude desktop chats follow the app's own
archiving. Tools without an archive (Claude Code in a terminal, Copilot) count
as closed after 30 days without activity; change that under ⚙.

**Fast on huge transcripts.** Transcripts can reach hundreds of megabytes.
p-orden reads only the first 64 KB and the last 256 KB of each file and caches
the result per file. A full scan of about 20 chats takes under 20 ms, and a
re-scan after a change about 2 ms. Folders are watched with debounced file
events, so the board updates without polling.

### Box tags in chat titles

Turn on **⚙ → Skriv kasse-tag i chattens navn i Claude og Copilot** and the
chats themselves get the box tag:

```
Lore planner            →  drag into "Afventer"     →  [AFVENTER] Lore planner
[AFVENTER] Lore planner →  move to "Til review"     →  [REVIEW] Lore planner
[REVIEW] Lore planner   →  drag out of all boxes    →  Lore planner
```

- Only a leading `[TAG] ` prefix is ever added or removed, and only for tags
  p-orden wrote itself or that belong to a box. A title such as `[wip] idea`
  that you wrote stays as it is.
- Rename a chat in Claude or Copilot while it is in a box: your new name is
  kept and the tag goes back on.
- Turn the option off and every tag p-orden added is removed again.

p-orden renames chats the way the tools do:

| Tool | What is written |
| --- | --- |
| Claude Code | A `custom-title` line appended to the transcript and `custom-title.json` with `by: "user"`, exactly what `/rename` in a terminal does. For desktop chats, also the title in the app's metadata. |
| Copilot | The `name:` key in the session's `workspace.yaml`. |

> [!NOTE]
> **Claude desktop app.** The running app keeps chat titles in memory and
> overwrites outside changes to its metadata within seconds. It does contain
> code that adopts titles set from a terminal, but on the tested version that
> code is behind a server-side feature gate that is switched off. So p-orden
> writes the terminal-style title at once, which the Claude Code engine picks
> up straight away and the app will adopt live once that gate is on. It writes
> the app's own metadata the moment the app is closed; the toolbar shows how
> many renames are waiting. The tags then show in Claude's sidebar from its
> next start. p-orden does not modify the app or its feature flags. Details in
> [`docs/kilder.md`](docs/kilder.md).

## Build from source

You need [Rust](https://rustup.rs) (stable), Node.js 20 or newer, and the
[Tauri 2 prerequisites](https://tauri.app/start/prerequisites/) for your
platform. On Windows that is Visual Studio Build Tools with the *Desktop
development with C++* workload; on Debian or Ubuntu it is
`libwebkit2gtk-4.1-dev` and friends.

```sh
git clone https://github.com/Root-MK/p-orden.git
cd p-orden
npm install
npm run tauri dev      # run with hot reload
npm run tauri build    # installers in target/release/bundle
```

`npm run dev` serves the interface in a plain browser with sample data, which
is handy for UI work without the desktop shell.

### Tests

```sh
cargo test -p porden-core   # adapters, store and tag write-back against anonymised fixtures
npm run typecheck
cargo run -p porden-core --example scan   # what p-orden would show on this machine, with timings
```

### Layout

```
crates/core/       the core library, no UI
  sources/         SessionSource trait, Claude Code and Copilot adapters
  store.rs         the board's SQLite state
  tags.rs          [TAG] prefix rules
  writeback.rs     writing box tags into chat titles
  tests/fixtures/  anonymised session files
src-tauri/         the Tauri 2 app: commands, file watching, events
src/               the board UI, plain TypeScript, no framework
docs/              data-source notes (kilder.md) and the prototype (demo.html)
```

Board state lives in `board.sqlite3` in the app's data folder:
`%APPDATA%\dev.porden.app` on Windows,
`~/Library/Application Support/dev.porden.app` on macOS and
`~/.local/share/dev.porden.app` on Linux.

## Contributing

Issues and pull requests are welcome. The session formats change with the
tools, so a bug report is most useful with the tool's version and, if you can,
an anonymised sample of the file that p-orden misreads (see the fixtures in
`crates/core/tests/fixtures`).

## License

[MIT](LICENSE)
