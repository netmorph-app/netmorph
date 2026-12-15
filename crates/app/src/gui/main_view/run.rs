// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! Side panels of the scripts and programs under "Further settings": the
//! script before and after the changes, programs to stop and programs to
//! start, each with its delay.
//! Design: `docs/workplace.md#scripts-and-programs`.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, IntoElement as _, ParentElement as _, PathPromptOptions, Styled as _,
    Window, div, px,
};
use netmorph_core::programs::{DEFAULT_GRACE_SECONDS, WindowState};
use netmorph_core::script::{DEFAULT_TIMEOUT_SECONDS, ScriptLanguage, ScriptTime};
use netmorph_ui::{RowKey, RunField, RunSetting, TcpipField, TcpipForm};

use super::MainView;

/// Width of a field for seconds, in logical pixels.
const SECONDS_WIDTH: f32 = 84.;

/// Placeholder of a field of the scripts and programs.
pub(super) fn placeholder(field: RunField) -> &'static str {
    match field {
        RunField::Script(_) => "Text of the script",
        RunField::ScriptTimeout(_) => "60",
        RunField::Delay(_) => "0",
        RunField::StartPath(_) => r"C:\Tools\program.exe",
        RunField::StartArguments(_) => "arguments (optional)",
        RunField::StartFolder(_) => "start in folder (optional)",
        RunField::StartWait(_) => "no wait",
        RunField::StopProcess(_) => r"program.exe or C:\Tools\program.exe",
        RunField::StopGrace(_) => "5",
    }
}

/// Kind and key of a field for the ID of its input, see `tcpip_field_id`.
pub(super) fn field_id(field: RunField) -> (usize, RowKey) {
    let time = |time: ScriptTime| match time {
        ScriptTime::Before => 0,
        ScriptTime::After => 1,
    };
    match field {
        RunField::Script(script) => (20, time(script)),
        RunField::ScriptTimeout(script) => (21, time(script)),
        RunField::Delay(setting) => (
            22,
            match setting {
                RunSetting::ScriptBefore => 0,
                RunSetting::StopPrograms => 1,
                RunSetting::StartPrograms => 2,
                RunSetting::ScriptAfter => 3,
            },
        ),
        RunField::StartPath(key) => (23, key),
        RunField::StartArguments(key) => (24, key),
        RunField::StartFolder(key) => (25, key),
        RunField::StartWait(key) => (26, key),
        RunField::StopProcess(key) => (27, key),
        RunField::StopGrace(key) => (28, key),
    }
}

impl MainView {
    /// Panel of a script: language, text, timeout and delay.
    pub(super) fn render_script_panel(
        &self,
        form: &TcpipForm,
        time: ScriptTime,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let setting = RunSetting::script(time);
        let text = TcpipField::Run(RunField::Script(time));
        let timeout = TcpipField::Run(RunField::ScriptTimeout(time));
        let language = form.run().language(time);
        let entity = cx.entity();
        let language_id = match time {
            ScriptTime::Before => "script-language-before",
            ScriptTime::After => "script-language-after",
        };
        let choice = Button::new(language_id)
            .outline()
            .small()
            .label(language.label())
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| {
                ScriptLanguage::ALL.iter().fold(menu, |menu, &option| {
                    let entity = entity.clone();
                    menu.item(
                        PopupMenuItem::new(option.label())
                            .checked(option == language)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.change_editor(cx, |editor| {
                                        editor.tcpip_mut().run_mut().set_language(time, option);
                                    });
                                });
                            }),
                    )
                })
            });
        let runner = match language {
            ScriptLanguage::Batch => "the command processor (cmd.exe)",
            ScriptLanguage::Powershell => "Windows PowerShell",
        };
        vec![
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!(
                    "Runs {} with the rights of the user who activates, without a window. Exit \
                     code 0 is a success, any other fails the step; the end of the output goes \
                     into the log. The text is stored in the profile and exported with it: do \
                     not put passwords into it.",
                    setting.default_time()
                ))
                .into_any_element(),
            h_flex()
                .gap_2()
                .items_center()
                .child(div().text_sm().child("Language"))
                .child(choice)
                .into_any_element(),
            v_flex()
                .gap_1()
                .children(
                    self.tcpip_textarea(text)
                        .map(|input| Textarea::new(input).small()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("Run by {runner}. Without text nothing runs.")),
                )
                .into_any_element(),
            self.render_seconds_field(
                form,
                timeout,
                "Timeout",
                format!(
                    "Seconds the script may run, {DEFAULT_TIMEOUT_SECONDS} if empty. After that \
                     it is ended with the programs it started and the step fails."
                ),
                cx,
            ),
            self.render_delay_field(form, setting, cx),
        ]
    }

    /// Panel of the programs to stop.
    pub(super) fn render_stop_programs_panel(
        &self,
        form: &TcpipForm,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let setting = RunSetting::StopPrograms;
        let mut body = vec![
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!(
                    "Ends programs of the user who activates, {}. A program is named by its \
                     file name or its whole path. Its windows are asked to close; what still \
                     runs after the time to close is ended without saving. Programs that do \
                     not run are skipped.",
                    setting.default_time()
                ))
                .into_any_element(),
        ];
        for row in form.run().stops() {
            let key = row.key;
            let process = TcpipField::Run(RunField::StopProcess(key));
            let grace = TcpipField::Run(RunField::StopGrace(key));
            let errors: Vec<String> = [(process, "Name"), (grace, "Time to close")]
                .into_iter()
                .filter_map(|(field, name)| {
                    form.field_error(field)
                        .map(|message| format!("{name}: {message}"))
                })
                .collect();
            let field_key = usize::try_from(key).unwrap_or_default();
            body.push(
                v_flex()
                    .w_full()
                    .p_2()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(self.tcpip_field_input(form, process, None))
                            .child(
                                div().flex_none().child(
                                    Button::new(("remove-stop", field_key))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .tooltip("Remove")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.change_editor(cx, |editor| {
                                                editor.tcpip_mut().run_mut().remove_stop(key);
                                            });
                                        })),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(div().flex_none().text_sm().child("Time to close"))
                            .child(self.tcpip_field_input(form, grace, Some(SECONDS_WIDTH)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "seconds, {DEFAULT_GRACE_SECONDS} if empty; 0 ends at \
                                         once"
                                    )),
                            ),
                    )
                    .children(
                        errors
                            .into_iter()
                            .map(|error| div().text_xs().text_color(theme.danger).child(error)),
                    )
                    .into_any_element(),
            );
        }
        body.push(
            h_flex()
                .child(
                    Button::new("add-stop")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .label("Program")
                        .disabled(!form.run().can_add_stop())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_editor(cx, |editor| {
                                editor.tcpip_mut().run_mut().add_stop();
                            });
                        })),
                )
                .into_any_element(),
        );
        body.push(self.render_delay_field(form, setting, cx));
        body
    }

    /// Asks for the program or document of a program to start and enters its
    /// full path. Every file type can be chosen.
    fn choose_program(&mut self, key: RowKey, window: &Window, cx: &mut Context<Self>) {
        let Some(target) = self.state.program_target(key) else {
            return;
        };
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = match chosen.await {
                // The user chose no file.
                Err(_) | Ok(Ok(None)) => return,
                Ok(Err(error)) => Err(error.to_string()),
                Ok(Ok(Some(paths))) => {
                    let Some(path) = paths.into_iter().next() else {
                        return;
                    };
                    Ok(path.display().to_string())
                }
            };
            let _ = this.update_in(cx, |view, window, cx| {
                if view.state.program_chosen(target, &result)
                    && let Ok(path) = result
                    && let Some(input) = view.tcpip_input(TcpipField::Run(RunField::StartPath(key)))
                {
                    input
                        .clone()
                        .update(cx, |input, cx| input.set_value(path, window, cx));
                }
                view.flush(cx);
            });
        })
        .detach();
    }

    /// Panel of the programs to start.
    pub(super) fn render_start_programs_panel(
        &self,
        form: &TcpipForm,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let setting = RunSetting::StartPrograms;
        let mut body = vec![
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!(
                    "Starts programs or opens documents for the user who activates, {}, in \
                     the order listed. Variables such as %ProgramFiles% are replaced. With a \
                     wait the step waits for the end of the program: exit code 0 is a success, \
                     any other fails the step; a program that still runs after the wait goes on \
                     and the step ends with a warning.",
                    setting.default_time()
                ))
                .into_any_element(),
        ];
        for row in form.run().starts() {
            let key = row.key;
            let path = TcpipField::Run(RunField::StartPath(key));
            let wait = TcpipField::Run(RunField::StartWait(key));
            let errors: Vec<String> = [(path, "Path"), (wait, "Wait")]
                .into_iter()
                .filter_map(|(field, name)| {
                    form.field_error(field)
                        .map(|message| format!("{name}: {message}"))
                })
                .collect();
            let field_key = usize::try_from(key).unwrap_or_default();
            let window = row.window;
            let entity = cx.entity();
            let window_choice = Button::new(("start-window", field_key))
                .outline()
                .small()
                .label(window.label())
                .icon(IconName::ChevronDown)
                .dropdown_menu(move |menu, _, _| {
                    WindowState::ALL.iter().fold(menu, |menu, &option| {
                        let entity = entity.clone();
                        menu.item(
                            PopupMenuItem::new(option.label())
                                .checked(option == window)
                                .on_click(move |_, _, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.change_editor(cx, |editor| {
                                            editor
                                                .tcpip_mut()
                                                .run_mut()
                                                .set_start_window(key, option);
                                        });
                                    });
                                }),
                        )
                    })
                });
            body.push(
                v_flex()
                    .w_full()
                    .p_2()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(self.tcpip_field_input(form, path, None))
                            .child(
                                div().flex_none().child(
                                    Button::new(("choose-start", field_key))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::FolderOpen)
                                        .tooltip("Choose a program or document")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.choose_program(key, window, cx);
                                        })),
                                ),
                            )
                            .child(
                                div().flex_none().child(
                                    Button::new(("remove-start", field_key))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .tooltip("Remove")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.change_editor(cx, |editor| {
                                                editor.tcpip_mut().run_mut().remove_start(key);
                                            });
                                        })),
                                ),
                            ),
                    )
                    .child(self.tcpip_field_input(
                        form,
                        TcpipField::Run(RunField::StartArguments(key)),
                        None,
                    ))
                    .child(self.tcpip_field_input(
                        form,
                        TcpipField::Run(RunField::StartFolder(key)),
                        None,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .flex_wrap()
                            .gap_x_3()
                            .gap_y_2()
                            .items_center()
                            .child(window_choice)
                            .child(
                                Checkbox::new(("start-elevated", field_key))
                                    .checked(row.elevated)
                                    .label("As administrator")
                                    .tooltip(
                                        "Windows asks for administrator rights when the \
                                         profile is activated; declining fails the step",
                                    )
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        let checked = *checked;
                                        this.change_editor(cx, |editor| {
                                            editor
                                                .tcpip_mut()
                                                .run_mut()
                                                .set_start_elevated(key, checked);
                                        });
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .child(div().flex_none().text_sm().child("Wait"))
                            .child(self.tcpip_field_input(form, wait, Some(SECONDS_WIDTH)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("seconds for the end of the program"),
                            ),
                    )
                    .children(
                        errors
                            .into_iter()
                            .map(|error| div().text_xs().text_color(theme.danger).child(error)),
                    )
                    .into_any_element(),
            );
        }
        body.push(
            h_flex()
                .child(
                    Button::new("add-start")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Plus)
                        .label("Program")
                        .disabled(!form.run().can_add_start())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_editor(cx, |editor| {
                                editor.tcpip_mut().run_mut().add_start();
                            });
                        })),
                )
                .into_any_element(),
        );
        body.push(self.render_delay_field(form, setting, cx));
        body
    }

    /// The delay of a setting with its explanation.
    fn render_delay_field(
        &self,
        form: &TcpipForm,
        setting: RunSetting,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_seconds_field(
            form,
            TcpipField::Run(RunField::Delay(setting)),
            "Delay",
            "Seconds relative to the network changes: negative runs that long before them, \
             positive after them. Empty runs with them."
                .to_owned(),
            cx,
        )
    }

    /// A field for seconds with its name, an explanation and its error.
    fn render_seconds_field(
        &self,
        form: &TcpipForm,
        field: TcpipField,
        name: &'static str,
        help: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_none().text_sm().child(name))
                    .child(self.tcpip_field_input(form, field, Some(SECONDS_WIDTH)))
                    .child(div().text_sm().child("s")),
            )
            .children(
                form.field_error(field)
                    .map(|error| div().text_xs().text_color(theme.danger).child(error)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(help),
            )
            .into_any_element()
    }
}
