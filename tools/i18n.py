#!/usr/bin/env python3
"""Mantenimiento de las traducciones de ferreupd (lang/*.po).

Los textos están en español en el código (t!("...") y tf!("...", args)). Cada
lang/<código>.po trae la traducción de esos textos a un idioma; lang/es.po es el
idioma base y solo tiene la cabecera.

Órdenes (desde la carpeta del proyecto):

  python tools/i18n.py check
      Frases del código sin traducir en cada idioma, frases del .po que ya no se usan
      y traducciones cuyos marcadores {...} no coinciden con el original.
      Sale con código 1 si al inglés le falta algo o hay marcadores distintos.

  python tools/i18n.py update
      Añade a cada .po las frases nuevas del código (con msgstr vacío) y actualiza las
      referencias "#: fichero:línea". Las frases que ya no se usan se conservan al
      final marcadas "#. SIN USO" para que se puedan borrar a mano.

  python tools/i18n.py new <código> "<Nombre>" <LCID> [separador decimal]
      Crea lang/<código>.po con todas las frases y msgstr vacío (con la traducción
      inglesa como pista). Ejemplo: python tools/i18n.py new fr "Français" 0x040C ","
      (sin separador, la coma).

Una frase con msgstr vacío se muestra en inglés (y si tampoco, en español), así que
un idioma se puede ir traduciendo poco a poco. Después de tocar un .po hay que volver
a compilar (cargo build --release).

Solo usa la biblioteca estándar de Python 3.
"""
import os
import re
import sys
from collections import OrderedDict

# Con la consola en cp1252 (o una tubería), un carácter que no quepa no debe abortar.
for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(errors='backslashreplace')
    except (AttributeError, ValueError):
        pass

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, 'src')
LANG = os.path.join(ROOT, 'lang')
BASE = 'es'

# ---------------------------------------------------------------- código Rust


def _skip_string(code, i):
    if code[i] == 'r':
        j = i + 1
        while code[j] == '#':
            j += 1
        end = '"' + '#' * (j - i - 1)
        return code.index(end, j + 1) + len(end)
    j = i + 1
    while code[j] != '"':
        j += 2 if code[j] == '\\' else 1
    return j + 1


def _is_raw(code, i):
    return (code[i] == 'r' and i + 1 < len(code) and code[i + 1] in '"#'
            and (i == 0 or not (code[i - 1].isalnum() or code[i - 1] == '_')))


def _split_args(code, start):
    depth, args, a0, i = 0, [], start, start
    while True:
        c = code[i]
        if c == '"' or _is_raw(code, i):
            i = _skip_string(code, i)
            continue
        if c == "'":
            m = re.match(r"'(\\.|\\u\{[0-9a-fA-F]+\}|[^\\'])'", code[i:])
            i += m.end() if m else 1
            continue
        if code.startswith('//', i):
            i = code.index('\n', i)
            continue
        if code.startswith('/*', i):
            i = code.index('*/', i) + 2
            continue
        if c in '([{':
            depth += 1
        elif c in ')]}':
            if depth == 0:
                args.append(code[a0:i])
                return args
            depth -= 1
        elif c == ',' and depth == 0:
            args.append(code[a0:i])
            a0 = i + 1
        i += 1


def _unescape_rust(lit):
    lit = lit.strip()
    if lit.startswith('r'):
        return re.match(r'r(#*)"(.*)"\1$', lit, re.S).group(2)
    s, out, i = lit[1:-1], [], 0
    simple = {'n': '\n', 't': '\t', 'r': '\r', '0': '\0', '\\': '\\', '"': '"', "'": "'"}
    while i < len(s):
        c = s[i]
        if c != '\\':
            out.append(c)
            i += 1
            continue
        n = s[i + 1]
        if n in simple:
            out.append(simple[n])
            i += 2
        elif n == 'u':
            m = re.match(r'u\{([0-9a-fA-F_]+)\}', s[i + 1:])
            out.append(chr(int(m.group(1).replace('_', ''), 16)))
            i += 1 + m.end()
        elif n == 'x':
            out.append(chr(int(s[i + 2:i + 4], 16)))
            i += 4
        elif n == '\n':
            i += 2
            while i < len(s) and s[i] in ' \t\r\n':
                i += 1
        else:
            raise ValueError('escape no admitido: \\' + n)
    return ''.join(out)


CALL = re.compile(r'\b(tf|t)!\s*\(')
LIT = re.compile(r'^(r#*)?"', re.S)
CTX = re.compile(r'^\s*ctx\s*=\s*(".*")\s*$', re.S)


def _in_line_comment(prefix):
    """True si en `prefix` (principio de una línea) empieza un comentario `//` fuera de
    una cadena: `"http://..."` no es un comentario."""
    i, in_str = 0, False
    while i < len(prefix):
        c = prefix[i]
        if in_str:
            if c == '\\':
                i += 2
                continue
            if c == '"':
                in_str = False
        elif c == '"':
            in_str = True
        elif prefix.startswith('//', i):
            return True
        i += 1
    return False


def _rust_files():
    """Todos los .rs de src/, también en subcarpetas (ruta relativa con /)."""
    out = []
    for d, _, files in os.walk(SRC):
        for f in files:
            if f.endswith('.rs'):
                p = os.path.join(d, f)
                out.append((os.path.relpath(p, SRC).replace(os.sep, '/'), p))
    return sorted(out)


def source_keys():
    """(ctx, español) -> ['fichero:línea', ...] en orden de aparición."""
    keys = OrderedDict()
    for name, path in _rust_files():
        code = open(path, encoding='utf-8').read()
        # Los tests no cuentan (usan textos de ejemplo).
        cut = code.find('\n#[cfg(test)]')
        if cut >= 0:
            code = code[:cut]
        for m in CALL.finditer(code):
            line_start = code.rfind('\n', 0, m.start()) + 1
            if _in_line_comment(code[line_start:m.start()]):
                continue
            args = _split_args(code, m.end())
            if not args or not LIT.match(args[0].strip()):
                continue
            ctx = ''
            if len(args) > 1:
                cm = CTX.match(args[1])
                if cm:
                    ctx = _unescape_rust(cm.group(1))
            ref = 'src/%s:%d' % (name, code.count('\n', 0, m.start()) + 1)
            keys.setdefault((ctx, _unescape_rust(args[0])), []).append(ref)
    return keys

# ---------------------------------------------------------------------- .po


def _po_unescape(s):
    return re.sub(r'\\(.)', lambda m: {'n': '\n', 't': '\t', 'r': '\r'}.get(m.group(1), m.group(1)), s)


def _po_escape(s):
    return (s.replace('\\', '\\\\').replace('"', '\\"').replace('\n', '\\n')
             .replace('\t', '\\t').replace('\r', '\\r'))


def read_po(path):
    """Devuelve (cabecera, OrderedDict (ctx, msgid) -> {'str', 'notes'}). Los comentarios
    que quedan al final del fichero, detrás de la última frase, van en `.trailing`."""
    entries = OrderedDict()
    header = ''
    cur = {'notes': []}
    field = None

    def flush():
        nonlocal cur, header
        if 'id' in cur:
            if cur['id'] == '' and not cur.get('ctx'):
                header = cur.get('str', '')
            else:
                key = (cur.get('ctx', ''), cur['id'])
                if key in entries:
                    raise SystemExit('%s: la frase %r está dos veces (borra una)'
                                     % (path, key[1][:70]))
                entries[key] = {'str': cur.get('str', ''), 'notes': cur['notes']}
        cur = {'notes': []}

    # utf-8-sig: un .po guardado con BOM se lee igual.
    for raw in open(path, encoding='utf-8-sig').read().splitlines():
        line = raw.strip()
        if not line:
            continue
        if line.startswith('#'):
            if 'id' in cur and 'str' in cur:
                flush()
            # Se conservan los comentarios del traductor (`# `), las marcas (`#, fuzzy`)
            # y el texto anterior (`#|`); las referencias `#:` se rehacen al escribir.
            if not line.startswith('#:'):
                cur['notes'].append(line)
            continue
        m = re.match(r'^(msgctxt|msgid|msgstr)\s+"(.*)"$', line)
        if m:
            kw, val = m.group(1), _po_unescape(m.group(2))
            if kw in ('msgctxt', 'msgid') and 'str' in cur:
                flush()
            field = {'msgctxt': 'ctx', 'msgid': 'id', 'msgstr': 'str'}[kw]
            cur[field] = val
            continue
        m = re.match(r'^"(.*)"$', line)
        if m and field:
            cur[field] += _po_unescape(m.group(1))
            continue
        raise SystemExit('%s: línea no válida: %s' % (path, raw))
    trailing = [] if 'id' in cur else cur['notes']
    flush()
    entries.trailing = trailing
    return header, entries


def _block(key, s):
    if '\n' in s[:-1]:
        parts = s.split('\n')
        lines = [p + '\n' for p in parts[:-1]] + ([parts[-1]] if parts[-1] else [])
        return key + ' ""\n' + ''.join('"%s"\n' % _po_escape(x) for x in lines)
    return '%s "%s"\n' % (key, _po_escape(s))


def write_po(path, header, items, prologue='', trailing=()):
    """items: lista de (ctx, msgid, msgstr, notas, refs); trailing: comentarios del final.
    Se escribe en un temporal y se renombra: un corte a mitad no deja el .po a medias."""
    out = [prologue, 'msgid ""\nmsgstr ""\n']
    for h in header.splitlines():
        out.append('"%s\\n"\n' % _po_escape(h))
    out.append('\n')
    for ctx, mid, mstr, notes, refs in items:
        # Orden habitual: comentarios, referencias, marcas (`#,`) y texto anterior (`#|`).
        late = [n for n in notes if n.startswith('#,') or n.startswith('#|')]
        out.extend(n + '\n' for n in notes if n not in late)
        out.extend('#: %s\n' % r for r in refs[:3])
        out.extend(n + '\n' for n in late)
        if ctx:
            out.append(_block('msgctxt', ctx))
        out.append(_block('msgid', mid))
        out.append(_block('msgstr', mstr))
        out.append('\n')
    out.extend(n + '\n' for n in trailing)
    tmp = path + '.tmp'
    with open(tmp, 'w', encoding='utf-8', newline='\n') as f:
        f.write(''.join(out))
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def _prologue(path):
    lines = []
    for raw in open(path, encoding='utf-8-sig').read().splitlines():
        if raw.startswith('msgid'):
            break
        lines.append(raw + '\n')
    return ''.join(lines)


def po_files():
    return sorted(os.path.join(LANG, f) for f in os.listdir(LANG)
                  if f.endswith('.po') and f != BASE + '.po')


PLACEHOLDER = re.compile(r'(?<!\{)\{(?!\{)[^{}]*\}')


def placeholders(s):
    """Marcadores de una frase. Los `{}` sin nombre se numeran en orden (`{0}`, `{1}`...)
    como hace format!: así una traducción puede cambiarlos de orden con `{1} … {0}`."""
    out, n = [], 0
    for p in PLACEHOLDER.findall(s.replace('{{', '').replace('}}', '')):
        name, sep, fmt = p[1:-1].partition(':')
        if name == '':
            name = str(n)
            n += 1
        out.append('{%s%s%s}' % (name, sep, fmt))
    return sorted(out)


def is_fuzzy(notes):
    return any(n.startswith('#,') and 'fuzzy' in [f.strip() for f in n[2:].split(',')]
               for n in notes)


def is_clap(notes):
    return any(n.strip() == '#. clap' for n in notes)

# -------------------------------------------------------------------- órdenes


def cmd_check():
    src = source_keys()
    # Las frases de la ayuda de la línea de órdenes (clap) no están en el código como
    # t!(): las que hay que traducir son las de en.po marcadas «#. clap».
    _, en = read_po(os.path.join(LANG, 'en.po'))
    clap = [k for k, e in en.items() if k not in src and is_clap(e['notes'])]
    bad = False
    for path in po_files():
        code = os.path.splitext(os.path.basename(path))[0]
        _, po = read_po(path)
        # Una traducción «fuzzy» (por revisar) no cuenta: el programa la muestra en inglés.
        missing = [k for k in list(src) + clap
                   if not po.get(k, {}).get('str') or is_fuzzy(po[k]['notes'])]
        unused = [k for k, e in po.items() if k not in src and not is_clap(e['notes'])]
        wrong = [(k, e['str']) for k, e in po.items()
                 if e['str'] and placeholders(k[1]) != placeholders(e['str'])]
        print('%s: %d frases, %d sin traducir, %d sin uso, %d con marcadores distintos'
              % (code, len(po), len(missing), len(unused), len(wrong)))
        for k in missing[:20]:
            print('   sin traducir: %r%s' % (k[1][:70], ' [%s]' % k[0] if k[0] else ''))
        if len(missing) > 20:
            print('   ... y %d más' % (len(missing) - 20))
        for k in unused[:20]:
            print('   sin uso: %r' % k[1][:70])
        for k, t in wrong:
            print('   marcadores: %r -> %r' % (k[1][:60], t[:60]))
        if wrong or (code == 'en' and missing):
            bad = True
    return 1 if bad else 0


def cmd_update():
    src = source_keys()
    for path in po_files():
        header, po = read_po(path)
        items = []
        for k, refs in src.items():
            e = po.get(k, {'str': '', 'notes': []})
            notes = [n for n in e['notes'] if n.strip() != '#. SIN USO']
            items.append((k[0], k[1], e['str'], notes, refs))
        added = sum(1 for k in src if k not in po)
        rest = [(k, e) for k, e in po.items() if k not in src]
        for k, e in rest:
            notes = list(e['notes'])
            if not is_clap(notes) and '#. SIN USO' not in [n.strip() for n in notes]:
                notes.append('#. SIN USO')
            items.append((k[0], k[1], e['str'], notes, []))
        write_po(path, header, items, _prologue(path), getattr(po, 'trailing', ()))
        print('%s: %d nuevas, %d sin uso' % (os.path.basename(path), added,
                                             sum(1 for k, e in rest if not is_clap(e['notes']))))
    return 0


def cmd_new(code, name, lcid, decimal=','):
    if not re.fullmatch(r'[a-z]{2,3}(-[A-Za-z0-9]+)?', code):
        raise SystemExit('código de idioma no válido: %s (ejemplo: fr)' % code)
    # Como lo lee el programa: 0x040C en hexadecimal; solo cifras (1036), en decimal.
    try:
        int(lcid, 16) if lcid.lower().startswith('0x') or not lcid.isdigit() else int(lcid)
    except ValueError:
        raise SystemExit('LCID no válido: %s (ejemplo: 0x040C)' % lcid)
    path = os.path.join(LANG, code + '.po')
    if os.path.exists(path):
        raise SystemExit('ya existe %s' % path)
    _, en = read_po(os.path.join(LANG, 'en.po'))
    src = source_keys()
    items = []
    for k, refs in src.items():
        hint = en.get(k, {}).get('str', '')
        notes = ['#. en: ' + _po_escape(hint)] if hint else []
        items.append((k[0], k[1], '', notes, refs))
    for k, e in en.items():
        if k not in src and is_clap(e['notes']):
            items.append((k[0], k[1], '', ['#. clap', '#. en: ' + _po_escape(e['str'])], []))
    header = '\n'.join([
        'Content-Type: text/plain; charset=UTF-8',
        'Language: ' + code,
        'X-Language-Name: ' + name,
        'X-Windows-LCID: ' + lcid,
        "X-Decimal-Separator: '%s'" % decimal,
    ])
    prologue = ('# %s: traducción de ferreupd.\n#\n# Rellena cada msgstr (la línea "#. en:" es '
                'la versión inglesa, como pista).\n# Las frases vacías se muestran en inglés. '
                'Mira lang/README.md.\n' % name)
    write_po(path, header, items, prologue)
    print('creado %s con %d frases por traducir' % (path, len(items)))
    return 0


def main(argv):
    if len(argv) >= 1 and argv[0] == 'check':
        return cmd_check()
    if len(argv) >= 1 and argv[0] == 'update':
        return cmd_update()
    if len(argv) in (4, 5) and argv[0] == 'new':
        return cmd_new(*argv[1:])
    print(__doc__)
    return 2


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
