use std::path::PathBuf;

/// Identificador del paquete en Velopack (`vpk pack --packId`).
pub const APP_ID: &str = "TFLClient";

/// Nombre visible de la aplicación.
pub const APP_NAME: &str = "TFL Client";

/// Organización / estudio editor.
pub const APP_AUTHOR: &str = "TFLives Studio";

/// Fuente por defecto de releases de Velopack (GitHub, HTTP o ruta local).
pub const DEFAULT_SOURCE: &str = "https://github.com/TFLivesStudio/TFLClient";

/// Canales de publicación disponibles en la interfaz.
pub const CHANNELS: &[&str] = &["stable", "beta", "nightly"];

/// Canal por defecto si no se especifica uno.
pub const DEFAULT_CHANNEL: &str = "stable";

/// Configuración de ejecución compartida entre CLI y la interfaz GPUI.
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// URL de repositorio GitHub, feed HTTP o directorio local con `releases.{channel}.json`.
    pub source: String,
    /// Canal explícito (`stable`, `beta`, `nightly`, etc.).
    pub channel: String,
    /// Incluir pre-releases cuando la fuente es GitHub.
    pub include_prereleases: bool,
    /// Directorio raíz opcional de instalación / staging.
    pub install_dir: PathBuf,
    /// Permite bajar de versión al cambiar de canal.
    pub allow_downgrade: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            source: DEFAULT_SOURCE.to_string(),
            channel: default_platform_channel(),
            include_prereleases: false,
            install_dir: default_install_dir(),
            allow_downgrade: false,
        }
    }
}

/// Devuelve el canal por defecto para la plataforma actual.
/// En Velopack, `releases.{channel}.json` se genera por canal y SO si se desea;
/// por defecto usamos `stable` para mantenerlo simple y predecible.
pub fn default_platform_channel() -> String {
    DEFAULT_CHANNEL.to_string()
}

/// Ruta por defecto donde TFLSetup coloca los paquetes descargados o la instalación.
pub fn default_install_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local_app_data).join(APP_ID);
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(APP_ID);
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
            return PathBuf::from(xdg_data).join(APP_ID);
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".local").join("share").join(APP_ID);
        }
    }

    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(APP_ID)
}

/// Convierte una cantidad de bytes en una etiqueta legible (KB / MB / GB).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bytes_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
    }
}
