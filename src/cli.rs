use std::path::PathBuf;

use crate::config::{APP_NAME, AppConfig, DEFAULT_SOURCE};

/// Acción solicitada desde la línea de comandos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    /// Abre la interfaz gráfica GPUI (comportamiento por defecto).
    Gui,
    /// Comprueba actualizaciones sin abrir ventana y devuelve código de salida.
    CheckOnly,
    /// Comprueba, descarga y aplica la actualización desde CLI.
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
            "--prerelease" => config.include_prereleases = true,
            "--allow-downgrade" => config.allow_downgrade = true,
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
                config.channel = value.trim().to_string();
            }
            "--dir" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "Falta el valor para --dir <RUTA>".to_string())?;
                config.install_dir = PathBuf::from(value);
            }
            unknown => {
                // Velopack puede pasar argumentos internos (p. ej. --veloapp-updated 1.0.0) en algunos flujos.
                if unknown.starts_with("--veloapp") {
                    if !unknown.contains('=')
                        && iter.peek().is_some_and(|next| !next.starts_with('-'))
                    {
                        iter.next();
                    }
                    continue;
                }
                return Err(format!("Argumento desconocido: {unknown}. Usa --help para ver las opciones."));
            }
        }
    }

    Ok(ParsedArgs { action, config })
}

pub fn print_help() {
    println!(
        "{APP_NAME} Setup — Instalador y actualizador basado en Velopack y GPUI

USO:
    tfl-setup [OPCIONES]

OPCIONES:
    --source <URL|PATH>   Fuente de releases (GitHub, HTTP o directorio local).
                          Por defecto: {DEFAULT_SOURCE}
    --channel <NOMBRE>    Canal de actualizaciones (stable, beta, nightly).
    --dir <RUTA>          Directorio de instalación / descarga.
    --prerelease          Incluir pre-releases al consultar GitHub.
    --allow-downgrade     Permitir bajar de versión al cambiar de canal.
    --check               Modo CLI: solo comprueba si hay actualizaciones.
    --update, --silent    Modo CLI: descarga y aplica la actualización.
    -v, --version         Muestra la versión de TFL Setup.
    -h, --help            Muestra esta ayuda."
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults_to_gui() {
        let parsed = parse_args(["tfl-setup".to_string()]).unwrap();
        assert_eq!(parsed.action, CliAction::Gui);
        assert_eq!(parsed.config.channel, "stable");
        assert_eq!(parsed.config.source, DEFAULT_SOURCE);
    }

    #[test]
    fn parses_custom_flags() {
        let parsed = parse_args([
            "tfl-setup",
            "--check",
            "--channel",
            "beta",
            "--source",
            "/tmp/releases",
            "--prerelease",
        ]
        .into_iter()
        .map(String::from))
        .unwrap();

        assert_eq!(parsed.action, CliAction::CheckOnly);
        assert_eq!(parsed.config.channel, "beta");
        assert_eq!(parsed.config.source, "/tmp/releases");
        assert!(parsed.config.include_prereleases);
    }

    #[test]
    fn rejects_missing_flag_value() {
        let err = parse_args(["tfl-setup", "--channel"].into_iter().map(String::from)).unwrap_err();
        assert!(err.contains("--channel"));
    }

    #[test]
    fn ignores_velopack_internal_args() {
        let parsed = parse_args(["tfl-setup", "--veloapp-updated", "1.0.0"].into_iter().map(String::from));
        assert!(parsed.is_ok());
    }
}
