// SPDX-FileCopyrightText: 2026 Christopher Anders
// SPDX-License-Identifier: GPL-2.0-or-later

//! GPUI application with tray icon, single instance and notifications.
//!
//! Threads and events: GPUI runs the Win32 message loop on the main thread.
//! The tray icon creates its hidden message window on the same thread, so its
//! messages pass through GPUI's loop. Tray clicks, menu entries and the signal
//! of a second instance arrive as [`Input`]s on one channel, which a
//! foreground task of GPUI reads and hands to the [`Shell`].

mod activation_panel;
mod activation_window;
mod adapter_details;
mod adapters;
mod addresses;
mod assets;
mod capture;
pub mod command_line;
mod conditions_watch;
mod connections;
mod console;
mod countdown_window;
mod info_window;
mod main_view;
mod menu_theme;
mod placement;
mod scanner;
mod service;
mod shell;
mod single_instance;
mod text_input;
mod tray;
mod wifi;
mod wifi_profiles;
mod wifi_watch;
mod window_visibility;

use std::process::ExitCode;

use gpui_kit::component::Theme;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Entity, Pixels, QuitMode, Size,
    SystemNotification, Task, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use netmorph_core::windows_pages::WindowsPage;
use netmorph_i18n::tr;
use netmorph_ui::{AppCommand, CloseAction, Notice, TrayEvent};

use main_view::{MainView, Workers};
use shell::Shell;
use single_instance::Instance;

/// What reaches the application from outside its windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// A tray menu entry or the signal of a second start.
    Command(AppCommand),
    /// A click at the tray icon.
    Tray(TrayEvent),
    /// The pointer is on the tray icon or the menu is about to open.
    Hover,
}

/// AppUserModelID of the program, used by Windows for notifications.
const APP_USER_MODEL_ID: &str = "netmorph.app";

/// Size of the main window when there is room for it.
const WINDOW_SIZE: Size<Pixels> = size(px(1100.), px(720.));

/// The main window does not get smaller than this.
const WINDOW_MIN_SIZE: Size<Pixels> = size(px(760.), px(480.));

/// Room left around the window for the frame, which Windows adds to the size
/// GPUI asks for.
const WINDOW_FRAME: Size<Pixels> = size(px(32.), px(32.));

/// Attaches to the console of the starting process when the program got
/// arguments, so that `--version` and `--help` print there. Without a console
/// window of its own (release build) the output would otherwise be lost.
pub fn attach_parent_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

    if std::env::args_os().len() > 1 {
        // SAFETY: AttachConsole has no preconditions; it fails harmlessly
        // when the parent has no console or one is already attached.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

/// Whether the program has a console to print to: its own in a debug build
/// or the one of the starting process.
pub fn has_console() -> bool {
    // SAFETY: No preconditions.
    !unsafe { windows::Win32::System::Console::GetConsoleWindow() }.is_invalid()
}

/// Kind of a message window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    /// Information, e.g. the help.
    Information,
    /// An error.
    Error,
}

/// Shows a message window of Windows and waits until the user closes it.
pub fn show_message(text: &str, kind: MessageKind) {
    use windows::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    use windows::core::HSTRING;

    let icon = match kind {
        MessageKind::Information => MB_ICONINFORMATION,
        MessageKind::Error => MB_ICONERROR,
    };
    let text = HSTRING::from(text);
    let caption = HSTRING::from(netmorph_core::PRODUCT_NAME);
    // SAFETY: Both strings live until the call returns; no owner window.
    unsafe { MessageBoxW(None, &text, &caption, MB_OK | icon | MB_SETFOREGROUND) };
}

/// Runs the user interface until the user quits it. With `tray_only`, as at
/// the start with Windows, only the tray icon appears.
pub fn run(tray_only: bool) -> ExitCode {
    let instance = match single_instance::acquire(!tray_only) {
        Ok(instance) => instance,
        Err(error) => {
            eprintln!(
                "netmorph-app: {}",
                tr!("app.single-instance-check-failed", error)
            );
            return ExitCode::FAILURE;
        }
    };
    let activation = match instance {
        Instance::Primary(primary) => primary,
        Instance::Secondary => return ExitCode::SUCCESS,
    };

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        // The window only hides on close; the tray menu ends the program.
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::sync_system_appearance(None, cx);
            cx.set_app_identity(APP_USER_MODEL_ID, netmorph_core::PRODUCT_NAME);

            let (sender, receiver) = async_channel::unbounded();
            let (service_jobs, service_replies) = service::spawn();
            let (adapter_requests, adapter_results) = adapters::spawn();
            let (detail_requests, detail_results) = adapter_details::spawn();
            let (capture_requests, capture_results) = capture::spawn();
            let (wifi_requests, wifi_results) = wifi::spawn();
            let (wifi_profile_requests, wifi_profile_results) = wifi_profiles::spawn();
            let (address_requests, address_results) = addresses::spawn();
            let (watch_requests, watch_results) = wifi_watch::spawn();
            let (condition_requests, condition_results) = conditions_watch::spawn();
            let (console_worker, console_replies) = console::spawn();
            let (scanner_worker, scanner_replies) = scanner::spawn();
            let (connection_requests, connection_results) = connections::spawn();
            let workers = Workers {
                service: service_jobs,
                adapters: adapter_requests,
                adapter_details: detail_requests,
                captures: capture_requests,
                wifi: wifi_requests,
                wifi_profiles: wifi_profile_requests,
                console: console_worker,
                scanner: scanner_worker,
                connections: connection_requests,
            };
            // GPUI opens the window after this function; the rest follows once
            // it is open.
            let main_window = open_main_window(cx, workers, !tray_only);
            cx.spawn(async move |cx| {
                let opened = main_window.await;
                cx.update(|cx| {
                    let (window, view) = match opened {
                        Ok(opened) => opened,
                        Err(error) => {
                            eprintln!(
                                "netmorph-app: {}",
                                tr!("app.cannot-open-the-main-window", error)
                            );
                            cx.quit();
                            return;
                        }
                    };
                    let tray = match tray::Tray::create(sender.clone()) {
                        Ok(tray) => Some(tray),
                        Err(error) => {
                            eprintln!(
                                "netmorph-app: {}",
                                tr!("app.cannot-create-the-tray-icon", error)
                            );
                            None
                        }
                    };
                    activation.forward_to(sender);

                    forward(cx, &view, service_replies, MainView::service_reply);
                    forward(cx, &view, adapter_results, MainView::set_adapters);
                    forward(cx, &view, detail_results, MainView::set_adapter_details);
                    forward(cx, &view, capture_results, MainView::captured);
                    forward(cx, &view, wifi_results, MainView::set_wifi);
                    forward(cx, &view, wifi_profile_results, MainView::set_wifi_profiles);
                    forward(cx, &view, console_replies, MainView::console_reply);
                    forward(cx, &view, scanner_replies, MainView::scanner_reply);
                    forward(cx, &view, connection_results, MainView::set_connections);

                    let shell = cx.new(|cx| {
                        Shell::new(
                            window,
                            view,
                            tray,
                            address_requests,
                            watch_requests,
                            condition_requests,
                            cx,
                        )
                    });
                    forward(cx, &shell, address_results, Shell::set_addresses);
                    forward(cx, &shell, watch_results, Shell::wifi_reply);
                    forward(cx, &shell, condition_results, Shell::conditions_report);

                    cx.spawn(async move |cx| {
                        while let Ok(input) = receiver.recv().await {
                            let (open_menu, tray) = cx.update(|cx| {
                                shell.update(cx, |shell, cx| {
                                    (shell.handle(input, cx), shell.tray_handle())
                                })
                            });
                            // The menu runs a message loop of its own until it
                            // closes, so it opens outside of the update.
                            if open_menu && let Some(tray) = tray {
                                tray.show_menu();
                            }
                        }
                    })
                    .detach();
                });
            })
            .detach();
        });
    ExitCode::SUCCESS
}

/// Hands every message of a worker thread to a view.
fn forward<V: 'static, T: 'static>(
    cx: &mut App,
    view: &Entity<V>,
    receiver: async_channel::Receiver<T>,
    handle: fn(&mut V, T, &mut gpui_kit::Context<V>),
) {
    let view = view.clone();
    cx.spawn(async move |cx| {
        while let Ok(message) = receiver.recv().await {
            cx.update(|cx| view.update(cx, |view, cx| handle(view, message, cx)));
        }
    })
    .detach();
}

fn open_main_window(
    cx: &mut App,
    workers: Workers,
    show: bool,
) -> Task<gpui_kit::Result<(AnyWindowHandle, Entity<MainView>)>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(initial_bounds(cx))),
        show,
        focus: show,
        window_min_size: Some(WINDOW_MIN_SIZE),
        titlebar: Some(TitlebarOptions {
            // Not drawn: the title bar shows the wordmark. Taskbar, Alt+Tab,
            // Task Manager and screen readers use this text.
            title: Some(netmorph_core::PRODUCT_NAME.into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| MainView::new(window, cx, workers));
        // Light or dark like Windows, also when the user switches.
        window
            .observe_window_appearance(|window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
            })
            .detach();
        let weak = view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let action = weak
                .read_with(cx, |view, _| view.close_action())
                .unwrap_or(CloseAction::Close);
            match action {
                CloseAction::Hide => {
                    window_visibility::hide(window);
                    false
                }
                CloseAction::Close => true,
            }
        });
        view
    })
}

/// Centres the main window on the primary display. At a high scaling the
/// work area is smaller than [`WINDOW_SIZE`]; the window then fills it
/// with its title bar on the screen.
fn initial_bounds(cx: &App) -> Bounds<Pixels> {
    let wanted = match cx.primary_display() {
        Some(display) => {
            let area = display.visible_bounds().size;
            let room = size(
                area.width - WINDOW_FRAME.width,
                area.height - WINDOW_FRAME.height,
            );
            WINDOW_SIZE.min(&room).max(&WINDOW_MIN_SIZE)
        }
        None => WINDOW_SIZE,
    };
    Bounds::centered(None, wanted, cx)
}

/// Opens a page of the Windows settings on a background thread; the error
/// is the message for the user.
fn open_windows_page(page: WindowsPage, cx: &App) -> Task<Result<(), String>> {
    cx.background_executor().spawn(async move {
        netmorph_platform::windows_pages::open(page)
            .map_err(|error| page.failure(&error.to_string()))
    })
}

/// Shows a notice as a Windows notification.
pub fn notify(notice: Notice, cx: &App) {
    cx.show_system_notification(SystemNotification {
        tag: notice.tag.into(),
        title: notice.title.into(),
        body: notice.body.into(),
        actions: Vec::new(),
    });
}
