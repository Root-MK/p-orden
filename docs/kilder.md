# Datakilder

p-orden læser to kilder. Begge formater er udokumenterede, så alt herunder er
fundet ved at undersøge rigtige filer (Claude Code, december 2026) eller, for
Copilot, fra offentlige reverse-engineering-noter, fordi der ingen
Copilot-sessioner findes på udviklingsmaskinen. p-orden læser filerne og skriver
kun i dem, hvis brugeren slår *kasse-tag i chattens navn* til (se afsnittet "Skrivning af kasse-tags").

## 1. Claude Code

### Filer

| Sti | Indhold |
| --- | --- |
| `~/.claude/projects/<kodet-sti>/<session-uuid>.jsonl` | Transskriptionen. Én JSON-linje pr. hændelse. Kan blive meget stor (over 600 MB set). |
| `~/.claude/projects/<kodet-sti>/<session-uuid>/custom-title.json` | `{"customTitle": "...", "by": "...", "at": "<ISO>"}`. Findes kun, når sessionen har fået en titel. |
| `~/.claude/projects/<kodet-sti>/<session-uuid>/subagents/*.jsonl` | Under-agenter. Ignoreres. |
| `~/.claude/projects/<kodet-sti>/<session-uuid>.desktop-released.json` | `{"v":1,"releasedAt":"<ISO>","reason":"delete"}`. Skrives af desktop-appen, når en chat slettes. |
| Desktop-appens metadata (se nedenfor) | Titel, arkiveret, seneste aktivitet for chats startet i Claude desktop-appen. |

`<kodet-sti>` er projektstien med `:`, `\`, `/` og `.` erstattet af `-`.
Den kan ikke afkodes entydigt, så projektstien tages fra transskriptionen.

### JSONL-linjer, der bruges

Hver linje har `type`. Relevante felter:

- `cwd` (på `user`, `assistant`, `system`, `attachment`): projektstien. Den første forekomst bruges.
- `timestamp` (ISO 8601): tidspunkt for linjen.
- `entrypoint`: `"cli"` eller `"claude-desktop"`, altså hvor sessionen er startet.
- `type: "custom-title"`, `customTitle`: titel. Gentages mange gange; den sidste gælder.
- `type: "summary"`, `summary`: ældre format for automatisk titel.
- `type: "user"`, `message.content` (streng eller liste af blokke med `type: "text"`): første brugerbesked er sidste udvej som titel. Linjer med `isMeta: true` springes over.

### Desktop-appens metadata

Claude desktop-appen gemmer en JSON-fil pr. chat:

- Windows: `%LOCALAPPDATA%\Claude-Data\<profil>\claude-code-sessions\<konto>\<org>\local_<uuid>.json`
  (ældre: `%APPDATA%\Claude\claude-code-sessions\...`)
- macOS: `~/Library/Application Support/Claude/claude-code-sessions/...`
- Linux: `~/.config/Claude/claude-code-sessions/...`

p-orden leder rekursivt (maks. 4 niveauer) efter `local_*.json` under disse rødder.

| Felt | Betydning |
| --- | --- |
| `sessionId` | `local_<uuid>`, desktop-appens id. |
| `cliSessionId` | Id på JSONL-filen (`<session-uuid>`). |
| `title` | Titlen, som vist i appens sidebar. |
| `cwd`, `originCwd` | Projektsti. |
| `lastActivityAt` | Seneste aktivitet, millisekunder siden epoch. |
| `createdAt` | Oprettet, millisekunder siden epoch. |
| `isArchived` | `true`, når chatten er arkiveret. |

Ved siden af ligger:

- `archived-sessions.idx`: `{"v":1,"archived":["local_<uuid>", ...]}`.
- `deleted_<uuid>`: tom markør (indhold er tidsstempler), som betyder, at chatten `local_<uuid>` er slettet.

### Felter i p-orden

| p-orden-felt | Kilde, i prioriteret rækkefølge |
| --- | --- |
| id | `<session-uuid>` (filnavnet). For desktop-chats uden JSONL endnu: `cliSessionId`. |
| titel | desktop `title` → sidste `custom-title` i filens hale → `custom-title.json` → `summary` → første brugerbesked (forkortet) → "Unavngiven session". |
| projektsti | første `cwd` i filens hoved → desktop `cwd`. |
| sidst aktiv | største af det sidste `timestamp` i filens hale og desktop `lastActivityAt`. Filens ændringstid bruges kun, hvis der ingen tidsstempler er, fordi desktop-appen rører filen, når en chat åbnes. |
| arkiveret | desktop `isArchived`, eller id i `archived-sessions.idx`. |
| slettet | JSONL-filen fjernet, `deleted_<uuid>`-markør, eller `.desktop-released.json` ved siden af. |

### Regler for "åben"

1. Desktop-chat (JSONL med `entrypoint: "claude-desktop"`, eller `local_*.json` findes): åben, hvis den ikke er arkiveret eller slettet.
   En desktop-JSONL, som ingen `local_*.json` peger på, er en chat, appen har ryddet væk (fx efter `/clear`), og den vises ikke, når appens metadata findes på maskinen.
2. Ren CLI-session: CLI'en har ingen arkivering. Sessionen regnes som åben, indtil den har været inaktiv i over 30 dage
   (samme grænse som Claude Codes standard `cleanupPeriodDays`, hvorefter filen alligevel slettes). Grænsen kan ændres i appen.

### Ydeevne

Filerne kan være flere hundrede MB. p-orden læser derfor kun de første 64 KB (cwd,
første besked) og de sidste 256 KB (titel), og husker resultatet pr. fil ud fra
størrelse og ændringstid, så kun ændrede filer læses igen.

## 2. GitHub Copilot (CLI og desktop-app)

Der er ingen Copilot-sessioner på udviklingsmaskinen (`~/.copilot` indeholder
kun `pkg/` og `installed-plugins/`). Formatet nedenfor bygger på offentlige
noter om Copilot CLI 1.0.54–1.0.80 og er dækket af tests mod konstruerede
fixtures. Adapteren er skrevet defensivt: ukendte eller manglende felter giver
fallback, aldrig fejl.

### Filer

| Sti | Indhold |
| --- | --- |
| `~/.copilot/session-state/<uuid>/workspace.yaml` | Metadata: `id`, `cwd`, `git_root`, `repository`, `branch`, `name`, `summary`, evt. `created_at`/`updated_at`. |
| `~/.copilot/session-state/<uuid>/events.jsonl` | Hændelseslog, én JSON pr. linje: `{"type","data","id","parentId","timestamp"}`. |
| `~/.copilot/session-state/<uuid>.jsonl` | Ældre flad form (før CLI 1.0.11), samme hændelsesformat. |
| `~/.copilot/session-store.db` | SQLite (WAL), afledt søgeindeks. Tabellen `sessions(id, cwd, repository, host_type, branch, summary, ...)`. |
| `~/.copilot/session-state/<uuid>/inuse.<pid>.lock` | Sessionen er i brug lige nu. |

Relevante hændelser i `events.jsonl`:

- `session.start`: `data.sessionId`, `data.startTime`, `data.context.cwd`.
- `user.message`: `data.content`, brugerens tekst.
- `session.task_complete`: `data.summary`.
- Alle: `timestamp` (ISO 8601).

### Felter i p-orden

| p-orden-felt | Kilde, i prioriteret rækkefølge |
| --- | --- |
| id | mappenavnet / filnavnet `<uuid>`. |
| titel | `workspace.yaml` `name` → `summary` → `session-store.db` `sessions.summary` → første `user.message` (forkortet) → "New session". |
| projektsti | `workspace.yaml` `cwd` → `git_root` → `session.start` `data.context.cwd` → `sessions.cwd`. |
| sidst aktiv | seneste `timestamp` i halen af `events.jsonl`; ellers største ændringstid på `events.jsonl`/`workspace.yaml`. |
| arkiveret | Ingen kendt arkiveringsmarkør. Feltet `archived`/`is_archived` i `workspace.yaml` respekteres, hvis det findes. |
| slettet | Sessionsmappen er fjernet. Rækker i `session-store.db` uden mappe vises ikke. |

Ligesom for rene CLI-sessioner hos Claude regnes en Copilot-session som åben,
indtil den har været inaktiv i over 30 dage.

`COPILOT_HOME` respekteres, hvis variablen er sat; ellers bruges `~/.copilot`.

## Skrivning af kasse-tags (valgfrit)

Slået fra som standard. Når det er slået til, omdøber p-orden en session, som
værktøjet selv gør det:

- **Claude Code**: en linje `{"type":"custom-title","customTitle":"…","sessionId":"…"}`
  tilføjes sidst i transskriptionen (altid på en ny linje, i ét skriv), og
  `custom-title.json` skrives med `"by":"user"` og et `at`-tidsstempel, præcis
  som når titlen ændres med `/rename` i en terminal. For desktop-chats sættes
  desuden `title` i `local_<uuid>.json` (alle andre felter og deres rækkefølge
  bevares).
- **Copilot**: nøglen `name:` i `workspace.yaml` erstattes eller tilføjes.

### Claude desktop-appen, mens den kører

Afprøvet på denne maskine (december 2026, Claude 19.9903):

- Appens egen omdøbning skriver de samme tre steder.
- Appen holder titlen i hukommelsen. Ændres `local_<uuid>.json` udefra, mens
  appen kører, skriver den sin egen titel tilbage inden for få sekunder.
- Appens kode (`app.asar`) har en funktion, der overtager titler sat uden for
  appen ("terminal titles"): den læser `custom-title.json` med `by:"user"`,
  kræver at `at` er nyere end appens egen titelændring, og at transskriptionens
  sidste `custom-title` er den samme titel. Den kaldes, når sidebaren henter
  terminalsessioner, før værktøjskald, ved opstart og når motoren melder en
  titel. Den er slået til og fra af en server-styret feature gate
  (`1985233154`), som er slået fra på denne installation, så titlen blev ikke
  overtaget i testen.
- Claude Code-motoren inde i appen tog derimod den nye titel til sig med det
  samme (den skrev selv `[EXT] …` ind i transskriptionen).

Derfor skriver p-orden transskription og `custom-title.json` med det samme,
så titlen slår igennem live, hvis og når Anthropic slår funktionen til.
`local_<uuid>.json` skrives først, når appen er lukket. Den kørende app kendes
på, at den holder `<appens datamappe>/lockfile` åben uden deling (Windows)
eller har `SingletonLock` (macOS, Linux). Copilot-sessioner med
`inuse.<pid>.lock` venter på samme måde. p-orden ændrer ikke appens
feature gates.

p-orden fjerner kun et foranstillet `[TAG] `, hvis det selv har skrevet
tagget, eller tagget tilhører en kasse. Det husker pr. session, hvilket tag
det skrev (`source_titles` i `board.sqlite3`), så tags kan skiftes og fjernes
igen, også efter en genstart. Den samme titel skrives højst hvert 15. sekund,
så et værktøj, der skriver sin gamle titel tilbage, ikke giver en løkke.

## Kilder til Copilot-formatet

- neilberkman/ccrider, pakken `copilotsessions`: https://pkg.go.dev/github.com/neilberkman/ccrider/pkg/copilotsessions
- Agent Sessions, "Where GitHub Copilot CLI Stores Sessions": https://jazzyalex.github.io/agent-sessions/guides/copilot-cli-local-history.html
- RockNoggin, events.jsonl-skemaer: https://gist.github.com/RockNoggin/8cc87f640ce5e3d284298a6db21f7523
- dfberry, session storage decision guide: https://dfberry.github.io/2026-04-16-session-storage-decision-guide
- Copilot CLI internal analysis: https://copilot-cli.genisisiq.com/04-sessions-persistence-remote/session-persistence-replay-and-indexing/
