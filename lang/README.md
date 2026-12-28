# Traducciones de ferreupd

**Español** · [English](README.en.md)

Cada idioma es un fichero `<código>.po` de esta carpeta. Al compilar, sus frases se
incrustan en `ferreupd.exe`: el programa no necesita ningún fichero aparte, y el
desplegable **Opciones → Idioma / Language** muestra todos los idiomas que haya aquí.

- `es.po`: español, el idioma base. Los textos en español están en el código
  (`t!("...")`, `tf!("...")`); este fichero solo lleva los datos del idioma.
- `en.po`: inglés. Es el idioma de respaldo: una frase sin traducir en otro idioma se
  muestra en inglés.

## Añadir un idioma

1. Crea el fichero con todas las frases por traducir (código ISO 639-1, nombre del
   idioma en ese idioma y LCID de Windows; opcionalmente, el separador decimal, que
   si no se da es la coma):

   ```
   python tools/i18n.py new fr "Français" 0x040C
   ```

   El LCID con `0x` va en hexadecimal; solo con cifras (`1036`), en decimal.

2. Rellena cada `msgstr ""` de `lang/fr.po`. La línea `#. en:` de encima es la versión
   inglesa, como pista. Lo que quede vacío se verá en inglés, así que se puede
   traducir poco a poco.
   - Respeta los marcadores entre llaves (`{n}`, `{}`, `{e}`, `{code:#010X}`...): son
     los datos que el programa pone en la frase. Los que tienen nombre (`{n}`) pueden
     cambiar de sitio, pero no de nombre. Los `{}` sin nombre se rellenan en orden: si
     en tu idioma van al revés, numéralos (el primer `{}` del original es `{0}`, el
     segundo `{1}`...). Por ejemplo, `"{} de {}"` puede quedar `"{1} … {0}"`; moverlos
     sin numerarlos cambiaría qué dato va en cada hueco.
   - Una frase marcada `#, fuzzy` (por revisar) se muestra en inglés hasta que se quite
     la marca. Los comentarios que empiezan por `# ` son tuyos: `update` los conserva.
   - Respeta los saltos de línea `\n` del principio y del final.
3. Comprueba y compila:

   ```
   python tools/i18n.py check
   cargo build --release
   ```

   Una traducción con llaves mal escritas, o con marcadores `{...}` distintos de los del
   original (uno que falte, sobre o cambie de nombre), hace que la compilación falle y
   señala la frase y el fichero. `python tools/i18n.py check` también lo avisa
   («con marcadores distintos»).

El idioma también se puede elegir al arrancar sin cambiar la preferencia guardada:
`ferreupd -lang fr` (en la interfaz y en la línea de órdenes).

## Cuando cambian los textos del programa

Una frase nueva en el código (`t!("...")`) no compila hasta que tenga traducción en
`en.po`: el error dice cuál falta. `python tools/i18n.py update` añade las frases nuevas
a todos los `.po` (vacías, para traducir) y marca `#. SIN USO` las que ya no se usan;
`python tools/i18n.py check` dice qué falta en cada idioma.

## Datos de la cabecera

| Campo | Para qué sirve |
|---|---|
| `X-Language-Name` | Nombre en el desplegable de idioma (en ese idioma). |
| `X-Windows-LCID` | Idioma en que se piden a Windows Update los títulos de las actualizaciones; con el modo *Automático*, se elige el idioma cuyo idioma principal coincida con el de Windows (si ninguno coincide, inglés). |
| `X-Decimal-Separator` | Separador decimal de los tamaños (`1,5 GB` o `1.5 GB`). Los ficheros de versiones anteriores traían `X-Thousands-Separator` (no se usaba para los miles): sin el decimal, se toma el que no sea el de miles. |

Un mismo texto en español que deba traducirse distinto según el sitio lleva contexto:
`t!("Mostrar", ctx = "unhide")` en el código y `msgctxt "unhide"` en el `.po`.
