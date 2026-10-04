use bridge::{
    handle::BackendHandle,
    install::{ContentDownload, ContentInstall, ContentInstallFile, ContentInstallPath, InstallTarget},
};
use futures::AsyncReadExt;
use gpui::prelude::*;
use gpui::*;
use gpui_component::{
    ActiveTheme, StyledExt, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    skeleton::Skeleton,
    v_flex,
};
use schema::content::ContentSource;

use crate::{
    entity::DataEntities,
    icon::PandoraIcon,
    integrity_api::{self, GitHubEntry},
    pages::page::Page,
};

pub struct IntegrityModpacksPage {
    backend_handle: BackendHandle,
    entries: Option<Vec<GitHubEntry>>,
    error: Option<SharedString>,
    _load_task: Task<()>,
    _download_task: Task<()>,
}

impl IntegrityModpacksPage {
    pub fn new(data: &DataEntities, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            backend_handle: data.backend_handle.clone(),
            entries: None,
            error: None,
            _load_task: Task::ready(()),
            _download_task: Task::ready(()),
        };
        page.reload(cx);
        page
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.entries = None;
        let client = cx.http_client();
        self._load_task = cx.spawn(async move |page, cx| {
            let result = integrity_api::fetch_modpack_files(client).await;
            let _ = page.update(cx, |page, cx| {
                match result {
                    Ok(entries) => page.entries = Some(entries),
                    Err(error) => page.error = Some(SharedString::new(error.to_string())),
                }
                cx.notify();
            });
        });
    }

    fn install_entry(&mut self, entry: GitHubEntry, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = entry.download_url.clone() else {
            window.push_notification(
                gpui_component::notification::Notification::new()
                    .autohide(false)
                    .with_type(gpui_component::notification::NotificationType::Error)
                    .title(format!("No download link for {}", entry.name)),
                cx,
            );
            return;
        };

        let client = cx.http_client();
        let name = entry.name;
        let backend_handle = self.backend_handle.clone();
        let page_entity = cx.entity();
        self._download_task = window.spawn(cx, async move |cx| {
            let result = async {
                let mut response = client.get(&url, ().into(), true).await.map_err(|e| anyhow::anyhow!(e))?;
                if !response.status().is_success() {
                    anyhow::bail!("Download failed with status {}", response.status());
                }
                let mut bytes = Vec::new();
                response.body_mut().read_to_end(&mut bytes).await?;
                let path = std::env::temp_dir().join(format!(
                    "integrity-modpack-{}-{index}.mrpack",
                    uuid::Uuid::new_v4()
                ));
                std::fs::write(&path, &bytes)?;
                Ok::<_, anyhow::Error>(path)
            }
            .await;

            match result {
                Ok(path) => {
                    let instance_name = std::path::Path::new(&name)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or(&name);
                    let content = ContentInstall {
                        target: InstallTarget::NewInstance {
                            name: Some(std::sync::Arc::from(instance_name)),
                        },
                        loader_hint: schema::loader::Loader::Unknown,
                        version_hint: None,
                        files: std::sync::Arc::from([ContentInstallFile {
                            replace_old: None,
                            path: ContentInstallPath::Automatic,
                            download: ContentDownload::File { path },
                            content_source: ContentSource::Manual,
                        }]),
                    };
                    let _ = page_entity.update_in(cx, |_, window, cx| {
                        crate::root::start_install(content, &backend_handle, window, cx);
                    });
                }
                Err(error) => {
                    let _ = page_entity.update_in(cx, |_, window, cx| {
                        window.push_notification(
                            gpui_component::notification::Notification::new()
                                .autohide(false)
                                .with_type(gpui_component::notification::NotificationType::Error)
                                .title(format!("Unable to install {name}: {error}")),
                            cx,
                        );
                    });
                }
            }
        });
    }
}

impl Page for IntegrityModpacksPage {
    fn controls(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("refresh-integrity-modpacks")
            .outline()
            .icon(PandoraIcon::RefreshCcw)
            .label("Refresh")
            .on_click(cx.listener(|page, _, _, cx| page.reload(cx)))
    }

    fn scrollable(&self, _cx: &App) -> bool {
        true
    }
}

impl Render for IntegrityModpacksPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let section = v_flex()
            .gap_3()
            .child(div().text_xl().font_semibold().child("Modpacks from GitHub"))
            .child(div().text_sm().text_color(theme.muted_foreground).child(
                "Modpacks are loaded from kevanrafa/Modpackornews. Refresh to check for new packs.",
            ));

        let content = match (&self.entries, &self.error) {
            (Some(entries), _) if entries.is_empty() => div()
                .text_color(theme.muted_foreground)
                .child("No .mrpack files were found in the repository.")
                .into_any_element(),
            (Some(entries), _) => v_flex()
                .gap_2()
                .children(entries.iter().enumerate().map(|(index, entry)| {
                    let entry = entry.clone();
                    let label = format!("{} · {}", entry.name, format_size(entry.size));
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .p_3()
                        .gap_3()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .child(div().flex_1().child(label))
                        .child(
                            Button::new(format!("github-install-{index}"))
                                .success()
                                .icon(PandoraIcon::Download)
                                .label("Download & Install")
                                .on_click(cx.listener(move |page, _, window, cx| {
                                    page.install_entry(entry.clone(), index, window, cx);
                                })),
                        )
                }))
                .into_any_element(),
            (_, Some(error)) => div()
                .text_color(theme.danger)
                .child(format!("Unable to load GitHub modpacks: {error}"))
                .into_any_element(),
            _ => v_flex()
                .gap_4()
                .child(Skeleton::new().w_full().h_12().rounded_lg())
                .child(Skeleton::new().w_full().h_12().rounded_lg())
                .into_any_element(),
        };

        v_flex().p_4().gap_4().child(section).child(content)
    }
}

fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
