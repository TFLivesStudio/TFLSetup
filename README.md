# TFLSetup

Nuevo instalador y actualizador nativo para **TFL Client**, construido con **Rust**, **Velopack** y una interfaz gráfica en **GPUI**.

Esta primera versión se enfoca en una base limpia, mínima y funcional que reemplaza el esquema anterior dependiente de Tauri.

## Estructura del proyecto

```text
TFLSetup/
├── Cargo.toml
└── src/
    ├── main.rs      # Hooks de VelopackApp, parseo CLI y arranque de la app
    ├── config.rs    # Constantes de TFL Client, canales y rutas por defecto por SO
    ├── cli.rs       # Flags de línea de comandos (--source, --channel, --check, etc.)
    ├── updater.rs   # Wrapper sobre Velopack (UpdateManager, GithubSource, HttpSource, FileSource)
    └── ui.rs        # Interfaz gráfica en GPUI (estado, progreso real, selector de canal)
```

## Requisitos de compilación

- **Rust** estable (edición 2024).
- **Linux** (dependencias de GPUI / Wayland / X11):
  - `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libxcb1-dev`, `libfontconfig-dev`, `libfreetype-dev`, `libssl-dev`, `pkg-config`.
- **macOS**: Xcode Command Line Tools.
- **Windows**: Visual Studio Build Tools (MSVC).

## Compilar y ejecutar

```bash
# Compilar
cargo build --release

# Ejecutar interfaz GPUI
cargo run

# Ejecutar pruebas unitarias
cargo test
```

## Opciones de línea de comandos

```text
tfl-setup [OPCIONES]

--source <URL|PATH>   Fuente de releases (GitHub, HTTP o carpeta local).
                      Por defecto: https://github.com/TFLivesStudio/TFLClient
--channel <NOMBRE>    Canal de actualizaciones (stable, beta, nightly).
--dir <RUTA>          Directorio de instalación / descarga.
--prerelease          Incluir pre-releases cuando la fuente es GitHub.
--allow-downgrade     Permitir bajar de versión al cambiar de canal.
--check               Modo CLI: solo comprueba si hay actualizaciones.
--update, --silent    Modo CLI: descarga y aplica la actualización.
-v, --version         Muestra la versión de TFL Setup.
-h, --help            Muestra la ayuda.
```

## Cómo funciona con Velopack

1. **Al iniciar**, `main.rs` ejecuta `velopack::VelopackApp::build().run()` para atender los hooks de ciclo de vida de Velopack cuando la app está empaquetada con `vpk`.
2. **Detección automática de modo**:
   - **Modo Actualizar**: si Velopack detecta una instalación previa (`UpdateManager::new_boxed`), comprueba actualizaciones, descarga deltas/paquete completo con progreso real (`0–100%`) y aplica con `apply_updates_and_restart()`.
   - **Modo Instalar**: si todavía no hay una instalación Velopack local, consulta directamente el `UpdateSource` configurado (`GithubSource`, `HttpSource` o `FileSource`) para mostrar y descargar la última versión `Full` disponible.

### Probar localmente con un feed de Velopack

Puedes apuntar `TFLSetup` a una carpeta local generada con `vpk pack`:

```bash
cargo run -- --source /ruta/a/Releases --channel stable
```

## Empaquetar releases de TFL Client con `vpk`

Instala la herramienta oficial de Velopack (`vpk`):

```bash
dotnet tool install -g vpk
```

Ejemplos por plataforma (ajustando ruta de binarios y versión):

```bash
# Windows
vpk pack --packId TFLClient --packVersion 1.0.0 --packDir ./dist --mainExe TFLClient.exe --channel stable

# Linux
vpk [linux] pack --packId TFLClient --packVersion 1.0.0 --packDir ./dist --mainExe TFLClient --channel stable

# macOS
vpk [osx] pack --packId TFLClient --packVersion 1.0.0 --packDir ./dist --mainExe TFLClient --channel stable
```

`vpk` genera los paquetes `.nupkg` (full y delta) y el índice `releases.<canal>.json` que `TFLSetup` consume directamente.
