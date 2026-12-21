use std::path::PathBuf;
use std::sync::mpsc::Sender;

use velopack::bundle::Manifest;
use velopack::sources::{self, UpdateSource};
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, UpdateOptions, VelopackAsset};

use crate::config::{APP_ID, AppConfig};

/// Modo detectado según si Velopack localizó una instalación previa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallMode {
    /// No hay instalación Velopack en la ruta actual: modo instalador inicial.
    Install,
    /// Hay una instalación Velopack detectada: modo actualizador completo.
    Update { current_version: String },
}

/// Resultado de consultar el feed de Velopack.
#[derive(Debug, Clone)]
pub enum CheckOutcome {
    /// Hay una versión disponible (instalación nueva o actualización).
    Available {
        info: Box<UpdateInfo>,
        is_fresh_install: bool,
    },
    /// Ya estás en la última versión.
    UpToDate { current_version: String },
    /// El feed remoto no contiene paquetes `Full` para este canal.
    FeedEmpty,
}

/// Resultado de descargar el paquete.
#[derive(Debug, Clone)]
pub enum DownloadOutcome {
    /// Actualización lista para aplicar mediante `UpdateManager`.
    ReadyToApply { info: Box<UpdateInfo> },
    /// Paquete de instalación inicial descargado en el directorio indicado.
    DownloadedToDisk { path: PathBuf, version: String },
}

/// Wrapper sencillo sobre el motor de Velopack (`UpdateManager` + `UpdateSource`).
pub struct SetupEngine {
    config: AppConfig,
    manager: Option<UpdateManager>,
}

impl SetupEngine {
    /// Inicializa el motor intentando detectar una instalación Velopack existente.
    /// Si no existe todavía, entra limpiamente en modo `Install`.
    pub fn new(config: AppConfig) -> Self {
        let source = build_source(&config);
        let options = UpdateOptions {
            AllowVersionDowngrade: config.allow_downgrade,
            ExplicitChannel: Some(config.channel.clone()),
            MaximumDeltasBeforeFallback: 10,
        };

        let manager = match UpdateManager::new_boxed(source, Some(options), None) {
            Ok(um) => {
                log::info!(
                    "Instalación Velopack detectada: {} v{}",
                    um.get_app_id(),
                    um.get_current_version_as_string()
                );
                Some(um)
            }
            Err(err) => {
                log::info!("No se detectó instalación Velopack previa ({err}). Usando modo Install.");
                None
            }
        };

        Self { config, manager }
    }

    pub fn mode(&self) -> InstallMode {
        match &self.manager {
            Some(um) => InstallMode::Update {
                current_version: um.get_current_version_as_string(),
            },
            None => InstallMode::Install,
        }
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    /// Comprueba el feed configurado.
    /// - En modo `Update`, delega completamente en `UpdateManager::check_for_updates()`.
    /// - En modo `Install`, consulta directamente el `UpdateSource` de Velopack para
    ///   mostrar el último paquete `Full` disponible.
    pub fn check(&self) -> Result<CheckOutcome, String> {
        if let Some(um) = &self.manager {
            return match um.check_for_updates() {
                Ok(UpdateCheck::UpdateAvailable(info)) => Ok(CheckOutcome::Available {
                    info,
                    is_fresh_install: false,
                }),
                Ok(UpdateCheck::NoUpdateAvailable) => Ok(CheckOutcome::UpToDate {
                    current_version: um.get_current_version_as_string(),
                }),
                Ok(UpdateCheck::RemoteIsEmpty) => Ok(CheckOutcome::FeedEmpty),
                Err(err) => Err(format_velopack_error(&err.to_string(), &self.config)),
            };
        }

        let source = build_source(&self.config);
        let manifest = Manifest {
            id: APP_ID.to_string(),
            channel: self.config.channel.clone(),
            ..Default::default()
        };

        let feed = source
            .get_release_feed(&self.config.channel, &manifest, "")
            .map_err(|err| format_velopack_error(&err.to_string(), &self.config))?;

        match find_latest_full_asset(&feed.Assets) {
            Some(asset) => Ok(CheckOutcome::Available {
                info: Box::new(UpdateInfo {
                    TargetFullRelease: asset.clone(),
                    BaseRelease: None,
                    DeltasToTarget: Vec::new(),
                    IsDowngrade: false,
                }),
                is_fresh_install: true,
            }),
            None => Ok(CheckOutcome::FeedEmpty),
        }
    }

    /// Descarga la actualización o el paquete inicial enviando progreso `0..=100`.
    pub fn download(
        &self,
        info: &UpdateInfo,
        progress: Option<Sender<i16>>,
    ) -> Result<DownloadOutcome, String> {
        if let Some(um) = &self.manager {
            um.download_updates(info, progress)
                .map_err(|err| format!("Error al descargar actualización: {err}"))?;
            return Ok(DownloadOutcome::ReadyToApply {
                info: Box::new(info.clone()),
            });
        }

        let source = build_source(&self.config);
        let packages_dir = self.config.install_dir.join("packages");
        std::fs::create_dir_all(&packages_dir)
            .map_err(|err| format!("No se pudo crear '{}': {err}", packages_dir.display()))?;

        // Sanitize filename to guard against path traversal in remote feeds.
        let safe_name = sanitize_asset_filename(&info.TargetFullRelease.FileName)?;
        let target_path = packages_dir.join(safe_name);
        let partial_path = target_path.with_extension("partial");

        source
            .download_release_entry(&info.TargetFullRelease, &partial_path, progress)
            .map_err(|err| format!("Error al descargar paquete inicial: {err}"))?;

        std::fs::rename(&partial_path, &target_path)
            .map_err(|err| format!("No se pudo finalizar el archivo descargado: {err}"))?;

        Ok(DownloadOutcome::DownloadedToDisk {
            path: target_path,
            version: info.TargetFullRelease.Version.clone(),
        })
    }

    /// Aplica una actualización ya descargada y reinicia la aplicación.
    /// Solo disponible en modo `Update` (cuando Velopack localizó la instalación).
    pub fn apply_and_restart(&self, info: &UpdateInfo) -> Result<(), String> {
        let um = self.manager.as_ref().ok_or_else(|| {
            "No hay una instalación Velopack activa para reiniciar automáticamente.".to_string()
        })?;
        um.apply_updates_and_restart(info)
            .map_err(|err| format!("Error al aplicar actualización: {err}"))
    }
}

/// Crea el `UpdateSource` apropiado para GitHub, HTTP o ruta local.
fn build_source(config: &AppConfig) -> Box<dyn UpdateSource> {
    let input = config.source.trim();
    if is_github_url(input) {
        Box::new(sources::GithubSource::new(
            input,
            None,
            config.include_prereleases,
        ))
    } else if input.starts_with("http://") || input.starts_with("https://") {
        Box::new(sources::HttpSource::new(input))
    } else {
        Box::new(sources::FileSource::new(input))
    }
}

fn is_github_url(input: &str) -> bool {
    input.starts_with("https://github.com/") || input.starts_with("http://github.com/")
}

/// Selecciona el asset `Full` con la versión semver más alta del feed.
fn find_latest_full_asset(assets: &[VelopackAsset]) -> Option<&VelopackAsset> {
    assets
        .iter()
        .filter(|a| a.Type.eq_ignore_ascii_case("Full"))
        .max_by(|a, b| compare_version_strings(&a.Version, &b.Version))
}

fn compare_version_strings(a: &str, b: &str) -> std::cmp::Ordering {
    let parse_tuple = |v: &str| -> Vec<u64> {
        v.trim_start_matches('v')
            .split(['.', '-', '+'])
            .take(3)
            .filter_map(|p| p.parse::<u64>().ok())
            .collect()
    };
    parse_tuple(a).cmp(&parse_tuple(b))
}

/// Impide nombres con rutas relativas o separadores en `FileName` de un feed remoto.
fn sanitize_asset_filename(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return Err(format!("Nombre de paquete inválido en el feed: '{raw}'"));
    }
    Ok(trimmed.to_string())
}

fn format_velopack_error(raw: &str, config: &AppConfig) -> String {
    if raw.contains("releases.") || raw.contains("404") || raw.contains("Not Found") {
        format!(
            "No se encontró el feed Velopack 'releases.{}.json' en {}. \
             Asegúrate de empaquetar y subir una release con `vpk pack`.",
            config.channel, config.source
        )
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_path_traversal_asset_names() {
        assert!(sanitize_asset_filename("../evil.nupkg").is_err());
        assert!(sanitize_asset_filename("dir/pkg.nupkg").is_err());
        assert!(sanitize_asset_filename("dir\\pkg.nupkg").is_err());
        assert!(sanitize_asset_filename("").is_err());
        assert_eq!(
            sanitize_asset_filename("TFLClient-1.2.3-full.nupkg").unwrap(),
            "TFLClient-1.2.3-full.nupkg"
        );
    }

    #[test]
    fn picks_highest_full_asset() {
        let assets = vec![
            VelopackAsset {
                Version: "0.9.0".into(),
                Type: "Full".into(),
                FileName: "old.nupkg".into(),
                ..Default::default()
            },
            VelopackAsset {
                Version: "1.2.0".into(),
                Type: "Delta".into(),
                FileName: "delta.nupkg".into(),
                ..Default::default()
            },
            VelopackAsset {
                Version: "1.1.0".into(),
                Type: "Full".into(),
                FileName: "latest.nupkg".into(),
                ..Default::default()
            },
        ];

        let latest = find_latest_full_asset(&assets).unwrap();
        assert_eq!(latest.FileName, "latest.nupkg");
    }
}
