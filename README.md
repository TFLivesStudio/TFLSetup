# TFLSetup

Instalador y actualizador nativo reutilizable para aplicaciones de **TFLives Studio** (empezando por **TFL Client**), construido con **Rust**, **Velopack (`1.2.161`)** y una interfaz gráfica en **GPUI (`0.3.0`)**.

## Estructura del proyecto

```text
TFLSetup/
├── Cargo.toml
└── src/
    ├── main.rs      # Hooks de VelopackApp, parseo CLI y arranque de la app
    ├── config.rs    # ProductProfile multi-app, canales por SO y detección automática de pre-releases
    ├── cli.rs       # Flags CLI (--app-id, --app-name, --main-exe, --source, --channel, etc.)
    ├── updater.rs   # Motor Velopack + extracción segura de .nupkg y lanzador nativo en modo Install
    └── ui.rs        # Interfaz gráfica en GPUI (estado, progreso real, selector de canal y lanzamiento)
```

## Convención multi-app y nombres de binario

Por defecto, `TFLSetup` apunta a **TFL Client** (`--packId TFLClient` y binario GPUI `tflclient-gpui.exe` en Windows / `tflclient-gpui` en Linux y macOS), pero el mismo ejecutable sirve para **cualquier aplicación de TFLives Studio** pasando `--app-id`, `--app-name`, `--main-exe` y `--source`.

## Convención de canales por sistema operativo

Para que un único GitHub Release pueda servir Windows, Linux y macOS sin pisar `releases.stable.json`, los canales usan prefijo de SO:

- **Windows:** `win-stable`, `win-beta`, `win-nightly`
- **Linux:** `linux-stable`, `linux-beta`, `linux-nightly`
- **macOS:** `osx-stable`, `osx-beta`, `osx-nightly`

Al pasar un canal base (`--channel stable`, `--channel beta`, etc.), `TFLSetup` añade automáticamente el prefijo del sistema operativo actual. Si ya incluye prefijo (p. ej. `--channel win-beta`), lo respeta tal cual.

Además, los canales **`beta`**, **`nightly`**, **`alpha`**, **`rc`**, **`canary`** y **`preview`** activan automáticamente `prerelease = true` en `GithubSource` (y `--prerelease` permite forzarlo en `stable`).

## Compilar y probar

```bash
cargo build --release
cargo run
cargo test
```

En Linux se requieren las librerías de desarrollo de GPUI (`libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libxcb1-dev`, `libfontconfig-dev`, `libfreetype-dev`, `libssl-dev`, `pkg-config`).

## Opciones de línea de comandos

```text
tfl-setup [OPCIONES]

--app-id <ID>         Identificador Velopack (--packId). Por defecto: TFLClient
--app-name <NOMBRE>   Nombre visible de la app. Por defecto: TFL Client
--main-exe <BIN>      Ejecutable principal (--mainExe).
                      Por defecto: tflclient-gpui.exe (Windows) / tflclient-gpui (Linux/macOS)
--source <URL|PATH>   Fuente de releases (GitHub, HTTP o carpeta local).
                      Por defecto: https://github.com/TFLivesStudio/TFLClient
--channel <NOMBRE>    Canal base o con prefijo de SO (stable, win-beta, linux-nightly, etc.).
--dir <RUTA>          Directorio de instalación / descarga.
--prerelease          Forzar incluir pre-releases en GitHub (automático en beta/nightly).
--allow-downgrade     Permitir bajar de versión al cambiar de canal.
--check               Modo CLI: solo comprueba si hay actualizaciones.
--update, --silent    Modo CLI: descarga e instala / aplica la actualización.
-v, --version         Muestra la versión de TFL Setup.
-h, --help            Muestra esta ayuda.
```

### Ejemplo reutilizando TFLSetup con otra app

```bash
tfl-setup \
  --app-id TFLEditor \
  --app-name "TFL Editor" \
  --main-exe tfl-editor \
  --source https://github.com/TFLivesStudio/TFLEditor \
  --channel beta
```

## Cómo funciona la instalación inicial y la actualización

1. **Al iniciar**, `main.rs` ejecuta `velopack::VelopackApp::build().run()` para gestionar los hooks de Velopack.
2. **Modo Actualizar** (instalación Velopack detectada por `UpdateManager::new_boxed`):
   - Comprueba el feed `releases.<canal>.json`, descarga deltas/paquete completo con progreso `0–100%` y aplica con `apply_updates_and_restart()`.
3. **Modo Instalar** (primera instalación limpia):
   - Si la fuente es un directorio local que ya contiene un instalador nativo (`*Setup.exe`, `*.AppImage`, `*.pkg`/`*.dmg`), lo instala/inicia directamente.
   - Si no, descarga el paquete `Full` (`.nupkg`) del feed Velopack, lo extrae de forma segura en `<install_dir>/current/` (aplanando `lib/app/` y validando contra *zip-slip*), marca permisos ejecutables en Unix y habilita el botón **Abrir `<App>`** en la interfaz.

## Empaquetar releases de TFL Client con `vpk`

```bash
dotnet tool install -g vpk

# Windows
vpk pack --packId TFLClient --packVersion 1.0.0 --packDir ./dist --mainExe tflclient-gpui.exe --channel win-stable

# Linux
vpk [linux] pack --packId TFLClient --packVersion 1.0.0 --packDir ./dist --mainExe tflclient-gpui --channel linux-stable

# macOS
vpk [osx] pack --packId TFLClient --packVersion 1.0.0 --packDir ./dist --mainExe tflclient-gpui --channel osx-stable
```

En `TFLClient`, añade `velopack::VelopackApp::build().run();` al inicio de `native/src/main.rs` para completar la integración.
