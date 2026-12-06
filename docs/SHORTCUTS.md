# Controls and query language

The interactive window is live: `aether-shell` with no flags opens it. These
inputs work through the binary, the library API and the window.

## Window keys

| Key | Result |
|---|---|
| `Alt+Space` | Toggle the panel (configurable: `hotkey = "Ctrl+Shift+K"` under `[general]`) |
| `Esc` | First press clears the query, second press dismisses |
| `Enter` | Run the selection, copy an inline answer, or confirm a destructive command (two presses) |
| `↑` / `↓`, `PgUp` / `PgDn` | Move the selection |
| `←` / `→`, `Home` / `End` | Move the caret |
| `Ctrl+←` / `Ctrl+→` | Move by word |
| `Backspace`, `Ctrl+Backspace`, `Delete` | Delete a character, a word, forward |
| Click elsewhere | Focus loss dismisses the panel |

The panel is click-through while hidden and excluded from screen capture, so it
never appears in its own backdrop or in screen shares.

## Live: launcher input

| Input | Result |
|---|---|
| `report` | Ranked files and apps, typo-tolerant |
| `reprot` | Same result (edit distance ≤ 2) |
| `2 + 3 * 4` | `14`, with a Copy action |
| `= sqrt(144)` | `12` — `=` forces arithmetic |
| `15% of 240` | `36` |
| `10 km to mi` | `6.2137119224 mi` |
| `100 c to f` | `212 f` |
| `2 gb in mb` | `2048 mb` |
| `> lock` | Lock screen command |
| `shutdown` | Shut down; destructive commands require confirmation |
| `settings` | Open Settings |
| an exact alias (`shots`) | Opens the alias target |
| an existing path | Opens that file or folder |

Keyboard behaviour: see "Window keys" above.

## Live: binary flags

```text
--snapshot <file.png>   render the glass surface
--material <id>         one of the 12 material ids (see below)
--width / --height      snapshot size
--index <dir>           add a folder to the index (repeatable)
--query <text>          run one launcher query
--activate              open the first result through the desktop host
--data <dir>            portable profile
```

Material ids: `crystal_clear`, `liquid_glass`, `frosted_glass`, `dark_obsidian`,
`graphite`, `aurora`, `pearl_white`, `midnight_blue`, `titanium`,
`transparent_minimal`, `cyber_glass`, `custom`.

## File operations

`AETHER` exposes copy, move, rename and delete through `aether-files`; conflicts
resolve per policy (`Fail`, `Overwrite`, `Skip`, `Rename`), operations report bytes
and can be cancelled mid-file, and `undo_last` reverses the most recent copy, move
or rename. Delete is permanent and deliberately not undoable — the UI confirms it.
