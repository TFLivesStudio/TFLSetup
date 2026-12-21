mod cli;
mod config;
mod scene;
mod scene_data;
mod theme;
mod ui;
mod updater;
mod visual;

use std::process::ExitCode;

use cli::{CliAction, parse_args, print_help};
use updater::{CheckOutcome, DownloadOutcome, SetupEngine};

fn main() -> ExitCode {
    // 1. Hooks de ciclo de vida de Velopack (siempre lo primero en `main()`).
    velopack::VelopackApp::build().run();

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let parsed = match parse_args(std::env::args()) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("Error: {err}");
            return ExitCode::from(2);
        }
    };

    match parsed.action {
        CliAction::Help => {
            print_help();
            ExitCode::SUCCESS
        }
        CliAction::Version => {
            println!(
                "{} Setup v{}",
                parsed.config.product.app_name,
                env!("CARGO_PKG_VERSION")
            );
            ExitCode::SUCCESS
        }
        CliAction::CheckOnly => run_cli_check(parsed.config),
        CliAction::UpdateHeadless => run_cli_update(parsed.config),
        CliAction::Gui => {
            ui::run_gui(parsed.config);
            ExitCode::SUCCESS
        }
    }
}

fn run_cli_check(config: config::AppConfig) -> ExitCode {
    let app_name = config.product.app_name.clone();
    let engine = SetupEngine::new(config);
    match engine.check() {
        Ok(CheckOutcome::Available {
            info,
            is_fresh_install,
        }) => {
            let label = if is_fresh_install {
                "Disponible para instalar"
            } else {
                "Actualización disponible"
            };
            println!("{label}: v{}", info.TargetFullRelease.Version);
            ExitCode::SUCCESS
        }
        Ok(CheckOutcome::UpToDate { current_version }) => {
            println!("{app_name} ya está actualizado (v{current_version}).");
            ExitCode::SUCCESS
        }
        Ok(CheckOutcome::FeedEmpty) => {
            println!(
                "No hay paquetes disponibles para el canal '{}'.",
                engine.config().channel
            );
            ExitCode::from(1)
        }
        Err(err) => {
            eprintln!("Error comprobando actualizaciones: {err}");
            ExitCode::from(1)
        }
    }
}

fn run_cli_update(config: config::AppConfig) -> ExitCode {
    let app_name = config.product.app_name.clone();
    let engine = SetupEngine::new(config);
    let info = match engine.check() {
        Ok(CheckOutcome::Available { info, .. }) => info,
        Ok(CheckOutcome::UpToDate { current_version }) => {
            println!("{app_name} ya está actualizado (v{current_version}).");
            return ExitCode::SUCCESS;
        }
        Ok(CheckOutcome::FeedEmpty) => {
            println!("No hay paquetes disponibles.");
            return ExitCode::from(1);
        }
        Err(err) => {
            eprintln!("Error comprobando actualizaciones: {err}");
            return ExitCode::from(1);
        }
    };

    println!("Instalando v{}...", info.TargetFullRelease.Version);
    match engine.download_and_prepare(&info, None) {
        Ok(DownloadOutcome::ReadyToApply { info }) => {
            println!(
                "Aplicando actualización v{}...",
                info.TargetFullRelease.Version
            );
            if let Err(err) = engine.apply_and_restart(&info) {
                eprintln!("Error aplicando actualización: {err}");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Ok(DownloadOutcome::Installed {
            version,
            install_dir,
            launch_target,
            launched_installer,
        }) => {
            if launched_installer {
                println!("Instalador nativo v{version} iniciado.");
            } else {
                println!(
                    "{app_name} v{version} instalado en: {}",
                    install_dir.display()
                );
                if let Some(exe) = launch_target {
                    println!("Ejecutable principal: {}", exe.display());
                }
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Error instalando paquete: {err}");
            ExitCode::from(1)
        }
    }
}
