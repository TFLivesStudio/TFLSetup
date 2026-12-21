use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;

use serde::Deserialize;
use velopack::bundle::Manifest;
use velopack::download::{self, HttpHeader, HttpOptions};
use velopack::sources::{self, UpdateSource};
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, UpdateOptions, VelopackAsset};
use zip::ZipArchive;

use crate::config::AppConfig;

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

/// Resultado de descargar e instalar el paquete.
#[derive(Debug, Clone)]
pub enum DownloadOutcome {
    /// Actualización lista para aplicar mediante `UpdateManager`.
    ReadyToApply { info: Box<UpdateInfo> },
    /// Instalación limpia completada (paquete extraído o instalador nativo lanzado).
    Installed {
        version: String,
        install_dir: PathBuf,
        launch_target: Option<PathBuf>,
        launched_installer: bool,
    },
}

/// Wrapper sobre el motor de Velopack (`UpdateManager` + `UpdateSource`).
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
                log::info!(
                    "No se detectó instalación Velopack previa ({err}). Usando modo Install."
                );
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
            id: self.config.product.app_id.clone(),
            channel: self.config.channel.clone(),
            main_exe: self.config.product.main_exe.clone(),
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

    /// Descarga y (en modo `Install`) instala realmente la aplicación:
    /// - Si la fuente es un directorio local con instalador nativo (`Setup.exe`, `.AppImage`, `.pkg`, `.dmg`), lo instala/lanza.
    /// - En caso contrario, descarga el paquete `.nupkg` de Velopack y lo extrae de forma segura en `<install_dir>/current/`.
    pub fn download_and_prepare(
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

        let version = info.TargetFullRelease.Version.clone();

        // 1. Si el usuario apunta a un directorio local con instalador nativo de Velopack, preferirlo.
        if let Some(native_installer) = find_local_native_installer(&self.config) {
            if let Some(tx) = &progress {
                let _ = tx.send(60);
            }
            let outcome = install_native_artifact(&native_installer, &self.config, &version)?;
            if let Some(tx) = &progress {
                let _ = tx.send(100);
            }
            return Ok(outcome);
        }

        // 2. En GitHub Releases, preferir el instalador nativo de la plataforma
        // (*Setup.exe, .AppImage, .pkg/.dmg) para que cree accesos directos y desinstalador.
        if is_github_url(self.config.source.trim()) {
            match try_download_github_native_installer(
                &self.config,
                &version,
                progress.clone(),
            ) {
                Ok(Some(downloaded_installer)) => {
                    let outcome =
                        install_native_artifact(&downloaded_installer, &self.config, &version)?;
                    if let Some(tx) = &progress {
                        let _ = tx.send(100);
                    }
                    return Ok(outcome);
                }
                Ok(None) => {
                    log::info!(
                        "No se encontró instalador nativo en GitHub Releases para {}; usando paquete .nupkg.",
                        self.config.channel
                    );
                }
                Err(err) => {
                    log::warn!(
                        "No se pudo consultar/descargar el instalador nativo en GitHub ({err}); usando fallback .nupkg."
                    );
                }
            }
        }

        // 3. Fallback: descargar el paquete Full (.nupkg) y extraerlo en `<install_dir>/current/`.
        let source = build_source(&self.config);
        let packages_dir = self.config.install_dir.join("packages");
        fs::create_dir_all(&packages_dir)
            .map_err(|err| format!("No se pudo crear '{}': {err}", packages_dir.display()))?;

        // Protege contra path traversal en `FileName` de feeds remotos.
        let safe_name = sanitize_asset_filename(&info.TargetFullRelease.FileName)?;
        let target_path = packages_dir.join(safe_name);
        let partial_path = target_path.with_extension("partial");

        source
            .download_release_entry(&info.TargetFullRelease, &partial_path, progress.clone())
            .map_err(|err| format!("Error al descargar paquete inicial: {err}"))?;

        fs::rename(&partial_path, &target_path)
            .map_err(|err| format!("No se pudo finalizar el archivo descargado: {err}"))?;

        let current_dir = self.config.install_dir.join("current");
        let launch_target =
            extract_nupkg_to_dir(&target_path, &current_dir, &self.config.product.main_exe)?;

        if let Some(tx) = &progress {
            let _ = tx.send(100);
        }

        Ok(DownloadOutcome::Installed {
            version,
            install_dir: current_dir,
            launch_target,
            launched_installer: false,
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

#[cfg(any(target_os = "windows", test))]
fn is_windows_velopack_setup(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_ascii_lowercase())
        .is_some_and(|name| name.ends_with("-setup.exe") || name.ends_with("setup.exe"))
}

/// Lanza un ejecutable instalado o un instalador nativo sin bloquear el hilo de UI.
/// En Windows, pasa `--silent` a los `*Setup.exe` de Velopack para evitar su ventana genérica.
pub fn launch_target(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if ext == "pkg" || ext == "dmg" || ext == "app" {
            Command::new("open")
                .arg(path)
                .spawn()
                .map_err(|err| format!("No se pudo abrir '{}': {err}", path.display()))?;
            return Ok(());
        }
    }

    let mut cmd = Command::new(path);
    #[cfg(target_os = "windows")]
    if is_windows_velopack_setup(path) {
        cmd.arg("--silent");
    }

    cmd.spawn()
        .map_err(|err| format!("No se pudo iniciar '{}': {err}", path.display()))?;
    Ok(())
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: Option<String>,
    name: Option<String>,
    prerelease: bool,
    published_at: Option<String>,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubAsset {
    name: Option<String>,
    browser_download_url: Option<String>,
}

fn github_releases_api_url(repo_url: &str) -> Result<String, String> {
    let parsed = url::Url::parse(repo_url.trim().trim_end_matches('/'))
        .map_err(|err| format!("URL de GitHub inválida '{repo_url}': {err}"))?;
    let path = parsed.path().trim_end_matches('/');
    let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    if segments.len() < 2 || segments[0].is_empty() || segments[1].is_empty() {
        return Err(format!(
            "URL de repositorio GitHub incompleta (se esperaba https://github.com/owner/repo): '{repo_url}'"
        ));
    }
    Ok(format!(
        "https://api.github.com/repos/{}/{}/releases?per_page=15&page=1",
        segments[0], segments[1]
    ))
}

fn select_github_native_installer<'a>(
    assets: &'a [GithubAsset],
    app_id: &str,
    channel: &str,
) -> Option<(&'a GithubAsset, String)> {
    let app_id_lower = app_id.to_ascii_lowercase();
    let channel_lower = channel.to_ascii_lowercase();

    let mut best: Option<(&GithubAsset, String, u8)> = None;
    for asset in assets {
        let Some(raw_name) = asset.name.as_deref() else {
            continue;
        };
        let Some(dl_url) = asset.browser_download_url.as_deref() else {
            continue;
        };
        if dl_url.trim().is_empty() {
            continue;
        }
        let lower = raw_name.to_ascii_lowercase();
        if !is_native_installer_for_current_os(&lower) {
            continue;
        }
        let Ok(safe_name) = sanitize_asset_filename(raw_name) else {
            continue;
        };

        let mut score: u8 = 1;
        if lower.contains(&app_id_lower) {
            score += 2;
        }
        if lower.contains(&channel_lower) {
            score += 4;
        }

        if best
            .as_ref()
            .is_none_or(|(_, _, best_score)| score > *best_score)
        {
            best = Some((asset, safe_name, score));
        }
    }

    best.map(|(asset, name, _)| (asset, name))
}

fn try_download_github_native_installer(
    config: &AppConfig,
    target_version: &str,
    progress: Option<Sender<i16>>,
) -> Result<Option<PathBuf>, String> {
    let api_url = github_releases_api_url(&config.source)?;
    let options = HttpOptions {
        Headers: vec![
            HttpHeader {
                Name: "Accept".to_string(),
                Value: "application/vnd.github.v3+json".to_string(),
            },
            HttpHeader {
                Name: "User-Agent".to_string(),
                Value: format!("TFLSetup/{}", env!("CARGO_PKG_VERSION")),
            },
        ],
        TimeoutMilliseconds: 30_000,
    };

    let json = download::download_url_as_string(&api_url, Some(&options))
        .map_err(|err| format!("Error consultando GitHub Releases: {err}"))?;
    let mut releases: Vec<GithubRelease> = serde_json::from_str(&json)
        .map_err(|err| format!("Respuesta JSON inválida de GitHub Releases: {err}"))?;

    if !config.effective_include_prereleases() {
        releases.retain(|r| !r.prerelease);
    }
    releases.sort_by(|a, b| b.published_at.cmp(&a.published_at));

    let clean_target = target_version.trim_start_matches('v').to_ascii_lowercase();
    let release = releases
        .iter()
        .find(|r| {
            let tag = r.tag_name.as_deref().unwrap_or_default().to_ascii_lowercase();
            let name = r.name.as_deref().unwrap_or_default().to_ascii_lowercase();
            tag.contains(&clean_target) || name.contains(&clean_target)
        })
        .or_else(|| releases.first());

    let Some(release) = release else {
        return Ok(None);
    };

    let Some((asset, safe_name)) =
        select_github_native_installer(&release.assets, &config.product.app_id, &config.channel)
    else {
        return Ok(None);
    };
    let dl_url = asset
        .browser_download_url
        .as_deref()
        .ok_or_else(|| "El asset nativo no tiene browser_download_url.".to_string())?;

    let packages_dir = config.install_dir.join("packages");
    fs::create_dir_all(&packages_dir)
        .map_err(|err| format!("No se pudo crear '{}': {err}", packages_dir.display()))?;
    let target_path = packages_dir.join(safe_name);
    let partial_path = target_path.with_extension("partial");

    log::info!(
        "Descargando instalador nativo desde GitHub Releases: {}",
        dl_url
    );
    let dl_options = HttpOptions {
        Headers: vec![HttpHeader {
            Name: "User-Agent".to_string(),
            Value: format!("TFLSetup/{}", env!("CARGO_PKG_VERSION")),
        }],
        TimeoutMilliseconds: 0,
    };
    download::download_url_to_file(dl_url, &partial_path, Some(&dl_options), move |p| {
        if let Some(tx) = &progress {
            let _ = tx.send(p);
        }
    })
    .map_err(|err| format!("Error descargando instalador nativo: {err}"))?;

    fs::rename(&partial_path, &target_path)
        .map_err(|err| format!("No se pudo finalizar el instalador descargado: {err}"))?;

    Ok(Some(target_path))
}

/// Busca un instalador nativo generado por `vpk pack` dentro de una fuente local (`FileSource`).
fn find_local_native_installer(config: &AppConfig) -> Option<PathBuf> {
    let source = config.source.trim();
    if source.starts_with("http://") || source.starts_with("https://") {
        return None;
    }

    let dir = Path::new(source);
    let entries = fs::read_dir(dir).ok()?;
    let app_id_lower = config.product.app_id.to_ascii_lowercase();

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        if !name.contains(&app_id_lower) {
            continue;
        }

        if is_native_installer_for_current_os(&name) {
            return Some(path);
        }
    }

    None
}

fn is_native_installer_for_current_os(lower_filename: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        lower_filename.ends_with("-setup.exe") || lower_filename.ends_with("setup.exe")
    }
    #[cfg(target_os = "macos")]
    {
        lower_filename.ends_with(".pkg") || lower_filename.ends_with(".dmg")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        lower_filename.ends_with(".appimage")
    }
}

fn install_native_artifact(
    installer_path: &Path,
    config: &AppConfig,
    version: &str,
) -> Result<DownloadOutcome, String> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let file_name = installer_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&config.product.main_exe);
        let dest_dir = config.install_dir.join("current");
        fs::create_dir_all(&dest_dir)
            .map_err(|err| format!("No se pudo crear '{}': {err}", dest_dir.display()))?;
        let dest_path = dest_dir.join(file_name);
        fs::copy(installer_path, &dest_path)
            .map_err(|err| format!("No se pudo copiar AppImage: {err}"))?;
        set_executable(&dest_path)?;
        return Ok(DownloadOutcome::Installed {
            version: version.to_string(),
            install_dir: dest_dir,
            launch_target: Some(dest_path),
            launched_installer: false,
        });
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        launch_target(installer_path)?;
        Ok(DownloadOutcome::Installed {
            version: version.to_string(),
            install_dir: config.install_dir.clone(),
            launch_target: Some(installer_path.to_path_buf()),
            launched_installer: true,
        })
    }
}

/// Extrae un paquete `.nupkg` (ZIP de Velopack) de forma segura en `dest_dir`.
/// Si el archivo contiene entradas bajo `lib/app/` (formato estándar de Velopack),
/// aplana ese prefijo para que el ejecutable quede directamente en `dest_dir/<main_exe>`.
pub fn extract_nupkg_to_dir(
    nupkg_path: &Path,
    dest_dir: &Path,
    main_exe: &str,
) -> Result<Option<PathBuf>, String> {
    let file = File::open(nupkg_path)
        .map_err(|err| format!("No se pudo abrir '{}': {err}", nupkg_path.display()))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|err| format!("El paquete '{}' no es un archivo ZIP/nupkg válido: {err}", nupkg_path.display()))?;

    fs::create_dir_all(dest_dir)
        .map_err(|err| format!("No se pudo crear '{}': {err}", dest_dir.display()))?;

    let mut detected_main: Option<PathBuf> = None;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|err| format!("Error leyendo entrada #{i} del paquete: {err}"))?;
        let raw_name = entry.name().replace('\\', "/");

        // Ignora metadatos NuGet que no forman parte del binario instalado.
        if raw_name.ends_with(".nuspec")
            || raw_name.starts_with("[Content_Types]")
            || raw_name.starts_with("_rels/")
            || raw_name.starts_with("package/")
        {
            continue;
        }

        let stripped = strip_velopack_payload_prefix(&raw_name);
        let safe_rel = validate_relative_zip_path(stripped)?;
        if safe_rel.as_os_str().is_empty() {
            continue;
        }

        let out_path = dest_dir.join(&safe_rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|err| format!("No se pudo crear '{}': {err}", out_path.display()))?;
            continue;
        }

        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("No se pudo crear '{}': {err}", parent.display()))?;
        }

        let mut outfile = File::create(&out_path)
            .map_err(|err| format!("No se pudo crear '{}': {err}", out_path.display()))?;
        io::copy(&mut entry, &mut outfile)
            .map_err(|err| format!("Error extrayendo '{}': {err}", out_path.display()))?;

        let is_main = out_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(main_exe));

        if is_main {
            let _ = set_executable(&out_path);
            detected_main = Some(out_path);
        } else {
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                if mode & 0o111 != 0 {
                    let _ = set_executable(&out_path);
                }
            }
        }
    }

    Ok(detected_main)
}

fn strip_velopack_payload_prefix(entry_name: &str) -> &str {
    if let Some(rest) = entry_name.strip_prefix("lib/app/") {
        return rest;
    }
    if let Some(after_lib) = entry_name.strip_prefix("lib/") {
        if let Some((_tfm, rest)) = after_lib.split_once('/') {
            return rest;
        }
    }
    entry_name
}

fn validate_relative_zip_path(raw: &str) -> Result<PathBuf, String> {
    let mut clean = PathBuf::new();
    for component in Path::new(raw).components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Ruta insegura detectada dentro del paquete: '{raw}'"));
            }
        }
    }
    Ok(clean)
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let perms = fs::Permissions::from_mode(0o755);
    fs::set_permissions(path, perms)
        .map_err(|err| format!("No se pudo marcar ejecutable '{}': {err}", path.display()))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Crea el `UpdateSource` apropiado para GitHub, HTTP o ruta local.
fn build_source(config: &AppConfig) -> Box<dyn UpdateSource> {
    let input = config.source.trim();
    if is_github_url(input) {
        Box::new(sources::GithubSource::new(
            input,
            None,
            config.effective_include_prereleases(),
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
             Asegúrate de empaquetar y subir una release con `vpk pack --channel {}`.",
            config.channel, config.source, config.channel
        )
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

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
    fn rejects_zip_slip_paths() {
        assert!(validate_relative_zip_path("../outside").is_err());
        assert!(validate_relative_zip_path("/etc/passwd").is_err());
        assert_eq!(
            validate_relative_zip_path("subdir/tflclient-gpui").unwrap(),
            PathBuf::from("subdir/tflclient-gpui")
        );
    }

    #[test]
    fn strips_velopack_lib_app_prefix() {
        assert_eq!(
            strip_velopack_payload_prefix("lib/app/tflclient-gpui"),
            "tflclient-gpui"
        );
        assert_eq!(
            strip_velopack_payload_prefix("lib/net8.0/app.dll"),
            "app.dll"
        );
        assert_eq!(strip_velopack_payload_prefix("assets/icon.png"), "assets/icon.png");
    }

    #[test]
    fn extracts_real_nupkg_and_finds_main_exe() {
        let base = std::env::temp_dir().join(format!("tfl_setup_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let nupkg = base.join("TFLClient-1.0.0-full.nupkg");
        let dest = base.join("current");

        {
            let file = File::create(&nupkg).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            writer
                .start_file("TFLClient.nuspec", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"<package/>").unwrap();
            writer
                .start_file("lib/app/tflclient-gpui", SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"#!/bin/sh\necho ok\n").unwrap();
            writer.finish().unwrap();
        }

        let main_path = extract_nupkg_to_dir(&nupkg, &dest, "tflclient-gpui")
            .unwrap()
            .expect("should detect main executable");

        assert_eq!(main_path, dest.join("tflclient-gpui"));
        assert!(main_path.exists());
        assert!(!dest.join("TFLClient.nuspec").exists());

        let _ = fs::remove_dir_all(&base);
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

    #[test]
    fn builds_github_releases_api_url() {
        assert_eq!(
            github_releases_api_url("https://github.com/TFLivesStudio/TFLClient").unwrap(),
            "https://api.github.com/repos/TFLivesStudio/TFLClient/releases?per_page=15&page=1"
        );
        assert_eq!(
            github_releases_api_url("https://github.com/TFLivesStudio/TFLClient/").unwrap(),
            "https://api.github.com/repos/TFLivesStudio/TFLClient/releases?per_page=15&page=1"
        );
        assert!(github_releases_api_url("https://github.com/only-owner").is_err());
    }

    #[test]
    fn selects_channel_matching_native_installer_asset() {
        let (stable_name, beta_name, channel) = if cfg!(target_os = "windows") {
            (
                "TFLClient-win-stable-Setup.exe",
                "TFLClient-win-beta-Setup.exe",
                "win-beta",
            )
        } else if cfg!(target_os = "macos") {
            (
                "TFLClient-osx-stable.pkg",
                "TFLClient-osx-beta.pkg",
                "osx-beta",
            )
        } else {
            (
                "TFLClient-linux-stable.AppImage",
                "TFLClient-linux-beta.AppImage",
                "linux-beta",
            )
        };

        let assets = vec![
            GithubAsset {
                name: Some("TFLClient-1.0.0-full.nupkg".into()),
                browser_download_url: Some("https://example.com/full.nupkg".into()),
            },
            GithubAsset {
                name: Some(stable_name.into()),
                browser_download_url: Some("https://example.com/stable".into()),
            },
            GithubAsset {
                name: Some(beta_name.into()),
                browser_download_url: Some("https://example.com/beta".into()),
            },
        ];

        let (_, picked) =
            select_github_native_installer(&assets, "TFLClient", channel).expect("should match");
        assert_eq!(picked, beta_name);
    }

    #[test]
    fn detects_windows_velopack_setup_exe() {
        assert!(is_windows_velopack_setup(Path::new(
            "TFLClient-win-beta-Setup.exe"
        )));
        assert!(is_windows_velopack_setup(Path::new(
            "/tmp/packages/Setup.exe"
        )));
        assert!(!is_windows_velopack_setup(Path::new("tflclient-gpui.exe")));
        assert!(!is_windows_velopack_setup(Path::new(
            "TFLClient-linux-beta.AppImage"
        )));
    }
}
