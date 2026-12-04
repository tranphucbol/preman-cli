//! Settings → Command line (record 101): puts the `preman` command this app carries where a
//! terminal finds it, or takes it away again.

use dioxus::prelude::*;
use futures_util::FutureExt;
use protocol::cli::CliView;

use crate::bridge;
use crate::controls::{Button, CopyButton, CopyRead, Tier, Variant};
use crate::model::cli::{CliTone, UPDATED_WITH_APP, cli_headline};
use crate::settings::{PANEL, SettingRow, ViewFailure};

const SNIPPET: &str = "min-w-0 flex-1 rounded-sm border border-line bg-canvas p-1.5 font-mono text-2xs break-words whitespace-pre-wrap text-ink-dim select-text";
const INSTALL_COMMAND: &str = "install_cli";
const UNINSTALL_COMMAND: &str = "uninstall_cli";

#[component]
pub fn CommandLineSection() -> Element {
    let failed = use_context::<ViewFailure>();
    let mut view = use_signal(|| None::<CliView>);
    let mut busy = use_signal(|| false);
    use_future(move || async move {
        match bridge::cli_view().await {
            Ok(current) => view.set(Some(current)),
            Err(error) => failed.fail(error),
        }
    });
    let mut act = move |command: &'static str| {
        busy.set(true);
        spawn(async move {
            match bridge::cli_command(command).await {
                Ok(current) => view.set(Some(current)),
                Err(error) => failed.fail(error),
            }
            busy.set(false);
        });
    };
    let Some(current) = view() else {
        return rsx! {};
    };
    let (headline, tone) = cli_headline(&current);
    let tone_class = match tone {
        CliTone::Plain => "text-ink-dim",
        CliTone::Warning => "text-warn",
    };
    let hint = current
        .path_hint
        .clone()
        .filter(|_| current.installed && !current.on_path);
    rsx! {
        SettingRow { id: "cli-command", title: "preman command",
            div { class: PANEL,
                div { class: "flex flex-col gap-1",
                    div { class: "flex min-h-control flex-wrap items-center gap-2",
                        span {
                            id: "cli-status",
                            class: "min-w-0 text-xs {tone_class}",
                            "data-installed": if current.installed { "true" } else { "false" },
                            "{headline}"
                        }
                        if current.bundled {
                            if current.installed {
                                Button {
                                    id: "cli-uninstall".to_owned(),
                                    variant: Variant::Neutral,
                                    tier: Some(Tier::Chrome),
                                    disabled: busy(),
                                    onclick: move |_| act(UNINSTALL_COMMAND),
                                    "Remove"
                                }
                            } else {
                                Button {
                                    id: "cli-install".to_owned(),
                                    variant: Variant::Primary,
                                    tier: Some(Tier::Chrome),
                                    disabled: busy(),
                                    onclick: move |_| act(INSTALL_COMMAND),
                                    "Install"
                                }
                            }
                        }
                    }
                    if current.bundled {
                        p { class: "text-2xs text-ink-faint", "{UPDATED_WITH_APP}" }
                    }
                }
                if let Some(hint) = hint {
                    PathHintRow { file: hint.file, line: hint.line }
                }
            }
        }
    }
}

/// The one line that puts the command's folder on PATH, and the file it belongs in.
#[component]
fn PathHintRow(file: String, line: String) -> Element {
    let copy: CopyRead = {
        let line = line.clone();
        Callback::new(move |()| {
            let line = line.clone();
            async move { Some(line) }.boxed_local()
        })
    };
    rsx! {
        div { class: "flex flex-col gap-1",
            p { class: "text-xs text-ink-dim",
                "Add this line to "
                span { class: "font-mono", "{file}" }
                ", then open a new terminal:"
            }
            div { class: "flex items-start gap-2",
                pre { id: "cli-path-line", class: SNIPPET, "{line}" }
                CopyButton { label: "Copy line", read: copy }
            }
        }
    }
}
