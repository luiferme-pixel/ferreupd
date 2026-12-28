# ferreupd — port a Rust de WuMgr

**Español** · [English](README.en.md)

Port a Rust de [WuMgr](https://github.com/DavidXanatos/wumgr) (GPL-3.0, DavidXanatos), el gestor de
Windows Update basado en la API COM del Agente de Windows Update (`WUApiLib`).

> **English:** ferreupd is a Windows Update manager for Windows 10/11 written in Rust, a port of
> [WuMgr](https://github.com/DavidXanatos/wumgr). One native Win32 executable with no runtime
> dependencies: search, download, install, uninstall and hide updates, read the update history,
> diagnose `CBS.log`, blacklist KBs, manual and offline (`wsusscn2.cab`) modes, Windows Update policies,
> tray icon, light/dark theme and a command-line interface. The interface is available in Spanish and
> English (*Opciones → Idioma / Language*). Licensed under GPL-3.0.

> [!WARNING]
> ferreupd cambia la configuración de Windows Update de este equipo: políticas del registro, el
> servicio `wuauserv`, los permisos de los servicios `UsoSvc` y `WaaSMedicSvc`, una tarea programada y la
> instalación o desinstalación de actualizaciones. Úsalo sabiendo lo que hace cada opción (en
> *Opciones* cada una tiene su explicación) y, mejor, con un punto de restauración reciente. Se
> distribuye **sin ninguna garantía** (ver [LICENSE](LICENSE)).

## Capturas

| Tema claro | Tema oscuro |
|---|---|
| ![Actualizaciones instaladas, tema claro](docs/screenshots/instaladas-claro.png) | ![Actualizaciones instaladas, tema oscuro](docs/screenshots/instaladas-oscuro.png) |
| ![Opciones con la explicación de cada una, tema claro](docs/screenshots/opciones-claro.png) | ![Opciones, tema oscuro](docs/screenshots/opciones-oscuro.png) |

| Historial | Diagnóstico de CBS.log | In English |
|---|---|---|
| ![Historial de Windows Update](docs/screenshots/historial.png) | ![Diagnóstico de CBS.log](docs/screenshots/diagnostico-cbs.png) | ![Installed updates, English interface](docs/screenshots/installed-english.png) |

Estado: **v0.5.0 — todas las capacidades del original en un solo exe** (compilado y probado en
Windows 11 26H2, build 26300.10253). La versión se ve en el título de la ventana, en la cabecera, en
`Acerca de`, en la bandeja, en `ferreupd --version` y en las propiedades del exe; sale solo de
`Cargo.toml` (`build.rs` la pone en el VERSIONINFO y en el manifest).

Hasta la 0.4.0 se llamaba **wumgr-rs**. Al arrancar por primera vez, ferreupd mueve
`%APPDATA%\wumgr-rs` y `%LOCALAPPDATA%\wumgr-rs` a `...\ferreupd` (configuración, lista negra,
descargas) y pasa `Arrancar con Windows` al nombre y exe nuevos. La tarea de `Ejecutarse siempre como
administrador` de la versión anterior ya no cuenta como activa (apunta al exe antiguo y no se usa): vuelve a
activar la opción para crear la nueva; al activarla o desactivarla se borra la antigua.

## Uso

### Interfaz gráfica

Doble clic en `ferreupd.exe` (sin argumentos). Ventana nativa con:

- **Barra lateral**: `Pendientes`, `Instaladas`, `Ocultas` (con contador), `Historial`,
  `Diagnóstico CBS`, `Lista negra`, `Opciones` y `Herramientas`. Abajo, tarjeta con el modo de
  permisos (administrador o estándar).
- **Cabecera**: logo de ferreupd, versión/edición/build de Windows y aviso de *reinicio pendiente*
  si lo hay, sobre una franja con los dos azules del logo.
- **Actualizaciones**: `Buscar ahora` (F5), `Descargar`, `Instalar`, `Desinstalar`, `Ocultar`/`Mostrar`,
  `Enlaces` (copia título, KB y URLs de descarga al portapapeles), `Seleccionar todo`, filtro por
  título/KB/categoría (Ctrl+F), filtro por tipo (Seguridad y críticas, Controladores, .NET Framework,
  Defender y definiciones; por la clasificación de WUA, sin depender del idioma) y tabla con casillas:
  Actualización · Categoría · KB · Fecha · Tamaño máx. · Estado (Pendiente / Beta / Descargada /
  Instalada / Oculta / En lista negra). Ordenación por cualquier columna (con flecha en la cabecera),
  agrupación por categoría opcional y botón `Cancelar` para búsquedas y descargas en curso.
  Los anchos de columna se recuerdan entre sesiones (`ColsUpdates`/`ColsHistory` en `config.ini`).
  Si el servicio Windows Update está deshabilitado, `Buscar` pregunta antes de habilitarlo (inicio
  manual); las búsquedas automáticas no lo tocan y lo reintentan al cabo de una hora.
  Las acciones se aplican a las casillas marcadas (o a las filas resaltadas si no hay ninguna marcada).
  Si una descarga, instalación o desinstalación falla (o sale "con errores"), el informe se abre en una
  ventana con los detalles técnicos plegables (sistema, modo, resultado y explicación de cada código,
  final del registro de actividad), `Copiar diagnóstico` (no cierra la ventana) y `Reintentar`, que
  repite solo las actualizaciones que fallaron, en el mismo modo (WUA o manual).
  Si Windows Update deja de responder a mitad de una búsqueda u operación (también al ocultar o mostrar;
  errores RPC, servicio parado o caído), se reinicia `wuauserv` (solo con permisos de administrador; si
  hay servicios dependientes activos no se fuerza; espera a que acabe un arranque o parada pendiente, 30 s
  por paso; si se ha pulsado `Cancelar`, no se reinicia nada),
  se vuelve a crear la sesión COM y se repite una vez: la búsqueda directamente; tras una descarga,
  instalación o desinstalación se vuelve a buscar para que `Reintentar` funcione. Sin permisos de
  administrador solo se vuelve a conectar. Cada paso queda en el registro de actividad. Una búsqueda que
  termina «con errores» (algún origen falló) muestra la lista y lo apunta en el registro; si una búsqueda
  fallida deja a ferreupd sin la lista anterior (por ejemplo, al cambiar de catálogo offline), la lista se
  vacía en vez de ofrecer actualizaciones que ya no se pueden usar.
- **Historial**: últimas 500 operaciones de Windows Update (resultado en verde/rojo, con HRESULT),
  ordenable por columna y con F5 para recargar.
- **Diagnóstico CBS**: `Analizar CBS.log` (por defecto últimos 16 MB; `Registro completo` lee todo)
  y muestra componentes no encontrados, manifiestos corruptos, veredicto y pistas.
- **Lista negra**: añadir/quitar KB en `%APPDATA%\ferreupd\config.ini`; esas KB salen marcadas como
  *En lista negra* y se omiten al descargar/instalar.
- **Opciones** (equivalente a la pestaña Options + Auto Update de WuMgr). Al pasar el ratón por
  cualquier opción, el recuadro *¿Qué hace esta opción?* la explica en palabras sencillas, pensado para
  quien no conoce Windows Update.
  - *Idioma / Language*: `Automático` (el de Windows; si no hay traducción a ese idioma, inglés) o uno
    de los idiomas disponibles (hoy `Español` y `English`). Se guarda en `config.ini` (`Language`) y
    ferreupd se reinicia para aplicarlo. `-lang <código>` lo fuerza solo para esa ejecución, sin cambiar
    la preferencia guardada (también en la línea de órdenes: `ferreupd -lang en info`). Cada idioma es un
    fichero `lang/<código>.po` que se incrusta al compilar: para añadir uno, mira
    [`lang/README.md`](lang/README.md).
  - *Tema*: `Automático (como Windows)` (sigue el modo claro u oscuro de Windows, también si se cambia
    con ferreupd abierto), `Claro` u `Oscuro`. Se aplica al momento y se guarda en `config.ini`
    (`Theme` = `auto`, `light` o `dark`). En oscuro también salen oscuros la barra de título, las
    listas y los desplegables; los avisos de Windows (`MessageBox`), la ventana de error y la barra
    de progreso siguen en claro.
  - *Modo offline* con `wsusscn2.cab` (descarga desde Microsoft con barra de progreso y cancelación,
    reanudable: si se corta la red se reintenta siguiendo desde donde iba (hasta tres veces seguidas sin
    avanzar y 20 en total; un trozo solo se aprovecha si el servidor da el mismo ETag o fecha), y si se cancela
    o se cierra el programa, la siguiente descarga sigue desde el `.part` con `Range`/`If-Range`;
    la búsqueda offline usa `AddScanPackageService`), `Incluir actualizaciones reemplazadas`,
    `Modo manual` (descarga/instalación con `wusa`/`msiexec`/DISM, sin WUA; sin elevar descarga en
    `%LOCALAPPDATA%\ferreupd\Updates`, y para instalar la instancia elevada descarga de nuevo en
    `%ProgramData%\ferreupd\Updates`, que solo pueden cambiar SYSTEM y Administradores; solo se instalan los
    ficheros de las URL de esa actualización, con el SHA-1 de su nombre comprobado al descargar y al
    instalar y con firma Authenticode de Microsoft verificada sobre el fichero bloqueado hasta que termina el
    instalador; los `.zip` se descomprimen con `tar.exe` de Windows 10 1803 o posterior: un zip no lleva
    firma, así que lo que trae se acepta por el hash de su nombre, que viene de Windows Update o del WSUS
    que haya configurado el administrador),
    `Incluir controladores`, `Actualizaciones de Microsoft Update` (registro real del servicio),
    `Actualizaciones de Store`, `Ocultar página de configuración de Windows Update`,
    `Arrancar con Windows` (HKCU\Run `ferreupd -tray`), `Ejecutarse siempre como administrador`
    (tarea programada con privilegios máximos para saltar el UAC; por seguridad solo se puede activar con el exe
    en Archivos de programa (o dentro de Windows), en una carpeta que solo pueden cambiar los administradores y
    sin pasar por enlaces ni uniones; la tarea guarda la ruta real del exe y recibe las opciones de arranque
    como `-NoUAC $(Arg0)`), `Agrupar actualizaciones por categoría`.
  - *Actualización automática*: `Automática`, `Deshabilitar`, `Solo notificar`, `Solo descargar`,
    `Instalación programada` (día y hora) y `Desactivar facilitadores de actualización (UsoSvc/WaaSMedicSvc)`
    (inicio deshabilitado + ACE que deniega el acceso a SYSTEM, el primero de la DACL de sus claves de servicio);
    `Bloquear acceso a servidores de Windows Update` (políticas `DoNotConnectToWindowsUpdateInternetLocations`,
    `WUServer` y `UseWUServer`; si ya hay un servidor WSUS configurado, no se bloquea, para no perderlo).
  - Si las Opciones no caben en la ventana (pantallas pequeñas o escalado alto), se desplazan con la rueda
    del ratón (también sobre un desplegable cerrado, sin cambiar su valor) y con Tab, que lleva a la vista
    el siguiente control.
  - `Origen en línea`: cualquiera de los servicios registrados en WUA (Windows Update, Microsoft Update, Store...).
    La búsqueda usa `ServerSelection = ssOthers` + `ServiceID` del servicio elegido (`ssManagedServer` si es WSUS).
    Un origen guardado que ya no está registrado se sigue mostrando (y la búsqueda dice que no existe).
- **Herramientas**: inicio/parada del servicio `wuauserv` (con estado y permisos), herramientas de la
  carpeta `Tools\` junto al exe (`Tools\<carpeta>\<carpeta>.ini`, formato `.ini` de WuMgr: `[Root]` con
  `Name`/`Exec`/`Silent` o `Entries=N` + `[EntryN]`; como administrador solo se ejecutan si su carpeta solo
  la pueden cambiar los administradores), registro de actividad y diálogo "Acerca de".
- **Bandeja**: icono con menú (Mostrar, Buscar ahora, Salir); cerrar con la X oculta a la bandeja si
  el autoarranque o `-tray` están activos (el icono se recupera si Explorer se reinicia). `Salir` no corta
  una operación en curso. Si una búsqueda automática falla no abre ventanas: se reintenta al cabo de una hora.
  Instancia única (segundo arranque trae al frente la ventana).

Las acciones que modifican el sistema necesitan administrador: si la ventana no está elevada, pide
confirmación y **relanza el proceso con UAC** (`--elevated <accion> <KB...>`) ejecutando la orden
automáticamente en la instancia elevada.

### Argumentos compatibles con WuMgr

```text
-tray                 Arranca minimizado en la bandeja
-update               Busca actualizaciones al arrancar (siempre se hace una búsqueda inicial)
-offline [download|no_download]   Activa el modo offline; con valor, fija también «Descargar wsusscn2.cab»
-online <servicio>    Usa el servicio indicado como origen (Windows Update, Microsoft Update, ...)
-manual               Activa el modo manual
-provisioned          Modo aprovisionamiento: las Opciones quedan desactivadas y no se aplica ningún ajuste
                      (como WuMgr, que desactiva sus pestañas de opciones); la navegación sigue activa
-onclose <cmd>        Ejecuta <cmd> al cerrar (se ignora con -NoUAC)
-NoUAC                No relanza con UAC ni ejecuta -onclose
-silent               Igual que -tray (no existe en WuMgr; se mantiene por compatibilidad)
```

### CLI

Con argumentos, el mismo exe funciona como CLI (se engancha a la consola o hereda la redirección):

```text
ferreupd search [--installed] [--offline] [--filter TEXTO]   lista actualizaciones (IsInstalled=0/1)
ferreupd history [-c N]                                      historial (fecha local, operacion, resultado, hr)
ferreupd errors 0x800f081f                                   explica un codigo (379 codigos WU_E_* + pistas CBS)
ferreupd info                                               version/edicion/reinicio pendiente

ferreupd download --kb KB | --all [--force]                 descarga sin instalar        (admin)
ferreupd install  --kb KB | --all [--force] --yes           descarga (si falta) e instala (admin)
ferreupd uninstall --kb KB --yes                            desinstala instalada         (admin)
ferreupd hide   --kb KB   |   ferreupd unhide --kb KB       oculta / vuelve a mostrar    (admin)

ferreupd blacklist list | add KB | remove KB                lista negra en %APPDATA%\ferreupd\config.ini
ferreupd diag [--log RUTA] [--tail-mb N]                    analiza CBS.log y explica el fallo
```

Notas de uso:

- Descargar, instalar, desinstalar y ocultar necesitan consola **elevada**; sin admin WUA responde
  `0x80240044` y el programa lo explica con su pista.
- `install` sin `--yes` solo muestra el plan (no toca nada); `uninstall` sin `--yes` no hace nada.
- `uninstall` de una KB que no está instalada termina con código 1.
- El exe es de subsistema gráfico: en una consola interactiva (cmd, PowerShell) el prompt vuelve antes
  de que termine la orden y la salida aparece después. Para esperar el final y su código de salida:
  `start /wait ferreupd search` en cmd, o `ferreupd search | Out-String` en PowerShell.
- `-lang es|en|auto` (o `-lang=en`, `/lang en`) elige el idioma solo para esa ejecución (`auto`: el de
  Windows); un idioma que no existe se avisa (en la consola o, en la ventana, en el registro de actividad)
  y se usa el de siempre.
- La ayuda (`--help`, `help <orden>`) sale en el idioma elegido; los mensajes de error de `clap` y los
  nombres de los valores (`<COMMAND>`, `[OPTIONS]`) siguen en inglés.
- Las KB en la lista negra se omiten en `download`/`install` (salvo `--force`) y salen marcadas
  `| EN BLACKLIST` en `search`.
- `diag` lee el registro entero por defecto (`--tail-mb 0`); con `--tail-mb 8` solo la cola (también
  si el fichero está en UTF-16). Cuenta
  componentes no encontrados, marcas `CorruptManifest`, fallos de resolucion, `ERROR_SXS_ASSEMBLY_NOT_FOUND`,
  reparacion automatica y paquetes marcados para quitar, y termina con veredicto + pasos.

## Compilar

Requiere Rust (`stable`) y, con el target `x86_64-pc-windows-gnu`, un MinGW que aporte `dlltool.exe`,
`windres.exe` y `gcc` (el crate `windows` y los recursos lo necesitan). `build.rs` localiza `windres`
en `WINDRES`, el PATH o el paquete WinGet de WinLibs; si no lo encuentra o falla, la compilación se para
(con `FERREUPD_SIN_RECURSOS=1` se compila sin icono ni manifest, solo para pruebas):

```powershell
winget install --id BrechtSanders.WinLibs.POSIX.UCRT --exact
rustup toolchain install stable-x86_64-pc-windows-gnu
rustup override set stable-x86_64-pc-windows-gnu   # solo en esta carpeta
.\build.ps1                 # anade cargo + MinGW al PATH y hace `cargo build --release --locked`
```

El exe queda en `target\release\ferreupd.exe`. `build.ps1` cambia las rutas de tu equipo que el compilador
guarda en el exe (`C:\Users\<nombre>\...`) por nombres neutros (se añaden a los `RUSTFLAGS` que ya
tengas), y el perfil release de `Cargo.toml` quita los símbolos (`strip = true`), donde las import libs que
genera `dlltool` dejan esa ruta: usa `.\build.ps1` para el exe que vayas a publicar. Hace falta el target GNU: con el de MSVC (el que rustup instala por defecto en Windows) el
manifest no se puede incrustar, y `build.rs` para la compilación con una explicación.

Calidad: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` (con los lints de
`[workspace.lints]` en `Cargo.toml`: `clippy::pedantic` y algunos de `nursery`, cada excepción con su motivo) y
`cargo test --workspace` (102 tests: 99 del programa y 3 de las macros; 4 más ignorados, ver abajo) en verde. Uno de los 99 crea y borra una clave temporal en
`HKCU\Software` para comprobar que la DACL de los facilitadores queda como estaba.
`python tools/i18n.py check` comprueba que las traducciones están completas (también la ayuda de la línea de
órdenes). `cargo test -- --ignored` ejecuta además 4 tests que tocan el sistema de verdad:
`busqueda_real_por_origen` (una búsqueda real por cada origen registrado, solo lectura, tarda ~1 min),
`installer_busy_responde` (pregunta al Windows Update real si está instalando), `ventana_de_error_interactiva`
(abre la ventana de error de prueba y espera a que se pulse `Reintentar`) y `reanuda_descarga_real` (descarga
un fichero pequeño, lo corta a la mitad y comprueba que sigue desde ahí).

## Estructura

| Archivo | Que hace |
|---|---|
| `src/wu.rs` | COM: sesion -> searcher (buscar/historial), downloader, installer (instalar/desinstalar), callbacks `#[implement]` de busqueda/descarga/instalacion, `SetIsHidden`; `UpdateKey` para operar por KB/titulo sin conservar COM; modos online/offline |
| `src/agent.rs` | Hilo COM persistente con la sesion WUA y los objetos `IUpdate` de la ultima busqueda; recibe ordenes por canal, envia progreso/resultados a la GUI por `PostMessageW` (descargar, instalar, desinstalar, ocultar, modo manual, descarga de `wsusscn2.cab`) |
| `src/manual.rs` | Modo manual: descarga HTTP de cada actualizacion y instalacion/desinstalacion con `wusa`, `msiexec` o `DISM` (incluye argumentos especiales para .NET/Office) |
| `src/net.rs` | Descarga HTTP/HTTPS con WinHTTP (redirecciones sin bajar de https a http, progreso, cancelacion; escribe en `.part` y solo renombra si llega entera; reintenta y reanuda con `Range`/`If-Range` y `.part.meta`) y nombres de carpeta seguros |
| `src/trust.rs` | Rutas absolutas de herramientas de System32 y verificacion Authenticode (raiz de Microsoft) sobre un handle que bloquea el fichero mientras se instala |
| `src/tweaks.rs` | Politicas de Windows Update (Auto Update, controladores, Store, pagina de Configuracion, bloqueo de servidores), facilitadores (DACL de las claves de servicio), autoarranque (HKCU\Run), tarea programada SkipUAC (se crea con `schtasks.exe` desde un XML en la carpeta protegida y se lanza con la API COM del Programador de tareas), control del servicio `wuauserv` (SCM) |
| `src/errors.rs` + `src/errors_table.rs` | 379 codigos `WU_E_*` generados desde `wumgr/UpdateErrors.cs` con `tools/gen_errors.py` + pistas accionables (CBS, permisos, HTTP) |
| `src/info.rs` | Registro: `ProductName`, `DisplayVersion`, `CurrentBuild.UBR`, `EditionID`, claves de reinicio pendiente |
| `src/config.rs` | `config.ini` (`[blacklist]` normalizada y `[options]` con las preferencias de WuMgr) |
| `src/diag.rs` | Lectura en streaming de `CBS.log`, extraccion de sintomas y veredicto |
| `src/gui/mod.rs` | Interfaz gráfica Win32: estado de la ventana (`App`), controles, utilidades de dibujo y ventana de error |
| `src/gui/window.rs` | Arranque de la GUI (instancia única, elevación UAC), bucle de mensajes y procedimiento de ventana |
| `src/gui/{lists,paint,events,nav,results,options,tray,actions}.rs` | Métodos de `App` por áreas: listas (ListView con orden y agrupación), disposición y pintado (custom draw), eventos, navegación, resultados del agente, opciones, bandeja y acciones |
| `src/main.rs` | Arranque (GUI sin argumentos o con flags estilo WuMgr, `--elevated`, CLI con argumentos) |
| `src/theme.rs` | Tema claro/oscuro: paletas (azules del logo), controles de Windows en oscuro y casillas pintadas a mano |
| `src/i18n.rs` | Idioma activo, idiomas disponibles (`lang/*.po`), modo automático por el idioma de Windows y traducción de la ayuda de clap |
| `i18n-macros/` | Macros `t!`/`tf!`: leen `lang/*.po` al compilar y dejan un literal por idioma (con `tf!`, una traducción con llaves mal escritas o con otros marcadores `{...}` que el original no compila, y el error dice qué `.po`) |
| `lang/*.po`, `tools/i18n.py` | Traducciones y herramienta para comprobarlas, actualizarlas o empezar un idioma nuevo (ver `lang/README.md`) |
| `assets/ferreupd.manifest` | Manifest: Common Controls 6, PerMonitorV2, asInvoker |
| `assets/ferreupd.rc`, `assets/ferreupd.ico` | Icono (logo, de 16 a 256 px) + VERSIONINFO (compilado con `windres`); `assets/logo.png` es el logo a 256 px |
| `build.rs` | Recursos: compila `ferreupd-res.o` y un `default-manifest.o` propio en `OUT_DIR` (+ `-B`) |

## Notas tecnicas

- El crate `windows` 0.101 trae `Win32::System::UpdateAgent` (interfaces WUA + constantes `WU_E_*`),
  con `windows-core 0.101` para los callbacks COM (`#[implement]` + `IUnknownImpl`).
- Los CLSIDs se exportan como constantes (`UpdateSession`, `UpdateCollection`, `UpdateDownloader`,
  `UpdateInstaller`): no hay que declararlos a mano.
- Las operaciones se identifican con `SetClientApplicationID("ferreupd")`: en el historial apareceran
  con ese nombre, distinto de `MoUpdateOrchestrator` (Windows Update) o `Update Manager for Windows` (WuMgr original).
- La GUI usa solo Win32 nativo (controles comunes v6, ListView, GDI) sin dependencias extra, con colores
  propios (tema claro u oscuro, `src/theme.rs`), y respeta el escalado por monitor (PerMonitorV2 + `WM_DPICHANGED`).
- La GUI no conserva objetos COM: habla con el hilo `agent`, que mantiene la sesion WUA y los `IUpdate`
  de la ultima busqueda (evita re-buscar en cada operacion).
- El exe de release es de subsistema GUI (`#![windows_subsystem = "windows"]`): doble clic = ventana,
  sin consola. Con argumentos engancha/hereda la consola del padre para el CLI.
- MinGW-W64 autoenlaza `default-manifest.o` por su spec de gcc; `build.rs` compila el suyo en
  `OUT_DIR` y pasa `-B<OUT_DIR>` para que el manifest propio (CC6 + PerMonitorV2) prevalezca.
- `MaxDownloadSize` de una LCU reporta decenas de GB (p. ej. 92.832 MB para KB5143579): es lo que
  devuelve WUA en esta maquina, no un bug del port (por eso la columna se llama «Tamaño máx.»).
- `config.ini` y datos de trabajo: `%APPDATA%\ferreupd\config.ini` y `%LOCALAPPDATA%\ferreupd`
  (`Updates`, `wsusscn2.cab`, `panic.log` si la interfaz se cierra por un error interno). Lo que instala el
  modo manual se descarga en `%ProgramData%\ferreupd\Updates` (se puede borrar como administrador).
- Limitacion conocida: si un usuario estandar eleva con las credenciales de *otra* cuenta de administrador,
  la instancia elevada usa el perfil de esa cuenta (su `config.ini` y su lista negra; las descargas del modo
  manual van a `%ProgramData%\ferreupd\Updates`, común a todas las cuentas).
- Las actualizaciones se identifican por `UpdateID` (dos drivers con el mismo titulo, o dos paquetes con la misma
  KB, son actualizaciones distintas); la instancia elevada recibe `id=<UpdateID>`.

## Tabla de códigos de error

`src/errors_table.rs` no se edita a mano: se genera desde `wumgr/UpdateErrors.cs` del repositorio de WuMgr.

```powershell
git clone https://github.com/DavidXanatos/wumgr ..\wumgr
python tools/gen_errors.py ..\wumgr\wumgr\UpdateErrors.cs
```

El script conserva el orden del original y formatea el resultado con `rustfmt`.

## Créditos y licencia

- [WuMgr](https://github.com/DavidXanatos/wumgr), de DavidXanatos: el programa original del que este es un
  port. Sus funciones, sus opciones, sus argumentos y la tabla de códigos de error salen de él.
- [WinSlim Update](https://github.com/Christianlg97/WinSlim-Update), otro derivado de WuMgr: inspiró varias
  funciones de la 0.5.0, como el filtro por tipo o la ventana de error con `Copiar diagnóstico`/`Reintentar`
  (programadas de nuevo aquí, sin copiar su código).

ferreupd se distribuye bajo la GNU General Public License v3.0, igual que WuMgr: ver [LICENSE](LICENSE).
