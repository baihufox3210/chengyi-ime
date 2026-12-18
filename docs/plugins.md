# Plugins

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
```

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
