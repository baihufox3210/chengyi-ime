# Plugins

The bundled symbol plugins open a picker beside the typing cursor. While Chengyi is active in Fcitx 5, press
<kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>E</kbd> for emoji or
<kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>K</kbd> for kaomoji. Type English keywords
to narrow the list, or use the paging controls to browse.
Click a symbol to insert it into the current field. Press <kbd>Esc</kbd> to close the picker.

The [Classic UI patch](../dist/fcitx5/symbol-grid-5.1.25.patch) adds an
six-column grid to Fcitx 5.1.25, with up to 24 entries per page and wheel
navigation. The grid distributes 576 logical pixels among the six columns
according to their contents, before theme margins. Previews stay on one line
and long entries scale to fit their column. Single-symbol previews display
larger than multi-character faces. A divider separates the search row from
the grid. Selection inserts the full entry.
Arrow keys move between cells, and Page Up and
Page Down change pages.

The Arch package builds this patched `classicui` automatically and enables the
grid by default: it installs the patched `libclassicui.so` into the private
addon directory `/usr/lib/chengyi-ime/fcitx5` and ships
`/usr/lib/environment.d/50-chengyi-ime.conf`, which points `FCITX_ADDON_DIRS`
at that directory (ahead of the stock one) and sets `CHENGYI_SYMBOL_GRID=1`.
The stock `fcitx5` package is left untouched. Log out and back in once so the
session picks up the environment file. The bundled Classic UI is built from the
Fcitx source pinned in the [PKGBUILD](../dist/arch/PKGBUILD) (`_fcitxver`) but
links only against the stable public Fcitx 5 libraries, so it keeps working on
newer 5.x releases. While it is loaded it replaces the stock Classic UI, so bump
`_fcitxver` and refresh the patch to pick up upstream Classic UI fixes.

To wire it up by hand instead, apply the patch to the matching Fcitx source,
build the `classicui` target, and expose the resulting `libclassicui.so`
through `FCITX_ADDON_DIRS`. Set `CHENGYI_SYMBOL_GRID=1` in the Fcitx process
when using that patched UI.

The emoji picker includes all 3,972 RGI entries in [Unicode Emoji 18.0](https://www.unicode.org/Public/18.0.0/emoji/emoji-test.txt),
including standalone components. The kaomoji picker includes 530 entries.

Plugins let you extend the input method with your **own data** — extra words,
phrases, symbols and text macros — without rebuilding anything and without
changing the daemon. A plugin is pure data: it never runs code, so the daemon
keeps its process hardening and the "nothing leaves your computer" guarantee.

## Where plugins live

Open **Plugins** in the Chengyi manager to see the plugins loaded by the daemon
and open your plugin directory.

On Linux, put each plugin in its own folder under
`$XDG_DATA_HOME/chengyi-ime/plugins/` (default `~/.local/share/chengyi-ime/plugins/`).
The folder contains its `plugin.conf` manifest and data files. The daemon then
scans `chengyi-ime/plugins/` under each entry of `XDG_DATA_DIRS`. The defaults
are `/usr/local/share` and `/usr/share`. When folder names match, the first
folder takes precedence.

Adding or editing a plugin takes effect the next time a text field gets focus —
the daemon notices the change on disk and reloads, no restart needed. If it does
not seem to pick up, restarting the daemon always reloads:

```sh
systemctl --user restart chengyi-ime-daemon
```

## The manifest

`plugin.conf` uses the same `key = value` format as `config`, with `#` for
comments. All keys are optional. List at least one data file to add content.

```
name        = 顏文字          # Defaults to the folder name
description = Common kaomoji
enabled     = true            # Set false to disable the plugin
dictionary  = words.tsv
phrases     = phrases.txt
symbols     = symbols.tsv
macros      = macros.tsv
palette.e   = emoji.tsv       # Ctrl+Alt+E
palette.k   = kaomoji.tsv     # Ctrl+Alt+K
```

Picker files have one symbol per line. Optional tab-separated fields contain
English names or categories matched by the picker search. Any plugin can add
`palette.<letter>` to open a list with Ctrl+Alt and that letter. Plugins using
the same shortcut contribute to the same list, in plugin load order.

Use paths relative to the plugin directory, such as `data/words.tsv`. Files
must resolve within that directory. The daemon logs and skips invalid entries
and files. On Linux you can read those messages with
`journalctl --user -u chengyi-ime-daemon`.

## Data files

### `dictionary` — your own words

Tab-separated `word<TAB>zhuyin<TAB>frequency`, the same column order as the main
`lexicon.tsv`. The frequency is optional and defaults to `1`; a higher number
makes the word win more often. Zhuyin syllables are space-separated and must
match the word character for character.

```
你好	ㄋㄧˇ ㄏㄠˇ	500
喵	ㄇㄠ
```

Plugin words use the same ranking as personal words and are available when
input history is disabled.

### `phrases` — phrase prediction

Use one sentence per line. After typing at least two matching characters in
Chinese composition, you may see a gray continuation. Press <kbd>Tab</kbd> to
accept it. One occurrence of a phrase is enough. This works with both input
history and the language model disabled.

```
麻煩您協助處理這件事
謝謝你的幫忙
```

### `symbols` and `macros` — triggers that expand

Both use `trigger<TAB>output`. Type the case-sensitive trigger as the entire
composition, then press <kbd>↓</kbd> with the cursor at the end. Select the
first candidate to replace the trigger.

Start the trigger with an ASCII letter, digit, or a punctuation key that
starts Zhuyin composition in the Dachen layout (`,`, `.`, `;`, `/`, `-`).
The remaining keys can include printable ASCII characters and interior
spaces. Keep triggers short enough to fit in the composition buffer. Output
can contain up to 64 KiB of UTF-8 text on one line, with control characters
excluded. Leading and trailing whitespace is trimmed from both fields.

```
# symbols.tsv
tm	™
->	→

# macros.tsv
;mail	me@example.com
shrug	¯\_(ツ)_/¯
```

If two triggers collide, the first one loaded wins. Within a plugin,
`symbols` loads before `macros`.

## A complete example

```
~/.local/share/chengyi-ime/plugins/
└── my-stuff/
    ├── plugin.conf
    ├── words.tsv
    └── macros.tsv
```

```
# plugin.conf
name   = My stuff
dictionary = words.tsv
macros     = macros.tsv
```

```
# words.tsv
澄意	ㄔㄥˊ ㄧˋ	900

# macros.tsv
;ymd	2026-12-18
omw	on my way
```

Focus any text field and the words, and the `;ymd` / `omw` macros, are available
everywhere.
