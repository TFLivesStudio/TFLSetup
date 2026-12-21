use std::path::PathBuf;

use crate::config::{
    AppConfig, DEFAULT_APP_ID, DEFAULT_APP_NAME, DEFAULT_SOURCE, default_install_dir,
    default_main_exe, resolve_channel,
};

/// Acción solicitada desde la línea de comandos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    /// Abre la interfaz gráfica GPUI (comportamiento por defecto).
    Gui,
    /// Comprueba actualizaciones sin abrir ventana y devuelve código de salida.
    CheckOnly,
    /// Comprueba, descarga e instala/aplica la actualización desde CLI.
    UpdateHeadless,
    /// Muestra la ayuda y termina.
    Help,
    /// Muestra la versión y termina.
    Version,
}

/// Resultado de parsear los argumentos de línea de comandos.
#[derive(Debug, Clone)]
pub struct ParsedArgs {
    pub action: CliAction,
    pub config: AppConfig,
}

/// Parsea `std::env::args()` sin dependencias adicionales.
pub fn parse_args<I>(args: I) -> Result<ParsedArgs, String>
where
    I: IntoIterator<Item = String>,
{
    let mut action = CliAction::Gui;
    let mut config = AppConfig::default();
    let mut explicit_dir = false;

    let mut iter = args.into_iter().skip(1).peekable();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                action = CliAction::Help;
                break;
            }
            "-v" | "--version" => {
                action = CliAction::Version;
                break;
            }
            "--check" => action = CliAction::CheckOnly,
            "--update" | "--silent" => action = CliAction::UpdateHeadless,
            "--prerelease" => config.force_prereleases = true,
            "--allow-downgrade" => config.allow_downgrade = true,
            "--app-id" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "Falta el valor para --app-id <ID>".to_string())?;
                if value.trim().is_empty() {
                    return Err("El --app-id no puede estar vacío.".to_string());
                }
                config.product.app_id = value.trim().to_string();
            }
            "--app-name" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "Falta el valor para --app-name <NOMBRE>".to_string())?;
                if value.trim().is_empty() {
                    return Err("El --app-name no puede estar vacío.".to_string());
                }
                config.product.app_name = value.trim().to_string();
            }
            "--main-exe" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "Falta el valor para --main-exe <EJECUTABLE>".to_string())?;
                if value.trim().is_empty() {
                    return Err("El --main-exe no puede estar vacío.".to_string());
                }
                config.product.main_exe = value.trim().to_string();
            }
            "--source" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "Falta el valor para --source <URL|PATH>".to_string())?;
                config.source = value;
            }
            "--channel" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "Falta el valor para --channel <NOMBRE>".to_string())?;
                if value.trim().is_empty() {
                    return Err("El canal no puede estar vacío.".to_string());
                }
                config.channel = resolve_channel(&value);
            }
            "--dir" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "Falta el valor para --dir <RUTA>".to_string())?;
                config.install_dir = PathBuf::from(value);
                explicit_dir = true;
            }
            unknown => {
                // Velopack puede pasar argumentos internos (p. ej. --veloapp-updated 1.0.0).
                if unknown.starts_with("--veloapp") {
                    if !unknown.contains('=')
                        && iter.peek().is_some_and(|next| !next.starts_with('-'))
                    {
                        iter.next();
                    }
                    continue;
                }
                return Err(format!(
                    "Argumento desconocido: {unknown}. Usa --help para ver las opciones."
                ));
            }
        }
    }

    // Si se cambió --app-id y no se especificó --dir, actualizar el directorio por defecto.
    if !explicit_dir {
        config.install_dir = default_install_dir(&config.product.app_id);
    }

    Ok(ParsedArgs { action, config })
}

pub fn print_help() {
    let default_exe = default_main_exe();
    println!(
        "{DEFAULT_APP_NAME} Setup — Instalador y actualizador reutilizable (Velopack + GPUI)

USO:
    tfl-setup [OPCIONES]

OPCIONES:
    --app-id <ID>         Identificador Velopack (--packId). Por defecto: {DEFAULT_APP_ID}
    --app-name <NOMBRE>   Nombre visible de la app. Por defecto: {DEFAULT_APP_NAME}
    --main-exe <BIN>      Ejecutable principal (--mainExe). Por defecto: {default_exe}
    --source <URL|PATH>   Fuente de releases (GitHub, HTTP o directorio local).
                          Por defecto: {DEFAULT_SOURCE}
    --channel <NOMBRE>    Canal de actualizaciones. Los nombres base (stable, beta,
                          nightly) se resuelven con prefijo de SO (win-, linux-, osx-).
                          También acepta canales explícitos como win-beta o osx-stable.
    --dir <RUTA>          Directorio de instalación / descarga.
    --prerelease          Forzar incluir pre-releases en GitHub (automático en beta/nightly).
    --allow-downgrade     Permitir bajar de versión al cambiar de canal.
    --check               Modo CLI: solo comprueba si hay actualizaciones.
    --update, --silent    Modo CLI: descarga e instala / aplica la actualización.
    -v, --version         Muestra la versión de TFL Setup.
    -h, --help            Muestra esta ayuda."
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::os_channel_prefix;

    #[test]
    fn parses_defaults_to_gui_with_os_channel() {
        let parsed = parse_args(["tfl-setup".to_string()]).unwrap();
        assert_eq!(parsed.action, CliAction::Gui);
        assert_eq!(
            parsed.config.channel,
            format!("{}-stable", os_channel_prefix())
        );
        assert_eq!(parsed.config.product.app_id, DEFAULT_APP_ID);
        assert_eq!(parsed.config.product.main_exe, default_main_exe());
        assert_eq!(parsed.config.source, DEFAULT_SOURCE);
        assert!(!parsed.config.effective_include_prereleases());
    }

    #[test]
    fn parses_custom_multi_app_flags_and_auto_prerelease() {
        let parsed = parse_args(
            [
                "tfl-setup",
                "--check",
                "--app-id",
                "TFLEditor",
                "--app-name",
                "TFL Editor",
                "--main-exe",
                "tfl-editor",
                "--channel",
                "beta",
                "--source",
                "/tmp/releases",
            ]
            .into_iter()
            .map(String::from),
        )
        .unwrap();

        assert_eq!(parsed.action, CliAction::CheckOnly);
        assert_eq!(parsed.config.product.app_id, "TFLEditor");
        assert_eq!(parsed.config.product.app_name, "TFL Editor");
        assert_eq!(parsed.config.product.main_exe, "tfl-editor");
        assert_eq!(
            parsed.config.channel,
            format!("{}-beta", os_channel_prefix())
        );
        assert!(parsed.config.effective_include_prereleases());
        assert!(parsed.config.install_dir.ends_with("TFLEditor"));
    }

    #[test]
    fn preserves_explicit_os_prefixed_channel() {
        let parsed = parse_args(
            ["tfl-setup", "--channel", "win-nightly"]
                .into_iter()
                .map(String::from),
        )
        .unwrap();

        assert_eq!(parsed.config.channel, "win-nightly");
        assert!(parsed.config.effective_include_prereleases());
    }

    #[test]
    fn rejects_missing_flag_value() {
        let err = parse_args(["tfl-setup", "--channel"].into_iter().map(String::from)).unwrap_err();
        assert!(err.contains("--channel"));
    }

    #[test]
    fn ignores_velopack_internal_args() {
        let parsed = parse_args(
            ["tfl-setup", "--veloapp-updated", "1.0.0"]
                .into_iter()
                .map(String::from),
        );
        assert!(parsed.is_ok());
    }
}
