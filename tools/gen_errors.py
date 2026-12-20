"""Genera src/errors_table.rs desde wumgr/UpdateErrors.cs de WuMgr.

WuMgr (https://github.com/DavidXanatos/wumgr, GPL-3.0) trae en UpdateErrors.cs la
descripcion en ingles de cada codigo WU_E_*. Este script la convierte en la funcion
`lookup` de Rust y la formatea con rustfmt.

Uso (desde la raiz del repositorio):
    git clone https://github.com/DavidXanatos/wumgr ../wumgr
    python tools/gen_errors.py ../wumgr/wumgr/UpdateErrors.cs

Sin argumento busca referencia/wumgr-upstream/wumgr/UpdateErrors.cs.
"""

import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "src" / "errors_table.rs"
DEFAULT_SRC = ROOT / "referencia" / "wumgr-upstream" / "wumgr" / "UpdateErrors.cs"

# case 0x80240001: return "Texto";
CASE = re.compile(r'^\s*case\s+0x([0-9A-Fa-f]{1,8})\s*:\s*return\s+"((?:[^"\\]|\\.)*)"\s*;\s*$')
HEADER = (
    "// Generado automaticamente desde wumgr/UpdateErrors.cs (WuMgr, GPL-3.0, DavidXanatos)\n"
    "// NO editar a mano: regenerar con tools/gen_errors.py\n"
)


def parse(text: str) -> list[tuple[int, str]]:
    entries: dict[int, str] = {}
    for n, line in enumerate(text.splitlines(), 1):
        if "case" not in line:
            continue
        m = CASE.match(line)
        if not m:
            sys.exit(f"linea {n} no reconocida: {line.strip()}")
        code = int(m.group(1), 16)
        if code in entries:
            sys.exit(f"linea {n}: codigo repetido 0x{code:08X}")
        # Las secuencias de escape de C# que aparecen (\" y \\) valen igual en Rust.
        entries[code] = m.group(2)
    if not entries:
        sys.exit("no se encontro ningun 'case 0x...: return \"...\";'")
    # Mismo orden que en UpdateErrors.cs (agrupado por familia de codigos).
    return list(entries.items())


def render(entries: list[tuple[int, str]]) -> str:
    arms = "".join(f'        0x{code:08X} => "{msg}",\n' for code, msg in entries)
    return (
        HEADER
        + "\npub fn lookup(id: u32) -> Option<&'static str> {\n"
        + "    Some(match id {\n"
        + arms
        + "        _ => return None,\n"
        + "    })\n"
        + "}\n"
    )


def main() -> None:
    src = Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT_SRC
    if not src.is_file():
        sys.exit(f"no existe {src}: pasa la ruta de UpdateErrors.cs (ver la ayuda del script)")
    entries = parse(src.read_text(encoding="utf-8-sig"))
    OUT.write_text(render(entries), encoding="utf-8", newline="\n")
    rustfmt = shutil.which("rustfmt")
    if rustfmt:
        subprocess.run([rustfmt, "--edition", "2024", str(OUT)], check=True)
    else:
        print("aviso: rustfmt no esta en el PATH; ejecuta `cargo fmt`")
    print(f"{OUT.relative_to(ROOT)}: {len(entries)} codigos")


if __name__ == "__main__":
    main()
