use std::path::PathBuf;

/// Organización / estudio editor por defecto.
pub const DEFAULT_AUTHOR: &str = "TFLives Studio";

/// Identificador por defecto en Velopack (`vpk pack --packId`).
pub const DEFAULT_APP_ID: &str = "TFLClient";

/// Nombre visible por defecto.
pub const DEFAULT_APP_NAME: &str = "TFL Client";

/// Fuente por defecto de releases de Velopack (GitHub, HTTP o ruta local).
pub const DEFAULT_SOURCE: &str = "https://github.com/TFLivesStudio/TFLClient";

/// Canales base mostrados en la interfaz (se resuelven con prefijo de SO: `win-stable`, `linux-beta`, etc.).
pub const BASE_CHANNELS: &[&str] = &["stable", "beta", "nightly"];

/// Canal base por defecto.
pub const DEFAULT_BASE_CHANNEL: &str = "stable";

/// Prefijos de plataforma reconocidos en la convención de canales Velopack.
const OS_PREFIXES: &[&str] = &["win", "linux", "osx"];

/// Perfil de la aplicación gestionada por TFLSetup.
/// Permite reutilizar el mismo binario de instalador/actualizador para cualquier app de TFLives Studio.
#[derive(Debug, Clone)]
pub struct ProductProfile {
    /// ID del paquete en Velopack (`--packId`).
    pub app_id: String,
    /// Nombre visible en la ventana y mensajes.
    pub app_name: String,
    /// Autor / estudio editor.
    pub author: String,
    /// Nombre del ejecutable principal dentro del paquete (`--mainExe`).
    pub main_exe: String,
}

impl Default for ProductProfile {
    fn default() -> Self {
        Self {
            app_id: DEFAULT_APP_ID.to_string(),
            app_name: DEFAULT_APP_NAME.to_string(),
            author: DEFAULT_AUTHOR.to_string(),
            main_exe: default_main_exe().to_string(),
        }
    }
}

/// Nombre del ejecutable principal de TFLClient GPUI según la plataforma actual.
pub const fn default_main_exe() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "tflclient-gpui.exe"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "tflclient-gpui"
    }
}

/// Prefijo de canal de Velopack para el sistema operativo actual (`win`, `linux`, `osx`).
pub const fn os_channel_prefix() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "win"
    }
    #[cfg(target_os = "macos")]
    {
        "osx"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "linux"
    }
}

/// Normaliza un canal para que use el prefijo de plataforma de Velopack
/// (por ejemplo `stable` -> `linux-stable` en Linux, o `win-beta` se mantiene igual).
pub fn resolve_channel(input: &str) -> String {
    let trimmed = input.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return default_platform_channel();
    }

    if has_os_prefix(&trimmed) {
        trimmed
    } else {
        format!("{}-{trimmed}", os_channel_prefix())
    }
}

/// Devuelve el canal base sin prefijo de SO (p. ej. `win-beta` -> `beta`).
pub fn base_channel_name(channel: &str) -> &str {
    for prefix in OS_PREFIXES {
        if let Some(rest) = channel
            .strip_prefix(prefix)
            .and_then(|s| s.strip_prefix('-'))
        {
            return rest;
        }
    }
    channel
}

/// Indica si el canal debe incluir pre-releases al consultar GitHub Releases.
pub fn channel_uses_prerelease(channel: &str) -> bool {
    let base = base_channel_name(channel).to_ascii_lowercase();
    matches!(
        base.as_str(),
        "beta" | "nightly" | "alpha" | "rc" | "canary" | "preview"
    ) || base.contains("beta")
        || base.contains("nightly")
        || base.contains("alpha")
        || base.contains("canary")
        || base.contains("preview")
        || base.contains("-rc")
}

fn has_os_prefix(channel: &str) -> bool {
    OS_PREFIXES.iter().any(|prefix| {
        channel
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('-'))
    })
}

/// Configuración de ejecución compartida entre CLI y la interfaz GPUI.
#[derive(Debug, Clone)]
pub struct AppConfig {
    /// Identidad de la aplicación (por defecto `TFLClient`, configurable para otras apps).
    pub product: ProductProfile,
    /// URL de repositorio GitHub, feed HTTP o directorio local con `releases.{channel}.json`.
    pub source: String,
    /// Canal resuelto de Velopack (p. ej. `win-stable`, `linux-beta`, `osx-nightly`).
    pub channel: String,
    /// Fuerza incluir pre-releases aunque el canal sea `stable`.
    pub force_prereleases: bool,
    /// Directorio raíz de instalación / staging.
    pub install_dir: PathBuf,
    /// Permite bajar de versión al cambiar de canal.
    pub allow_downgrade: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        let product = ProductProfile::default();
        let install_dir = default_install_dir(&product.app_id);
        Self {
            product,
            source: DEFAULT_SOURCE.to_string(),
            channel: default_platform_channel(),
            force_prereleases: false,
            install_dir,
            allow_downgrade: false,
        }
    }
}

impl AppConfig {
    /// True cuando se deben consultar pre-releases en GitHub (explícito por `--prerelease`
    /// o automático si el canal es `beta`, `nightly`, `alpha`, `rc`, etc.).
    pub fn effective_include_prereleases(&self) -> bool {
        self.force_prereleases || channel_uses_prerelease(&self.channel)
    }

    /// Cambia el canal resolviendo el prefijo de plataforma correspondiente.
    pub fn set_channel(&mut self, channel: &str) {
        self.channel = resolve_channel(channel);
    }
}

/// Devuelve el canal por defecto con el prefijo del SO actual (`win-stable`, `linux-stable`, `osx-stable`).
pub fn default_platform_channel() -> String {
    format!("{}-{DEFAULT_BASE_CHANNEL}", os_channel_prefix())
}

/// Ruta por defecto donde TFLSetup instala la aplicación según el `app_id`.
pub fn default_install_dir(app_id: &str) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local_app_data).join(app_id);
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(app_id);
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg_data) = std::env::var("XDG_DATA_HOME") {
            return PathBuf::from(xdg_data).join(app_id);
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".local").join("share").join(app_id);
        }
    }

    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(app_id)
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
    fn resolves_os_prefixed_channels() {
        let prefix = os_channel_prefix();
        assert_eq!(resolve_channel("stable"), format!("{prefix}-stable"));
        assert_eq!(resolve_channel("beta"), format!("{prefix}-beta"));
        assert_eq!(resolve_channel("win-stable"), "win-stable");
        assert_eq!(resolve_channel("linux-nightly"), "linux-nightly");
        assert_eq!(resolve_channel("osx-beta"), "osx-beta");
    }

    #[test]
    fn extracts_base_channel_name() {
        assert_eq!(base_channel_name("win-stable"), "stable");
        assert_eq!(base_channel_name("linux-beta"), "beta");
        assert_eq!(base_channel_name("osx-nightly"), "nightly");
        assert_eq!(base_channel_name("stable"), "stable");
    }

    #[test]
    fn detects_prerelease_channels_automatically() {
        assert!(!channel_uses_prerelease("stable"));
        assert!(!channel_uses_prerelease("win-stable"));
        assert!(!channel_uses_prerelease("linux-stable"));
        assert!(channel_uses_prerelease("beta"));
        assert!(channel_uses_prerelease("win-beta"));
        assert!(channel_uses_prerelease("linux-nightly"));
        assert!(channel_uses_prerelease("osx-rc"));
        assert!(channel_uses_prerelease("alpha"));
    }

    #[test]
    fn effective_prerelease_respects_force_and_channel() {
        let mut cfg = AppConfig::default();
        assert!(!cfg.effective_include_prereleases());

        cfg.set_channel("beta");
        assert!(cfg.effective_include_prereleases());

        cfg.set_channel("stable");
        assert!(!cfg.effective_include_prereleases());

        cfg.force_prereleases = true;
        assert!(cfg.effective_include_prereleases());
    }

    #[test]
    fn formats_bytes_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
    }
}
