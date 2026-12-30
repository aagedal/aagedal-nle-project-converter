#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod actions;
mod app;
mod assets;
mod backend;
mod settings;
mod settings_view;
mod terminology;
mod theme;

use actions::{
    ApplyRecommendedEffects, CloseProject, ConvertProject, CopyConversionLog, DeselectAllSequences,
    HideApp, HideOtherApps, LoadDemoProject, LoadEffectPreset, OpenAbout, OpenCapCutProjects,
    OpenProject, OpenProjectFolder, OpenSettings, OpenShortcuts, OpenTerminology, Quit,
    RevealOutput, SaveEffectPreset, SelectAllSequences, SelectNonEmptySequences,
};
use app::ConverterApp;
use gpui_kit::{component::TitleBar, *};
use settings::{AppSettings, AppSettingsGlobal};
use settings_view::SettingsSection;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Mutex;

static PENDING_OPEN_PATHS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

thread_local! {
    static MAIN_ASYNC_APP: RefCell<Option<AsyncApp>> = const { RefCell::new(None) };
}

/// Decode a `file://` URL (or plain filesystem path) received from OS "Open With" / Dock drop events.
fn open_url_to_path(url: &str) -> Option<PathBuf> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed
        .as_bytes()
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"file://"))
    {
        let rest = &trimmed[7..];
        let authority = rest.split('/').next().unwrap_or("");
        if !authority.is_empty()
            && !authority.eq_ignore_ascii_case("localhost")
            && authority != "127.0.0.1"
        {
            return None;
        }
        let path_part = &rest[authority.len()..];
        if path_part.is_empty() {
            return None;
        }
        let normalized = format!("file://{path_part}");
        let decoded = nle_core::file_url_to_path(&normalized);
        if decoded.is_empty() {
            None
        } else {
            Some(PathBuf::from(decoded))
        }
    } else if let Some((scheme, _)) = trimmed.split_once("://")
        && scheme.len() >= 2
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        // Reject non-file URL schemes (e.g. http://, https://)
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

fn enqueue_or_dispatch_open_path(path: PathBuf) {
    let dispatched = MAIN_ASYNC_APP.with(|cell| {
        if let Some(async_app) = cell.borrow().as_ref() {
            let p = path.clone();
            async_app
                .spawn(async move |cx| {
                    cx.update(|cx| {
                        dispatch_to_main_window(cx, |app, window, cx| {
                            app.trigger_open_path(p, window, cx);
                        });
                    });
                })
                .detach();
            true
        } else {
            false
        }
    });
    if !dispatched && let Ok(mut pending) = PENDING_OPEN_PATHS.lock() {
        pending.push(path);
    }
}

/// Holds the primary Converter window so global menu actions still work when an auxiliary
/// window (such as About) is focused.
struct MainWindowRef {
    handle: AnyWindowHandle,
    view: Entity<ConverterApp>,
}

impl Global for MainWindowRef {}

fn open_main_window(cx: &mut App) -> Option<(AnyWindowHandle, Entity<ConverterApp>)> {
    let bounds = Bounds::centered(None, size(px(1240.), px(820.)), cx);
    let mut options = TitleBar::window_options();
    options.window_bounds = Some(WindowBounds::Windowed(bounds));
    options.window_min_size = Some(size(px(960.), px(620.)));
    options.window_background = theme::window_background_appearance();
    if let Some(titlebar) = options.titlebar.as_mut() {
        titlebar.title = Some("Aagedal NLE Project Converter".into());
        // Center macOS traffic lights inside the 46px unified Quiet header band.
        titlebar.traffic_light_position = Some(point(px(14.), px(15.)));
    }

    match gpui_kit::open_window(options, cx, |window, cx| {
        cx.new(|cx| ConverterApp::new(window, cx))
    }) {
        Ok(win) => Some(win),
        Err(err) => {
            eprintln!("Failed to open Aagedal NLE Project Converter window: {err}");
            None
        }
    }
}

fn dispatch_to_main_window(
    cx: &mut App,
    f: impl FnOnce(&mut ConverterApp, &mut Window, &mut Context<ConverterApp>),
) {
    let existing = cx
        .try_global::<MainWindowRef>()
        .map(|m| (m.handle, m.view.clone()));
    if let Some((handle, view)) = existing {
        let mut cb = Some(f);
        let ok = cx.update_window(handle, |_, window, cx| {
            window.activate_window();
            if let Some(func) = cb.take() {
                view.update(cx, |app, cx| func(app, window, cx));
            }
        });
        if ok.is_ok() {
            return;
        }
        // Main window was closed while an auxiliary window (e.g. About) remained open:
        // recreate it and invoke the action on the new window.
        let Some((new_handle, new_view)) = open_main_window(cx) else {
            return;
        };
        cx.set_global(MainWindowRef {
            handle: new_handle,
            view: new_view.clone(),
        });
        if let Some(func) = cb.take() {
            let _ = cx.update_window(new_handle, |_, window, cx| {
                window.activate_window();
                new_view.update(cx, |app, cx| func(app, window, cx));
            });
        }
        return;
    }
    let Some((new_handle, new_view)) = open_main_window(cx) else {
        return;
    };
    cx.set_global(MainWindowRef {
        handle: new_handle,
        view: new_view.clone(),
    });
    let _ = cx.update_window(new_handle, |_, window, cx| {
        window.activate_window();
        new_view.update(cx, |app, cx| f(app, window, cx));
    });
}

fn main() {
    let initial_cli_path: Option<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .find(|p| p.exists());

    let app = gpui_kit::application().with_assets(assets::AppAssets);
    app.on_open_urls(|urls| {
        if let Some(path) = urls.iter().find_map(|u| open_url_to_path(u)) {
            enqueue_or_dispatch_open_path(path);
        }
    });
    app.run(move |cx| {
            gpui_kit::init(cx);
            assets::install_platform_app_icon();
            let loaded_settings = AppSettings::load();
            theme::apply_appearance(loaded_settings.appearance, None, cx);
            cx.set_global(AppSettingsGlobal(loaded_settings));

            // Global application actions
            cx.on_action(|_: &Quit, cx| {
                // Route through the main window so unsaved work can be confirmed first.
                if let Some((handle, view)) = cx
                    .try_global::<MainWindowRef>()
                    .map(|m| (m.handle, m.view.clone()))
                {
                    let routed = cx.update_window(handle, |_, window, cx| {
                        view.update(cx, |app, cx| app.request_quit(window, cx));
                    });
                    if routed.is_ok() {
                        return;
                    }
                }
                let _ = settings::flush_queued_settings_save();
                cx.quit();
            });
            cx.on_action(|_: &HideApp, cx| cx.hide());
            cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
            cx.on_action(|_: &OpenAbout, cx| about::open_about_window(cx));
            cx.on_action(|_: &OpenTerminology, cx| terminology::open_terminology_window(cx));

            // Global fallbacks for main-window actions (e.g. triggered from menu bar while About is focused)
            cx.on_action(|_: &OpenSettings, cx| {
                dispatch_to_main_window(cx, |app, window, cx| {
                    app.toggle_settings_in_window(window, cx)
                });
            });
            cx.on_action(|_: &OpenShortcuts, cx| {
                dispatch_to_main_window(cx, |app, window, cx| {
                    app.open_settings_section(SettingsSection::Shortcuts, window, cx)
                });
            });
            cx.on_action(|_: &OpenProject, cx| {
                dispatch_to_main_window(cx, |app, window, cx| app.trigger_open_file(window, cx));
            });
            cx.on_action(|_: &OpenProjectFolder, cx| {
                dispatch_to_main_window(cx, |app, window, cx| app.trigger_open_folder(window, cx));
            });
            cx.on_action(|_: &OpenCapCutProjects, cx| {
                dispatch_to_main_window(cx, |app, window, cx| {
                    app.trigger_open_capcut_overlay(window, cx)
                });
            });
            cx.on_action(|_: &LoadDemoProject, cx| {
                dispatch_to_main_window(cx, |app, window, cx| app.trigger_load_demo(window, cx));
            });
            cx.on_action(|_: &ConvertProject, cx| {
                dispatch_to_main_window(cx, |app, window, cx| app.trigger_convert(window, cx));
            });
            cx.on_action(|_: &CloseProject, cx| {
                dispatch_to_main_window(cx, |app, window, cx| {
                    app.trigger_close_project(window, cx)
                });
            });
            cx.on_action(|_: &LoadEffectPreset, cx| {
                dispatch_to_main_window(cx, |app, window, cx| app.trigger_load_preset(window, cx));
            });
            cx.on_action(|_: &SaveEffectPreset, cx| {
                dispatch_to_main_window(cx, |app, window, cx| app.trigger_save_preset(window, cx));
            });
            cx.on_action(|_: &SelectAllSequences, cx| {
                dispatch_to_main_window(cx, |app, window, cx| {
                    app.trigger_select_all_sequences(window, cx)
                });
            });
            cx.on_action(|_: &SelectNonEmptySequences, cx| {
                dispatch_to_main_window(cx, |app, window, cx| {
                    app.trigger_select_non_empty_sequences(window, cx)
                });
            });
            cx.on_action(|_: &DeselectAllSequences, cx| {
                dispatch_to_main_window(cx, |app, window, cx| {
                    app.trigger_deselect_all_sequences(window, cx)
                });
            });
            cx.on_action(|_: &ApplyRecommendedEffects, cx| {
                dispatch_to_main_window(cx, |app, window, cx| {
                    app.trigger_apply_recommended_effects(window, cx)
                });
            });
            cx.on_action(|_: &RevealOutput, cx| {
                dispatch_to_main_window(cx, |app, _, cx| app.trigger_reveal_output(cx));
            });
            cx.on_action(|_: &CopyConversionLog, cx| {
                dispatch_to_main_window(cx, |app, _, cx| app.trigger_copy_conversion_log(cx));
            });

            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    if let Some(view) = cx.try_global::<MainWindowRef>().map(|m| m.view.clone()) {
                        view.update(cx, |app, cx| app.enqueue_pending_settings_for_quit(cx));
                    }
                    let _ = settings::flush_queued_settings_save();
                    cx.quit();
                }
            })
            .detach();

            actions::bind_default_keys(cx);
            cx.set_menus(actions::build_app_menus());

            let Some((handle, view)) = open_main_window(cx) else {
                cx.quit();
                return;
            };
            cx.set_global(MainWindowRef {
                handle,
                view: view.clone(),
            });
            MAIN_ASYNC_APP.with(|cell| {
                *cell.borrow_mut() = Some(cx.to_async());
            });

            // Open any project passed via Finder "Open With" during cold launch or via CLI arg.
            let startup_path = PENDING_OPEN_PATHS
                .lock()
                .ok()
                .and_then(|mut q| q.drain(..).next())
                .or(initial_cli_path);
            if let Some(path) = startup_path {
                let _ = cx.update_window(handle, |_, window, cx| {
                    view.update(cx, |app, cx| app.trigger_open_path(path, window, cx));
                });
            }

            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::open_url_to_path;
    use std::path::PathBuf;

    #[::core::prelude::v1::test]
    fn open_url_to_path_decodes_file_urls_and_plain_paths() {
        assert_eq!(
            open_url_to_path("file:///Users/editor/My%20Project.prproj"),
            Some(PathBuf::from("/Users/editor/My Project.prproj"))
        );
        assert_eq!(
            open_url_to_path("FILE://localhost/Users/editor/Show.drp"),
            Some(PathBuf::from("/Users/editor/Show.drp"))
        );
        assert_eq!(
            open_url_to_path("file://LOCALHOST/Users/editor/Show.drp"),
            Some(PathBuf::from("/Users/editor/Show.drp"))
        );
        assert_eq!(
            open_url_to_path("file://127.0.0.1/Users/editor/Show.drp"),
            Some(PathBuf::from("/Users/editor/Show.drp"))
        );
        assert_eq!(open_url_to_path("file://127.0.0.1"), None);
        assert_eq!(open_url_to_path("file://remote.example/share/Show.drp"), None);
        assert_eq!(open_url_to_path("https://example.com/Show.drp"), None);
        assert_eq!(
            open_url_to_path("/Volumes/RAID/Show.drp"),
            Some(PathBuf::from("/Volumes/RAID/Show.drp"))
        );
        // Non-ASCII UTF-8 spanning byte index 7 must not panic.
        assert_eq!(
            open_url_to_path("/aøæå.prproj"),
            Some(PathBuf::from("/aøæå.prproj"))
        );
        assert_eq!(open_url_to_path("   "), None);
    }
}
