// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Export and import of profiles: the file dialogs of Windows, reading and
//! writing the file off the GPUI thread, and the dialog about names that
//! are taken.

use std::path::{Path, PathBuf};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, StatefulInteractiveElement as _, Styled as _, div, px,
};
use netmorph_core::exchange::{self, Decision};
use netmorph_i18n::tr;
use netmorph_ui::decision_labels;

use super::MainView;

/// Indentation of a conflict inside a group, in logical pixels.
const INDENT: f32 = 16.;

/// Extension of an export of profiles, added if the user gives none.
pub(super) const EXTENSION: &str = "json";

/// The folder the file dialog of an export opens in: the documents of the
/// user, else the home folder.
fn start_folder() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let documents = home.join(tr!("exchange.documents"));
    if documents.is_dir() { documents } else { home }
}

/// The path with the extension of an export, if it has none.
fn with_extension(path: PathBuf, extension: &str) -> PathBuf {
    if path.extension().is_some() {
        path
    } else {
        path.with_extension(extension)
    }
}

/// The name of the file for messages.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

impl MainView {
    /// Asks where to save an export and writes it there. The dialog
    /// suggests `suggested_name`; a name without extension gets `extension`.
    pub(super) fn export_to_file(
        &mut self,
        text: String,
        done: String,
        suggested_name: &str,
        extension: &'static str,
        cx: &mut Context<Self>,
    ) {
        let folder = self.exchange_folder.clone().unwrap_or_else(start_folder);
        let chosen = cx.prompt_for_new_path(&folder, Some(suggested_name));
        cx.spawn(async move |this, cx| {
            let result = match chosen.await {
                // The user chose no file.
                Err(_) | Ok(Ok(None)) => return,
                Ok(Err(error)) => Err(error.to_string()),
                Ok(Ok(Some(path))) => {
                    let path = with_extension(path, extension);
                    cx.background_executor()
                        .spawn(async move {
                            // The dialog of Windows asked before replacing.
                            exchange::write_file(&path, &text, true)
                                .map(|()| path)
                                .map_err(|error| error.to_string())
                        })
                        .await
                }
            };
            let _ = this.update(cx, |view, cx| {
                if let Ok(path) = &result {
                    view.exchange_folder = path.parent().map(Path::to_path_buf);
                }
                // The name first: the status line cuts a long path off.
                let place = result.map(|path| match path.parent() {
                    Some(folder) => tr!(
                        "exchange.file-in-folder",
                        path = file_name(&path),
                        folder = folder.display()
                    ),
                    None => path.display().to_string(),
                });
                view.state.export_written(&done, place);
                view.flush(cx);
            });
        })
        .detach();
    }

    /// Asks for the file of an export and reads it.
    pub(super) fn import_from_file(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("common.import").into()),
        });
        cx.spawn(async move |this, cx| {
            let (name, result) = match chosen.await {
                // The user chose no file.
                Err(_) | Ok(Ok(None)) => return,
                Ok(Err(error)) => (String::new(), Err(error.to_string())),
                Ok(Ok(Some(paths))) => {
                    let Some(path) = paths.into_iter().next() else {
                        return;
                    };
                    let name = file_name(&path);
                    let result = cx
                        .background_executor()
                        .spawn(async move { exchange::read_file(&path) })
                        .await;
                    (name, result)
                }
            };
            let _ = this.update(cx, |view, cx| {
                view.state.import_read(&name, result);
                view.flush(cx);
            });
        })
        .detach();
    }

    /// The dialog about the names of an import that are taken.
    pub(super) fn render_import(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.state.import_dialog()?;
        let theme = cx.theme().clone();
        let choice = |id: (&'static str, usize), label: &'static str, selected: bool| {
            let button = Button::new(id).xsmall().label(label);
            if selected {
                button.primary()
            } else {
                button.outline()
            }
        };

        let common = dialog.common_decision();
        let for_all = h_flex()
            .gap_1()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(tr!("exchange.for-all")),
            )
            .children(
                [
                    (Decision::Replace, tr!("exchange.replace-or-merge")),
                    (Decision::KeepBoth, tr!("common.keep-both")),
                    (Decision::Skip, tr!("common.skip")),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (decision, label))| {
                    choice(("import-all", index), label, common == Some(decision)).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.state.set_import_decisions(decision);
                            cx.notify();
                        }),
                    )
                }),
            );

        let rows: Vec<AnyElement> = dialog
            .rows()
            .into_iter()
            .map(|row| {
                let index = row.index;
                let kind = if row.is_group {
                    tr!("common.group")
                } else {
                    tr!("common.profile")
                };
                h_flex()
                    .w_full()
                    .gap_1()
                    .py_1()
                    .pl(px(INDENT * row.depth as f32))
                    .items_center()
                    // Inside a group that is not merged nothing is decided.
                    .when(!row.counts, |line| line.opacity(0.4))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(format!("{kind} \"{}\"", row.name)))
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(if row.central {
                                        tr!("exchange.provided-centrally", place = row.place)
                                    } else {
                                        row.place.clone()
                                    }),
                            ),
                    )
                    .children(decision_labels(row.is_group).into_iter().enumerate().map(
                        |(button, (decision, label))| {
                            choice(
                                ("import-choice", index * 3 + button),
                                label,
                                row.decision == decision,
                            )
                            .disabled(row.central && decision == Decision::Replace)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.state.set_import_decision(index, decision);
                                    cx.notify();
                                },
                            ))
                        },
                    ))
                    .into_any_element()
            })
            .collect();

        Some(
            div()
                .id("import")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui_kit::black().opacity(0.4))
                // The dialog is modal: clicks beside it go nowhere, and neither
                // they nor the pointer reach what lies below it.
                .occlude()
                .on_click(|_, _, _| {})
                .child(
                    v_flex()
                        .w(px(560.))
                        .max_h_full()
                        .p_5()
                        .gap_3()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr!("exchange.import-profiles")),
                        )
                        .child(dialog.text())
                        .child(for_all)
                        .child(
                            v_flex()
                                .id("import-conflicts")
                                .max_h(px(320.))
                                .min_h_0()
                                .overflow_y_scroll()
                                .border_t_1()
                                .border_b_1()
                                .border_color(theme.border)
                                .children(rows),
                        )
                        .child(
                            h_flex()
                                .pt_2()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("import-confirm")
                                        .primary()
                                        .label(tr!("common.import"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.confirm_import();
                                            this.flush(cx);
                                        })),
                                )
                                .child(
                                    Button::new("import-cancel")
                                        .ghost()
                                        .label(tr!("common.cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.cancel_import();
                                            this.flush(cx);
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}
