use std::path::PathBuf;

use bridge::instance::InstanceStatus;
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, StyledExt, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputState},
    v_flex,
};

use crate::{
    component::progress_bar::ProgressBar,
    icon::PandoraIcon,
    mrpack_export::{self, ExportProgress, ExportReport, ExportSelection},
};

pub fn open_export_modpack_dialog(
    instance_name: String,
    minecraft_dir: PathBuf,
    minecraft_version: String,
    loader: schema::loader::Loader,
    loader_version: Option<String>,
    status: InstanceStatus,
    window: &mut Window,
    cx: &mut App,
) {
    if status != InstanceStatus::NotRunning {
        window.push_notification(
            gpui_component::notification::Notification::new()
                .with_type(gpui_component::notification::NotificationType::Warning)
                .title("Stop this instance before exporting it."),
            cx,
        );
        return;
    }

    let default_name = instance_name.clone();
    let name_input = cx.new(|cx| {
        let mut input = InputState::new(window, cx).placeholder("Modpack name");
        input.set_value(default_name, window, cx);
        input
    });
    let dialog = cx.new(|_| ExportModpackDialog {
        instance_name,
        minecraft_dir,
        minecraft_version,
        loader,
        loader_version,
        name_input,
        output_directory: mrpack_export::default_export_directory(),
        selection: ExportSelection::everything(),
        folder_task: Task::ready(()),
        export_task: Task::ready(()),
        exporting: false,
        error: None,
        progress: None,
        report: None,
    });

    window.open_dialog(cx, move |modal, _, _| {
        modal.title("Export Modrinth Modpack (.mrpack)").child(dialog.clone())
    });
}

struct ExportModpackDialog {
    instance_name: String,
    minecraft_dir: PathBuf,
    minecraft_version: String,
    loader: schema::loader::Loader,
    loader_version: Option<String>,
    name_input: Entity<InputState>,
    output_directory: PathBuf,
    selection: ExportSelection,
    folder_task: Task<()>,
    export_task: Task<()>,
    exporting: bool,
    error: Option<SharedString>,
    progress: Option<ExportProgress>,
    report: Option<ExportReport>,
}

impl ExportModpackDialog {
    fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose where to save the modpack".into()),
        });
        let dialog = cx.entity();
        self.folder_task = window.spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = dialog.update(cx, |dialog, cx| {
                dialog.output_directory = path;
                dialog.error = None;
                cx.notify();
            });
        });
    }

    fn start_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        if !has_content(self.selection) {
            self.error = Some("Choose at least one type of content to export.".into());
            cx.notify();
            return;
        }

        let export_name = self.name_input.read(cx).value().to_string();
        let output_path = match mrpack_export::create_output_path(&self.output_directory, &export_name) {
            Ok(path) => path,
            Err(error) => {
                self.error = Some(error.to_string().into());
                cx.notify();
                return;
            },
        };
        if output_path.exists() {
            self.error = Some("That file already exists. Choose another name or folder.".into());
            cx.notify();
            return;
        }

        let minecraft_dir = self.minecraft_dir.clone();
        let minecraft_version = self.minecraft_version.clone();
        let loader = self.loader;
        let loader_version = self.loader_version.clone();
        let selection = self.selection;
        let dialog = cx.entity();
        let (send, receive) = tokio::sync::oneshot::channel();
        let (progress_send, mut progress_receive) = tokio::sync::mpsc::unbounded_channel();
        let client = cx.http_client();

        self.exporting = true;
        self.error = None;
        self.report = None;
        self.progress = Some(ExportProgress {
            amount: 0.0,
            message: "Starting export…".to_owned(),
        });
        cx.notify();

        cx.background_executor()
            .spawn(async move {
                let result = mrpack_export::export_instance(
                    client,
                    &export_name,
                    &minecraft_version,
                    loader,
                    loader_version.as_deref(),
                    &minecraft_dir,
                    &output_path,
                    selection,
                    |progress| {
                        let _ = progress_send.send(progress);
                    },
                )
                .await;
                let _ = send.send(result);
            })
            .detach();

        self.export_task = window.spawn(cx, async move |cx| {
            while let Some(progress) = progress_receive.recv().await {
                let _ = dialog.update(cx, |dialog, cx| {
                    dialog.progress = Some(progress);
                    cx.notify();
                });
            }
            let result = receive.await;
            let _ = dialog.update_in(cx, |dialog, window, cx| {
                dialog.exporting = false;
                match result {
                    Ok(Ok(report)) => {
                        dialog.progress = Some(ExportProgress {
                            amount: 1.0,
                            message: "Export complete".to_owned(),
                        });
                        window.push_notification(
                            gpui_component::notification::Notification::new()
                                .with_type(gpui_component::notification::NotificationType::Success)
                                .title("Modpack exported successfully"),
                            cx,
                        );
                        dialog.report = Some(report);
                    },
                    Ok(Err(error)) => dialog.error = Some(error.to_string().into()),
                    Err(_) => dialog.error = Some("Modpack export was interrupted.".into()),
                }
                cx.notify();
            });
        });
    }
}

impl Render for ExportModpackDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (muted_foreground, danger) = {
            let theme = cx.theme();
            (theme.muted_foreground, theme.danger)
        };
        let selection = self.selection;
        let directory = self.output_directory.to_string_lossy().to_string();
        let report = self.report.as_ref().map(|report| {
            let mut result = v_flex()
                .w_full()
                .gap_2()
                .child(div().text_sm().font_semibold().child("Export finished"))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_foreground)
                        .child(format!("Saved to {}", report.path.display())),
                )
                .child(
                    div()
                        .text_sm()
                        .font_semibold()
                        .child(format!("Found on Modrinth ({})", report.found_on_modrinth.len())),
                );
            for file in &report.found_on_modrinth {
                result = result.child(div().text_xs().text_color(muted_foreground).child(file.clone()));
            }
            result = result.child(
                div()
                    .text_sm()
                    .font_semibold()
                    .child(format!("Not found on Modrinth (bundled locally: {})", report.not_found_on_modrinth.len())),
            );
            for file in &report.not_found_on_modrinth {
                result = result.child(div().text_xs().text_color(muted_foreground).child(file.clone()));
            }
            for warning in &report.lookup_warnings {
                result = result.child(div().text_xs().text_color(danger).child(warning.clone()));
            }
            result
        });

        if let Some(report) = report {
            return v_flex().w_full().gap_3().child(report).child(
                h_flex().w_full().justify_end().child(
                    Button::new("export-finished-close")
                        .success()
                        .label("Done")
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            );
        }

        let mut content = v_flex()
            .w_full()
            .gap_3()
            .child(div().text_sm().text_color(muted_foreground).child(format!(
                "Create a Modrinth pack from {}. Save files and personal game settings are never included.",
                self.instance_name
            )))
            .child(div().text_sm().font_semibold().child("Export name"))
            .child(Input::new(&self.name_input))
            .child(div().text_sm().font_semibold().child("Save folder"))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(div().min_w_0().flex_1().text_sm().text_ellipsis().child(directory))
                    .child(
                        Button::new("export-choose-folder")
                            .outline()
                            .icon(PandoraIcon::FolderOpen)
                            .label("Choose Folder")
                            .on_click(cx.listener(|dialog, _, window, cx| dialog.choose_folder(window, cx))),
                    ),
            )
            .child(div().text_sm().font_semibold().child("Content to include"))
            .child(
                h_flex()
                    .gap_2()
                    .child(preset_button(
                        "preset-mods",
                        "Mods only",
                        ExportSelection {
                            mods: true,
                            ..Default::default()
                        },
                        cx,
                    ))
                    .child(preset_button(
                        "preset-mods-config",
                        "Mods + Config",
                        ExportSelection {
                            mods: true,
                            config: true,
                            ..Default::default()
                        },
                        cx,
                    ))
                    .child(preset_button("preset-everything", "Everything", ExportSelection::everything(), cx)),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(selection_checkbox("export-mods", "Mods", selection.mods, |s, v| s.mods = v, cx))
                    .child(selection_checkbox(
                        "export-config",
                        "Config and default configs",
                        selection.config,
                        |s, v| s.config = v,
                        cx,
                    ))
                    .child(selection_checkbox(
                        "export-resourcepacks",
                        "Resource packs",
                        selection.resource_packs,
                        |s, v| s.resource_packs = v,
                        cx,
                    ))
                    .child(selection_checkbox(
                        "export-shaders",
                        "Shader packs",
                        selection.shaders,
                        |s, v| s.shaders = v,
                        cx,
                    ))
                    .child(selection_checkbox(
                        "export-other",
                        "Other modpack data (KubeJS, scripts, datapacks, etc.)",
                        selection.other,
                        |s, v| s.other = v,
                        cx,
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted_foreground)
                    .child("World saves, screenshots, logs, accounts, and device-specific settings are excluded."),
            );

        if let Some(progress) = &self.progress {
            let mut bar = ProgressBar::new();
            bar.amount = progress.amount.clamp(0.0, 1.0);
            content = content.child(div().text_sm().child(progress.message.clone())).child(bar);
        }

        if let Some(error) = self.error.clone() {
            content = content.child(div().text_sm().text_color(danger).child(error));
        }

        content.child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("export-cancel")
                        .outline()
                        .label("Cancel")
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    Button::new("export-create")
                        .success()
                        .icon(PandoraIcon::Download)
                        .label(if self.exporting {
                            "Exporting…"
                        } else {
                            "Export .mrpack"
                        })
                        .disabled(self.exporting || !has_content(self.selection))
                        .on_click(cx.listener(|dialog, _, window, cx| dialog.start_export(window, cx))),
                ),
        )
    }
}

fn preset_button(
    id: &'static str,
    label: &'static str,
    selection: ExportSelection,
    cx: &mut Context<ExportModpackDialog>,
) -> impl IntoElement {
    Button::new(id).outline().label(label).on_click(cx.listener(move |dialog, _, _, cx| {
        dialog.selection = selection;
        dialog.error = None;
        cx.notify();
    }))
}

fn selection_checkbox(
    id: &'static str,
    label: &'static str,
    checked: bool,
    update: impl Fn(&mut ExportSelection, bool) + Copy + 'static,
    cx: &mut Context<ExportModpackDialog>,
) -> impl IntoElement {
    Checkbox::new(id)
        .label(label)
        .checked(checked)
        .on_click(cx.listener(move |dialog, value, _, cx| {
            update(&mut dialog.selection, *value);
            dialog.error = None;
            cx.notify();
        }))
}

fn has_content(selection: ExportSelection) -> bool {
    selection.mods || selection.config || selection.resource_packs || selection.shaders || selection.other
}
