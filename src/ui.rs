use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use gpui::{
    App, Bounds, Context, ObjectFit, SharedString, Task, Window, WindowBounds, WindowOptions, div,
    img, linear_color_stop, linear_gradient, prelude::*, px, rgb, rgba, size,
};
use gpui_platform::application;
use velopack::UpdateInfo;

use crate::config::{AppConfig, BASE_CHANNELS, base_channel_name, format_bytes};
use crate::scene::Scene;
use crate::theme::Palette;
use crate::updater::{CheckOutcome, DownloadOutcome, InstallMode, SetupEngine, launch_target};
use crate::visual::{self, Frame, icon};

const HERO_PHASE_OFFSET: f32 = 66.0;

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
/// En `TFLClient` usa el modo **Dark Pixel** oficial con la escena Eldervale animada.
pub struct SetupWindow {
    config: AppConfig,
    palette: Palette,
    mode: InstallMode,
    state: SetupState,
    scene: Option<Scene>,
    _poll_task: Option<Task<()>>,
    _scene_task: Option<Task<()>>,
}

impl SetupWindow {
    pub fn new(config: AppConfig, cx: &mut Context<Self>) -> Self {
        let palette = Palette::for_app_id(&config.product.app_id);
        let engine = SetupEngine::new(config.clone());
        let mode = engine.mode();
        let scene = palette.pixel.then(|| Scene::new(HERO_PHASE_OFFSET));

        let scene_task = if palette.pixel {
            Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(85))
                        .await;
                    let ok = this.update(cx, |view, cx| {
                        if let Some(scene) = &mut view.scene {
                            scene.render_next(HERO_PHASE_OFFSET);
                            cx.notify();
                        }
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            }))
        } else {
            None
        };

        Self {
            config,
            palette,
            mode,
            state: SetupState::Idle,
            scene,
            _poll_task: None,
            _scene_task: scene_task,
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

    fn status_badge(&self) -> (&'static str, u32, u32) {
        let p = self.palette;
        match &self.state {
            SetupState::Idle => ("LISTO", p.panel, p.secondary),
            SetupState::Checking => ("BUSCANDO", 0x152542, p.accent),
            SetupState::Available { .. } => ("DISPONIBLE", 0x152542, p.accent),
            SetupState::Downloading { .. } => ("INSTALANDO", 0x152542, p.accent),
            SetupState::ReadyToApply { .. } => ("LISTO", p.success_bg, p.success),
            SetupState::Installed { .. } => ("INSTALADO", p.success_bg, p.success),
            SetupState::UpToDate { .. } => ("AL DÍA", p.success_bg, p.success),
            SetupState::FeedEmpty => ("SIN RELEASE", p.warning_bg, p.warning),
            SetupState::Error(_) => ("ERROR", p.error_bg, p.error),
        }
    }

    fn render_hero(&self) -> impl IntoElement {
        let p = self.palette;
        let (badge_label, badge_bg, badge_fg) = self.status_badge();
        let mode_pill = match &self.mode {
            InstallMode::Install => "INSTALADOR",
            InstallMode::Update { .. } => "ACTUALIZADOR",
        };

        let title_font: SharedString = if p.pixel { "Nunito" } else { "Inter" }.into();
        let pixel_font: SharedString = "Monocraft".into();

        div()
            .relative()
            .w_full()
            .h(px(192.))
            .overflow_hidden()
            .border_b_1()
            .border_color(rgb(p.frame.edge))
            // Escena pixel-art animada de Eldervale en modo Pixel.
            .when_some(self.scene.as_ref(), |el, scene| {
                el.child(
                    img(scene.image.clone())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when(self.scene.is_none(), |el| el.bg(rgb(p.workspace)))
            // Velo oscuro inferior para máxima legibilidad del título.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(rgba(0x0a0d1560), 0.0),
                        linear_color_stop(rgba(0x0a0d15e8), 1.0),
                    )),
            )
            // Contenido superpuesto.
            .child(
                div()
                    .relative()
                    .size_full()
                    .p_5()
                    .flex()
                    .flex_col()
                    .justify_between()
                    // Fila superior: etiqueta de modo y badge de estado.
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                p.surface_outlined(0x0b101b, p.frame.edge, false)
                                    .px_2p5()
                                    .py_1()
                                    .text_size(px(10.))
                                    .font_family(if p.pixel {
                                        pixel_font.clone()
                                    } else {
                                        "Inter".into()
                                    })
                                    .text_color(rgb(p.secondary))
                                    .child(mode_pill),
                            )
                            .child(
                                p.surface_outlined(badge_bg, badge_fg, false)
                                    .px_2p5()
                                    .py_1()
                                    .text_size(px(10.))
                                    .font_family(if p.pixel {
                                        pixel_font.clone()
                                    } else {
                                        "Inter".into()
                                    })
                                    .text_color(rgb(badge_fg))
                                    .child(badge_label),
                            ),
                    )
                    // Fila inferior: logo oficial de 4 rombos + título.
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3p5()
                            .child(
                                p.key(p.elevated, p.frame)
                                    .size(px(52.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon("logo", 28., p.text)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .font_family(title_font)
                                            .text_size(px(26.))
                                            .text_color(rgb(p.text))
                                            .child(format!("{} Setup", self.config.product.app_name)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(p.secondary))
                                            .child(if p.pixel {
                                                "TFLives Studio · Modo Pixel · Velopack"
                                            } else {
                                                "Instalador y actualizador oficial · Velopack"
                                            }),
                                    ),
                            ),
                    ),
            )
    }

    fn render_top_cards(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let is_busy = self.is_busy();
        let active_base = base_channel_name(&self.config.channel).to_string();
        let mode_text = match &self.mode {
            InstallMode::Install => "Instalación limpia".to_string(),
            InstallMode::Update { current_version } => format!("Actual: v{current_version}"),
        };
        let pre_tag = if self.config.effective_include_prereleases() {
            " · pre-release"
        } else {
            ""
        };

        let channel_keys = BASE_CHANNELS.iter().map(|&ch| {
            let selected = active_base == ch;
            let ch_owned = ch.to_string();
            let frame = if selected {
                Frame {
                    edge: p.frame.edge,
                    high: 0x7cb0ff,
                    low: 0x1d4ed8,
                }
            } else {
                p.frame
            };
            p.key(if selected { p.accent } else { p.elevated }, frame)
                .id(SharedString::from(format!("channel-{ch}")))
                .px_3()
                .py_1()
                .text_size(px(11.))
                .text_color(rgb(if selected { p.accent_fg } else { p.secondary }))
                .when(!is_busy, |el| {
                    el.cursor_pointer().hover(|s| s.opacity(0.92))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_channel(&ch_owned, cx);
                }))
                .child(ch)
        });

        div()
            .flex()
            .gap_3()
            // Tarjeta izquierda: App y modo.
            .child(
                p.surface(p.panel, false)
                    .flex_1()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(10.))
                            .text_color(rgb(p.muted))
                            .child(icon("layers", 13., p.muted))
                            .child("ENTORNO DETECTADO"),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(rgb(p.text))
                            .child(mode_text),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(p.secondary))
                            .child(format!(
                                "{} · {}",
                                self.config.product.app_id, self.config.product.main_exe
                            )),
                    ),
            )
            // Tarjeta derecha: Canal Velopack con teclas biseladas.
            .child(
                p.surface(p.panel, false)
                    .flex_1()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_size(px(10.))
                                    .text_color(rgb(p.muted))
                                    .child(icon("hard-drive", 13., p.muted))
                                    .child("CANAL DE RELEASES"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(p.accent))
                                    .child(format!("{}{}", self.config.channel, pre_tag)),
                            ),
                    )
                    .child(div().flex().gap_1p5().children(channel_keys)),
            )
    }

    fn render_paths_strip(&self) -> impl IntoElement {
        let p = self.palette;
        p.surface(p.input, false)
            .px_3()
            .py_2p5()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.))
                    .text_color(rgb(p.muted))
                    .child(icon("globe", 13., p.muted))
                    .child(format!("Fuente: {}", self.config.source)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.))
                    .text_color(rgb(p.muted))
                    .child(icon("folder", 13., p.muted))
                    .child(format!("Destino: {}", self.config.install_dir.display())),
            )
    }

    fn render_status_panel(&self) -> impl IntoElement {
        let p = self.palette;
        match &self.state {
            SetupState::Idle => p
                .surface(p.panel, false)
                .p_4()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    p.key(p.elevated, p.frame)
                        .size(px(36.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("search", 16., p.accent)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(p.text))
                                .child("Todo listo para comprobar versiones"),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(p.secondary))
                                .child(format!(
                                    "Pulsa «Buscar versión» para consultar el canal «{}» en Velopack.",
                                    self.config.channel
                                )),
                        ),
                ),

            SetupState::Checking => p
                .surface(p.panel, false)
                .p_4()
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(13.))
                        .text_color(rgb(p.text))
                        .child(icon("history", 15., p.accent))
                        .child("Consultando feed de Velopack..."),
                )
                .child(visual::progress_bar(
                    p.pixel,
                    38,
                    p.accent,
                    p.input,
                    p.frame.edge,
                )),

            SetupState::Available {
                info,
                is_fresh_install,
            } => {
                let asset = &info.TargetFullRelease;
                let heading = if *is_fresh_install {
                    format!("Versión lista para instalar: v{}", asset.Version)
                } else {
                    format!("Actualización disponible: v{}", asset.Version)
                };
                let notes = if asset.NotesMarkdown.trim().is_empty() {
                    format!("Paquete: {} ({})", asset.FileName, format_bytes(asset.Size))
                } else {
                    asset.NotesMarkdown.trim().chars().take(160).collect()
                };

                p.surface_outlined(0x142038, p.accent, false)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(px(13.))
                                    .text_color(rgb(p.text))
                                    .child(icon("download", 15., p.accent))
                                    .child(heading),
                            )
                            .child(
                                div()
                                    .font_family("Monocraft")
                                    .text_size(px(11.))
                                    .text_color(rgb(p.accent))
                                    .child(format_bytes(asset.Size)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(p.secondary))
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
                p.surface(p.panel, false)
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .text_size(px(13.))
                                    .text_color(rgb(p.text))
                                    .child(icon("download", 15., p.accent))
                                    .child(format!(
                                        "{action_label} v{}...",
                                        info.TargetFullRelease.Version
                                    )),
                            )
                            .child(
                                div()
                                    .font_family("Monocraft")
                                    .text_size(px(12.))
                                    .text_color(rgb(p.accent))
                                    .child(format!("{pct}%")),
                            ),
                    )
                    .child(visual::progress_bar(
                        p.pixel,
                        pct,
                        p.accent,
                        p.input,
                        p.frame.edge,
                    ))
            }

            SetupState::ReadyToApply { info } => p
                .surface_outlined(p.success_bg, p.success, false)
                .p_4()
                .flex()
                .items_center()
                .gap_3()
                .child(icon("check", 18., p.success))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(p.success))
                                .child(format!(
                                    "Actualización v{} descargada y verificada",
                                    info.TargetFullRelease.Version
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(p.secondary))
                                .child("Pulsa «Aplicar y reiniciar» para completar la actualización."),
                        ),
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
                    "Sigue los pasos del asistente nativo para terminar.".to_string()
                } else {
                    format!("Ubicación: {}", install_dir.display())
                };
                p.surface_outlined(p.success_bg, p.success, false)
                    .p_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(icon("check", 18., p.success))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().text_size(px(13.)).text_color(rgb(p.success)).child(title))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(p.secondary))
                                    .child(detail),
                            ),
                    )
            }

            SetupState::UpToDate { current_version } => p
                .surface_outlined(p.success_bg, p.success, false)
                .p_4()
                .flex()
                .items_center()
                .gap_3()
                .child(icon("check", 18., p.success))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(p.success))
                                .child("Estás en la última versión"),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(p.secondary))
                                .child(format!(
                                    "{} v{current_version} ya está actualizado.",
                                    self.config.product.app_name
                                )),
                        ),
                ),

            SetupState::FeedEmpty => p
                .surface_outlined(p.warning_bg, p.warning, false)
                .p_4()
                .flex()
                .items_center()
                .gap_3()
                .child(icon("info", 18., p.warning))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(p.warning))
                                .child("No hay paquetes disponibles"),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(p.secondary))
                                .child(format!(
                                    "El canal «{}» no contiene ningún paquete Full todavía.",
                                    self.config.channel
                                )),
                        ),
                ),

            SetupState::Error(msg) => p
                .surface_outlined(p.error_bg, p.error, false)
                .p_4()
                .flex()
                .items_center()
                .gap_3()
                .child(icon("alert", 18., p.error))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(p.error))
                                .child("No se pudo completar la operación"),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(p.secondary))
                                .child(msg.clone()),
                        ),
                ),
        }
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;

        let primary_key = |id: &'static str, label: String, icon_name: &'static str, enabled: bool| {
            p.key(
                if enabled { p.play_bg } else { p.elevated },
                if enabled { p.play_frame } else { p.frame },
            )
            .id(id)
            .px_5()
            .py_2p5()
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(13.))
            .text_color(rgb(if enabled { p.accent_fg } else { p.muted }))
            .when(enabled, |el| {
                el.cursor_pointer().hover(|s| s.bg(rgb(p.play_hover)).opacity(0.96))
            })
            .child(icon(
                icon_name,
                14.,
                if enabled { p.accent_fg } else { p.muted },
            ))
            .child(label)
        };

        let primary_button = match &self.state {
            SetupState::Idle => primary_key("btn-check", "Buscar versión".into(), "search", true)
                .on_click(cx.listener(|this, _, _, cx| this.start_check(cx))),

            SetupState::Checking => {
                primary_key("btn-checking", "Buscando...".into(), "history", false)
            }

            SetupState::Available {
                info,
                is_fresh_install,
            } => {
                let info_clone = info.clone();
                let fresh = *is_fresh_install;
                let label = if fresh {
                    "Instalar ahora".to_string()
                } else {
                    "Descargar actualización".to_string()
                };
                primary_key("btn-download", label, "download", true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.start_download(info_clone.clone(), fresh, cx);
                    },
                ))
            }

            SetupState::Downloading { .. } => {
                primary_key("btn-downloading", "Instalando...".into(), "download", false)
            }

            SetupState::ReadyToApply { info } => {
                let info_clone = info.clone();
                primary_key("btn-apply", "Aplicar y reiniciar".into(), "play", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.apply_update(info_clone.clone(), cx);
                    }),
                )
            }

            SetupState::Installed {
                launch_target: Some(target),
                launched_installer: false,
                ..
            } => {
                let target_clone = target.clone();
                let label = format!("Abrir {}", self.config.product.app_name);
                primary_key("btn-launch", label, "play", true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.open_installed_app(target_clone.clone(), cx);
                    },
                ))
            }

            SetupState::Installed { .. }
            | SetupState::UpToDate { .. }
            | SetupState::FeedEmpty => {
                primary_key("btn-recheck", "Comprobar de nuevo".into(), "search", true)
                    .on_click(cx.listener(|this, _, _, cx| this.start_check(cx)))
            }

            SetupState::Error(_) => primary_key("btn-retry", "Reintentar".into(), "history", true)
                .on_click(cx.listener(|this, _, _, cx| this.start_check(cx))),
        };

        div()
            .w_full()
            .bg(rgb(p.input))
            .border_t_1()
            .border_color(rgb(p.frame.edge))
            .px_5()
            .py_3p5()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("logo", 14., p.muted))
                    .child(
                        div()
                            .font_family("Monocraft")
                            .text_size(px(10.))
                            .text_color(rgb(p.muted))
                            .child(format!(
                                "{} · v{}",
                                self.config.product.author,
                                env!("CARGO_PKG_VERSION")
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        p.key(p.elevated, p.frame)
                            .id("btn-close")
                            .px_4()
                            .py_2p5()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .text_size(px(12.))
                            .text_color(rgb(p.secondary))
                            .on_click(cx.listener(|_, _, _, cx| cx.quit()))
                            .child(icon("x", 13., p.secondary))
                            .child("Cerrar"),
                    )
                    .child(primary_button),
            )
    }
}

impl Render for SetupWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .size_full()
            .bg(rgb(p.workspace))
            .font_family("Inter")
            .flex()
            .flex_col()
            .justify_between()
            .child(self.render_hero())
            .child(
                div()
                    .flex_1()
                    .p_5()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_3()
                    .child(self.render_top_cards(cx))
                    .child(self.render_paths_strip())
                    .child(self.render_status_panel()),
            )
            .child(self.render_footer(cx))
    }
}

/// Arranca la ventana principal de GPUI cargando fuentes oficiales y assets SVG.
pub fn run_gui(config: AppConfig) {
    application()
        .with_assets(visual::Assets)
        .run(move |cx: &mut App| {
            for font in [
                include_bytes!("../assets/Monocraft.ttf").as_slice(),
                include_bytes!("../assets/inter-400.ttf").as_slice(),
                include_bytes!("../assets/inter-600.ttf").as_slice(),
                include_bytes!("../assets/inter-700.ttf").as_slice(),
                include_bytes!("../assets/nunito-600.ttf").as_slice(),
                include_bytes!("../assets/nunito-700.ttf").as_slice(),
            ] {
                let _ = cx.text_system().add_fonts(vec![Cow::Borrowed(font)]);
            }

            let bounds = Bounds::centered(None, size(px(760.0), px(520.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };

            let cfg = config.clone();
            cx.open_window(options, move |_, cx| {
                cx.new(|cx| SetupWindow::new(cfg, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
