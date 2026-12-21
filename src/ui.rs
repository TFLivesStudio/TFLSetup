use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    App, Bounds, Context, Rgba, SharedString, Task, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, rgb, size,
};
use gpui_platform::application;
use velopack::UpdateInfo;

use crate::config::{AppConfig, BASE_CHANNELS, base_channel_name, format_bytes};
use crate::updater::{CheckOutcome, DownloadOutcome, InstallMode, SetupEngine, launch_target};

// --- Paleta oscura minimalista ---
const BG_WINDOW: u32 = 0x0B0D12;
const BG_CARD: u32 = 0x121620;
const BG_SUBTLE: u32 = 0x1A2030;
const BORDER_SUBTLE: u32 = 0x252D40;

const TEXT_PRIMARY: u32 = 0xF3F6FC;
const TEXT_SECONDARY: u32 = 0x9BA6BC;
const TEXT_MUTED: u32 = 0x6B768C;

const ACCENT_BLUE: u32 = 0x3B82F6;
const ACCENT_BLUE_HOVER: u32 = 0x2563EB;
const ACCENT_GREEN: u32 = 0x10B981;
const ACCENT_GREEN_BG: u32 = 0x0D2B22;
const ACCENT_AMBER: u32 = 0xF59E0B;
const ACCENT_AMBER_BG: u32 = 0x2B210B;
const ACCENT_RED: u32 = 0xEF4444;
const ACCENT_RED_BG: u32 = 0x2D1316;

/// Mensajes enviados desde el hilo de trabajo de Velopack hacia la UI.
enum WorkerEvent {
    CheckDone(Result<CheckOutcome, String>),
    DownloadProgress(i16),
    DownloadDone(Result<DownloadOutcome, String>),
}

/// Estado visual principal de la ventana.
#[derive(Debug, Clone)]
enum SetupState {
    Idle,
    Checking,
    Available {
        info: Box<UpdateInfo>,
        is_fresh_install: bool,
    },
    Downloading {
        info: Box<UpdateInfo>,
        is_fresh_install: bool,
        percent: i16,
    },
    ReadyToApply {
        info: Box<UpdateInfo>,
    },
    Installed {
        version: String,
        install_dir: PathBuf,
        launch_target: Option<PathBuf>,
        launched_installer: bool,
    },
    UpToDate {
        current_version: String,
    },
    FeedEmpty,
    Error(String),
}

/// Vista raíz del instalador / actualizador en GPUI.
pub struct SetupWindow {
    config: AppConfig,
    mode: InstallMode,
    state: SetupState,
    _poll_task: Option<Task<()>>,
}

impl SetupWindow {
    pub fn new(config: AppConfig) -> Self {
        let engine = SetupEngine::new(config.clone());
        let mode = engine.mode();
        Self {
            config,
            mode,
            state: SetupState::Idle,
            _poll_task: None,
        }
    }

    fn is_busy(&self) -> bool {
        matches!(
            self.state,
            SetupState::Checking | SetupState::Downloading { .. }
        )
    }

    fn select_channel(&mut self, base_channel: &str, cx: &mut Context<Self>) {
        if self.is_busy() || base_channel_name(&self.config.channel) == base_channel {
            return;
        }
        self.config.set_channel(base_channel);
        self.state = SetupState::Idle;
        cx.notify();
    }

    fn start_check(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }

        self.state = SetupState::Checking;
        cx.notify();

        let (tx, rx) = mpsc::channel();
        let config = self.config.clone();

        std::thread::spawn(move || {
            let engine = SetupEngine::new(config);
            let result = engine.check();
            let _ = tx.send(WorkerEvent::CheckDone(result));
        });

        self.start_polling(rx, cx);
    }

    fn start_download(
        &mut self,
        info: Box<UpdateInfo>,
        is_fresh_install: bool,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }

        self.state = SetupState::Downloading {
            info: info.clone(),
            is_fresh_install,
            percent: 0,
        };
        cx.notify();

        let (event_tx, event_rx) = mpsc::channel();
        let (prog_tx, prog_rx) = mpsc::channel::<i16>();
        let config = self.config.clone();

        // Reenvía eventos de progreso de Velopack al canal único de la UI.
        let event_tx_prog = event_tx.clone();
        std::thread::spawn(move || {
            while let Ok(p) = prog_rx.recv() {
                if event_tx_prog.send(WorkerEvent::DownloadProgress(p)).is_err() {
                    break;
                }
            }
        });

        std::thread::spawn(move || {
            let engine = SetupEngine::new(config);
            let result = engine.download_and_prepare(&info, Some(prog_tx));
            let _ = event_tx.send(WorkerEvent::DownloadDone(result));
        });

        self.start_polling(event_rx, cx);
    }

    fn apply_update(&mut self, info: Box<UpdateInfo>, cx: &mut Context<Self>) {
        let engine = SetupEngine::new(self.config.clone());
        if let Err(err) = engine.apply_and_restart(&info) {
            self.state = SetupState::Error(err);
            cx.notify();
        }
    }

    fn open_installed_app(&mut self, target: PathBuf, cx: &mut Context<Self>) {
        if let Err(err) = launch_target(&target) {
            self.state = SetupState::Error(err);
            cx.notify();
        }
    }

    fn start_polling(&mut self, rx: Receiver<WorkerEvent>, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;

                let mut done = false;
                let mut events = Vec::new();
                loop {
                    match rx.try_recv() {
                        Ok(ev) => events.push(ev),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            done = true;
                            break;
                        }
                    }
                }

                if !events.is_empty() {
                    let ok = this.update(cx, |view, cx| {
                        for ev in events {
                            view.handle_worker_event(ev);
                        }
                        cx.notify();
                    });
                    if ok.is_err() {
                        break;
                    }
                }

                if done {
                    break;
                }
            }
        });

        self._poll_task = Some(task);
    }

    fn handle_worker_event(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::CheckDone(Ok(CheckOutcome::Available {
                info,
                is_fresh_install,
            })) => {
                self.state = SetupState::Available {
                    info,
                    is_fresh_install,
                };
            }
            WorkerEvent::CheckDone(Ok(CheckOutcome::UpToDate { current_version })) => {
                self.state = SetupState::UpToDate { current_version };
            }
            WorkerEvent::CheckDone(Ok(CheckOutcome::FeedEmpty)) => {
                self.state = SetupState::FeedEmpty;
            }
            WorkerEvent::CheckDone(Err(err)) => {
                self.state = SetupState::Error(err);
            }
            WorkerEvent::DownloadProgress(percent) => {
                if let SetupState::Downloading {
                    percent: current, ..
                } = &mut self.state
                {
                    *current = percent.clamp(0, 100);
                }
            }
            WorkerEvent::DownloadDone(Ok(DownloadOutcome::ReadyToApply { info })) => {
                self.state = SetupState::ReadyToApply { info };
            }
            WorkerEvent::DownloadDone(Ok(DownloadOutcome::Installed {
                version,
                install_dir,
                launch_target,
                launched_installer,
            })) => {
                self.state = SetupState::Installed {
                    version,
                    install_dir,
                    launch_target,
                    launched_installer,
                };
            }
            WorkerEvent::DownloadDone(Err(err)) => {
                self.state = SetupState::Error(err);
            }
        }
    }

    fn status_badge(&self) -> (&'static str, Rgba, Rgba) {
        match &self.state {
            SetupState::Idle => ("Listo", rgb(BG_SUBTLE), rgb(TEXT_SECONDARY)),
            SetupState::Checking => ("Buscando", rgb(0x162440), rgb(ACCENT_BLUE)),
            SetupState::Available { .. } => ("Disponible", rgb(0x162440), rgb(ACCENT_BLUE)),
            SetupState::Downloading { .. } => ("Instalando", rgb(0x162440), rgb(ACCENT_BLUE)),
            SetupState::ReadyToApply { .. } => {
                ("Listo para aplicar", rgb(ACCENT_GREEN_BG), rgb(ACCENT_GREEN))
            }
            SetupState::Installed { .. } => {
                ("Instalado", rgb(ACCENT_GREEN_BG), rgb(ACCENT_GREEN))
            }
            SetupState::UpToDate { .. } => {
                ("Actualizado", rgb(ACCENT_GREEN_BG), rgb(ACCENT_GREEN))
            }
            SetupState::FeedEmpty => ("Sin releases", rgb(ACCENT_AMBER_BG), rgb(ACCENT_AMBER)),
            SetupState::Error(_) => ("Error", rgb(ACCENT_RED_BG), rgb(ACCENT_RED)),
        }
    }

    fn render_header(&self) -> impl IntoElement {
        let (badge_label, badge_bg, badge_fg) = self.status_badge();
        let monogram: String = self
            .config
            .product
            .app_id
            .chars()
            .take(3)
            .collect::<String>()
            .to_uppercase();

        div()
            .flex()
            .items_center()
            .justify_between()
            .pb_4()
            .border_b_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .size(px(40.0))
                            .rounded_lg()
                            .bg(rgb(ACCENT_BLUE))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(rgb(0xFFFFFF))
                            .child(monogram),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_lg()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(format!("{} Setup", self.config.product.app_name)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("Instalador y actualizador · Velopack"),
                            ),
                    ),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .bg(badge_bg)
                    .text_xs()
                    .text_color(badge_fg)
                    .child(badge_label),
            )
    }

    fn render_metadata_grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mode_text = match &self.mode {
            InstallMode::Install => "Instalación nueva".to_string(),
            InstallMode::Update { current_version } => {
                format!("Actualización (actual v{current_version})")
            }
        };

        let is_busy = self.is_busy();
        let active_base = base_channel_name(&self.config.channel).to_string();
        let prerelease_tag = if self.config.effective_include_prereleases() {
            " · pre-releases"
        } else {
            ""
        };

        let channel_buttons = BASE_CHANNELS.iter().map(|&ch| {
            let selected = active_base == ch;
            let ch_owned = ch.to_string();
            div()
                .id(SharedString::from(format!("channel-{ch}")))
                .px_3()
                .py_1()
                .rounded_md()
                .text_xs()
                .border_1()
                .border_color(if selected {
                    rgb(ACCENT_BLUE)
                } else {
                    rgb(BORDER_SUBTLE)
                })
                .bg(if selected {
                    rgb(0x162440)
                } else {
                    rgb(BG_SUBTLE)
                })
                .text_color(if selected {
                    rgb(TEXT_PRIMARY)
                } else {
                    rgb(TEXT_SECONDARY)
                })
                .when(!is_busy, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.border_color(rgb(ACCENT_BLUE)))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_channel(&ch_owned, cx);
                }))
                .child(ch)
        });

        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child("MODO DETECTADO"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(mode_text),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT_MUTED))
                                    .child(format!("CANAL ({}{})", self.config.channel, prerelease_tag)),
                            )
                            .child(div().flex().gap_1().children(channel_buttons)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p_3()
                    .rounded_md()
                    .bg(rgb(BG_WINDOW))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!(
                                "App: {} ({})",
                                self.config.product.app_id, self.config.product.main_exe
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!("Fuente: {}", self.config.source)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_MUTED))
                            .child(format!("Destino: {}", self.config.install_dir.display())),
                    ),
            )
    }

    fn render_status_panel(&self) -> impl IntoElement {
        match &self.state {
            SetupState::Idle => div()
                .flex()
                .flex_col()
                .gap_1()
                .p_4()
                .rounded_md()
                .bg(rgb(BG_SUBTLE))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child("Listo para comprobar releases"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(format!(
                            "Pulsa «Buscar versión» para consultar el feed «{}» en Velopack.",
                            self.config.channel
                        )),
                ),

            SetupState::Checking => div()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded_md()
                .bg(rgb(BG_SUBTLE))
                .border_1()
                .border_color(rgb(BORDER_SUBTLE))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(TEXT_PRIMARY))
                        .child("Consultando feed de Velopack..."),
                )
                .child(render_progress_bar(35, true)),

            SetupState::Available {
                info,
                is_fresh_install,
            } => {
                let asset = &info.TargetFullRelease;
                let heading = if *is_fresh_install {
                    format!("Versión disponible para instalar: v{}", asset.Version)
                } else {
                    format!("Actualización disponible: v{}", asset.Version)
                };
                let notes = if asset.NotesMarkdown.trim().is_empty() {
                    format!("Paquete: {} ({})", asset.FileName, format_bytes(asset.Size))
                } else {
                    let preview: String = asset.NotesMarkdown.trim().chars().take(180).collect();
                    preview
                };

                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .rounded_md()
                    .bg(rgb(0x131D30))
                    .border_1()
                    .border_color(rgb(ACCENT_BLUE))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_sm().text_color(rgb(TEXT_PRIMARY)).child(heading))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(ACCENT_BLUE))
                                    .child(format_bytes(asset.Size)),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(notes),
                    )
            }

            SetupState::Downloading {
                info,
                is_fresh_install,
                percent,
            } => {
                let pct = (*percent).clamp(0, 100);
                let action_label = if *is_fresh_install {
                    "Instalando"
                } else {
                    "Descargando actualización"
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .rounded_md()
                    .bg(rgb(BG_SUBTLE))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(TEXT_PRIMARY))
                                    .child(format!(
                                        "{action_label} v{}...",
                                        info.TargetFullRelease.Version
                                    )),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(ACCENT_BLUE))
                                    .child(format!("{pct}%")),
                            ),
                    )
                    .child(render_progress_bar(pct, false))
            }

            SetupState::ReadyToApply { info } => div()
                .flex()
                .flex_col()
                .gap_1()
                .p_4()
                .rounded_md()
                .bg(rgb(ACCENT_GREEN_BG))
                .border_1()
                .border_color(rgb(ACCENT_GREEN))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(ACCENT_GREEN))
                        .child(format!(
                            "Actualización v{} descargada y verificada",
                            info.TargetFullRelease.Version
                        )),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child("Pulsa «Aplicar y reiniciar» para completar la actualización."),
                ),

            SetupState::Installed {
                version,
                install_dir,
                launched_installer,
                ..
            } => {
                let title = if *launched_installer {
                    format!("Instalador v{version} iniciado")
                } else {
                    format!("{} v{version} instalado", self.config.product.app_name)
                };
                let detail = if *launched_installer {
                    "Sigue los pasos del asistente nativo para terminar la instalación.".to_string()
                } else {
                    format!("Ubicación: {}", install_dir.display())
                };

                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_4()
                    .rounded_md()
                    .bg(rgb(ACCENT_GREEN_BG))
                    .border_1()
                    .border_color(rgb(ACCENT_GREEN))
                    .child(div().text_sm().text_color(rgb(ACCENT_GREEN)).child(title))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(TEXT_SECONDARY))
                            .child(detail),
                    )
            }

            SetupState::UpToDate { current_version } => div()
                .flex()
                .flex_col()
                .gap_1()
                .p_4()
                .rounded_md()
                .bg(rgb(ACCENT_GREEN_BG))
                .border_1()
                .border_color(rgb(ACCENT_GREEN))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(ACCENT_GREEN))
                        .child("Estás en la última versión"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(format!(
                            "{} v{current_version} ya está actualizado.",
                            self.config.product.app_name
                        )),
                ),

            SetupState::FeedEmpty => div()
                .flex()
                .flex_col()
                .gap_1()
                .p_4()
                .rounded_md()
                .bg(rgb(ACCENT_AMBER_BG))
                .border_1()
                .border_color(rgb(ACCENT_AMBER))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(ACCENT_AMBER))
                        .child("No hay paquetes disponibles"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(format!(
                            "El feed del canal «{}» no contiene ningún paquete Full todavía.",
                            self.config.channel
                        )),
                ),

            SetupState::Error(msg) => div()
                .flex()
                .flex_col()
                .gap_1()
                .p_4()
                .rounded_md()
                .bg(rgb(ACCENT_RED_BG))
                .border_1()
                .border_color(rgb(ACCENT_RED))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(ACCENT_RED))
                        .child("No se pudo completar la operación"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(TEXT_SECONDARY))
                        .child(msg.clone()),
                ),
        }
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let primary_button = match &self.state {
            SetupState::Idle => div()
                .id("btn-check")
                .px_4()
                .py_2()
                .rounded_md()
                .bg(rgb(ACCENT_BLUE))
                .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                .cursor_pointer()
                .text_sm()
                .text_color(rgb(0xFFFFFF))
                .on_click(cx.listener(|this, _, _, cx| this.start_check(cx)))
                .child("Buscar versión"),

            SetupState::Checking => div()
                .id("btn-checking")
                .px_4()
                .py_2()
                .rounded_md()
                .bg(rgb(BG_SUBTLE))
                .text_sm()
                .text_color(rgb(TEXT_MUTED))
                .child("Buscando..."),

            SetupState::Available {
                info,
                is_fresh_install,
            } => {
                let info_clone = info.clone();
                let fresh = *is_fresh_install;
                let label = if fresh {
                    "Instalar"
                } else {
                    "Descargar actualización"
                };
                div()
                    .id("btn-download")
                    .px_4()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(ACCENT_BLUE))
                    .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(0xFFFFFF))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_download(info_clone.clone(), fresh, cx);
                    }))
                    .child(label)
            }

            SetupState::Downloading { .. } => div()
                .id("btn-downloading")
                .px_4()
                .py_2()
                .rounded_md()
                .bg(rgb(BG_SUBTLE))
                .text_sm()
                .text_color(rgb(TEXT_MUTED))
                .child("Instalando..."),

            SetupState::ReadyToApply { info } => {
                let info_clone = info.clone();
                div()
                    .id("btn-apply")
                    .px_4()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(ACCENT_GREEN))
                    .hover(|s| s.opacity(0.9))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(0x0B0D12))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_update(info_clone.clone(), cx);
                    }))
                    .child("Aplicar y reiniciar")
            }

            SetupState::Installed {
                launch_target: Some(target),
                launched_installer: false,
                ..
            } => {
                let target_clone = target.clone();
                let label = format!("Abrir {}", self.config.product.app_name);
                div()
                    .id("btn-launch")
                    .px_4()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(ACCENT_GREEN))
                    .hover(|s| s.opacity(0.9))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(0x0B0D12))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_installed_app(target_clone.clone(), cx);
                    }))
                    .child(label)
            }

            SetupState::Installed { .. }
            | SetupState::UpToDate { .. }
            | SetupState::FeedEmpty => div()
                .id("btn-recheck")
                .px_4()
                .py_2()
                .rounded_md()
                .bg(rgb(ACCENT_BLUE))
                .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                .cursor_pointer()
                .text_sm()
                .text_color(rgb(0xFFFFFF))
                .on_click(cx.listener(|this, _, _, cx| this.start_check(cx)))
                .child("Comprobar de nuevo"),

            SetupState::Error(_) => div()
                .id("btn-retry")
                .px_4()
                .py_2()
                .rounded_md()
                .bg(rgb(ACCENT_BLUE))
                .hover(|s| s.bg(rgb(ACCENT_BLUE_HOVER)))
                .cursor_pointer()
                .text_sm()
                .text_color(rgb(0xFFFFFF))
                .on_click(cx.listener(|this, _, _, cx| this.start_check(cx)))
                .child("Reintentar"),
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .pt_3()
            .border_t_1()
            .border_color(rgb(BORDER_SUBTLE))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(TEXT_MUTED))
                    .child(format!(
                        "{} · v{}",
                        self.config.product.author,
                        env!("CARGO_PKG_VERSION")
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("btn-close")
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(BG_SUBTLE))
                            .border_1()
                            .border_color(rgb(BORDER_SUBTLE))
                            .hover(|s| s.bg(rgb(0x222A3D)))
                            .cursor_pointer()
                            .text_sm()
                            .text_color(rgb(TEXT_SECONDARY))
                            .on_click(cx.listener(|_, _, _, cx| cx.quit()))
                            .child("Cerrar"),
                    )
                    .child(primary_button),
            )
    }
}

impl Render for SetupWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(BG_WINDOW))
            .p_5()
            .flex()
            .flex_col()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .p_5()
                    .rounded_xl()
                    .bg(rgb(BG_CARD))
                    .border_1()
                    .border_color(rgb(BORDER_SUBTLE))
                    .child(self.render_header())
                    .child(self.render_metadata_grid(cx))
                    .child(self.render_status_panel()),
            )
            .child(self.render_footer(cx))
    }
}

fn render_progress_bar(percent: i16, indeterminate_style: bool) -> impl IntoElement {
    let ratio = (percent.clamp(0, 100) as f32) / 100.0;
    let fill_color = if indeterminate_style {
        0x60A5FA
    } else {
        ACCENT_BLUE
    };

    div()
        .w_full()
        .h(px(8.0))
        .rounded_full()
        .bg(rgb(BG_WINDOW))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui::relative(ratio.max(0.04)))
                .rounded_full()
                .bg(rgb(fill_color)),
        )
}

/// Arranca la ventana principal de GPUI.
pub fn run_gui(config: AppConfig) {
    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(640.0), px(460.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };

        let cfg = config.clone();
        cx.open_window(options, move |_, cx| cx.new(|_| SetupWindow::new(cfg)))
            .detach_and_log_err(cx);
        cx.activate(true);
    });
}
