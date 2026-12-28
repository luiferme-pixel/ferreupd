# ferreupd translations

[Español](README.md) · **English**

Each language is a `<code>.po` file in this folder. At build time its strings are
embedded in `ferreupd.exe`: the program needs no separate file, and the
**Options → Idioma / Language** drop-down shows every language found here.

- `es.po`: Spanish, the base language. The Spanish texts are in the code
  (`t!("...")`, `tf!("...")`); this file only holds the language's details.
- `en.po`: English. It is the fallback language: a string not translated in another language is
  shown in English.

## Adding a language

1. Create the file with all the strings to be translated (ISO 639-1 code, name of the
   language in that language and Windows LCID; optionally, the decimal separator, which
   is a comma if not given):

   ```
   python tools/i18n.py new fr "Français" 0x040C
   ```

   An LCID with `0x` is hexadecimal; digits only (`1036`), decimal.

2. Fill in each `msgstr ""` in `lang/fr.po`. The `#. en:` line above it is the English
   version, as a hint. Anything left empty will be shown in English, so you can
   translate little by little.
   - Keep the placeholders in braces (`{n}`, `{}`, `{e}`, `{code:#010X}`...): they are
     the data the program puts in the string. Named ones (`{n}`) can
     move, but not change name. Unnamed `{}` are filled in order: if
     your language needs them the other way round, number them (the first `{}` in the original is `{0}`, the
     second `{1}`...). For example, `"{} de {}"` can become `"{1} … {0}"`; moving them
     without numbering them would change which value goes in each slot.
   - A string marked `#, fuzzy` (needs review) is shown in English until the mark is
     removed. Comments starting with `# ` are yours: `update` keeps them.
   - Keep the `\n` line breaks at the beginning and end.
3. Check and build:

   ```
   python tools/i18n.py check
   cargo build --release
   ```

   A translation with malformed braces, or with `{...}` placeholders different from those in the
   original (one missing, extra or renamed), makes the build fail and
   points to the string and the file. `python tools/i18n.py check` also reports it
   («con marcadores distintos», "with different placeholders").

You can also choose the language at startup without changing the saved preference:
`ferreupd -lang fr` (in the interface and on the command line).

## When the program's texts change

A new string in the code (`t!("...")`) does not compile until it has a translation in
`en.po`: the error says which one is missing. `python tools/i18n.py update` adds the new strings
to every `.po` (empty, to be translated) and marks those no longer used as `#. SIN USO` (unused);
`python tools/i18n.py check` says what is missing in each language.

## Header fields

| Field | What it is for |
|---|---|
| `X-Language-Name` | Name in the language drop-down (in that language). |
| `X-Windows-LCID` | Language in which update titles are requested from Windows Update; in *Automatic* mode, the language whose primary language matches that of Windows is chosen (English if none matches). |
| `X-Decimal-Separator` | Decimal separator for sizes (`1,5 GB` or `1.5 GB`). Files from earlier versions had `X-Thousands-Separator` (it was not used for thousands): if the decimal one is missing, whichever is not the thousands separator is used. |

A Spanish text that must be translated differently depending on where it appears carries a context:
`t!("Mostrar", ctx = "unhide")` in the code and `msgctxt "unhide"` in the `.po`.
