#[cfg(desktop)]
use tauri::Manager;

// Module declarations
mod anki;
mod audio_cache;
mod dictionary;
mod download;
mod edge_tts;
mod export;
mod frequency;
mod http;
mod net;
#[cfg(desktop)]
mod popup;
mod sec_ms_gec_v2;
mod shortcuts;
#[cfg(desktop)]
mod tray;
mod tts;

#[tauri::command]
#[cfg(desktop)]
fn set_tray_visibility(app: tauri::AppHandle, visible: bool) -> Result<(), String> {
    if let Some(tray_icon) = app.tray_by_id(tray::TRAY_ID) {
        tray_icon
            .set_visible(visible)
            .map_err(|e| format!("Failed to update tray visibility: {e}"))?;
    }

    Ok(())
}

// No-op fallback on platforms without tray support so the frontend
// can still call the command without compile-time cfg gymnastics.
#[tauri::command]
#[cfg(not(desktop))]
fn set_tray_visibility(_app: tauri::AppHandle, _visible: bool) -> Result<(), String> {
    Ok(())
}

/// Hand the popup's lookup to the main window and bring that window forward.
///
/// The result travels as an event emitted before the window is shown, so the
/// entry is already in place when it appears. The popup steps aside first:
/// hiding it here, rather than letting the focus change do it, keeps that
/// hide from being mistaken for a dismissal by the next tray click.
#[tauri::command]
#[cfg(desktop)]
fn open_main_window(
    app: tauri::AppHandle,
    result: Option<serde_json::Value>,
) -> Result<(), String> {
    use tauri::Emitter;

    if let Some(result) = result {
        app.emit_to("main", "open-lookup-result", result)
            .map_err(|e| format!("Failed to hand the lookup to the main window: {e}"))?;
    }
    popup::hide(&app);
    tray::show_main_window(&app);

    Ok(())
}

// The popup only exists on desktop; mobile keeps the command so the handler
// list is the same on every platform.
#[tauri::command]
#[cfg(not(desktop))]
fn open_main_window(
    _app: tauri::AppHandle,
    _result: Option<serde_json::Value>,
) -> Result<(), String> {
    Ok(())
}

/// Bring the main window forward whenever an `aictionary://` link arrives.
///
/// The app usually lives in the tray with its window hidden, and a link that
/// looks a word up out of sight would look like a link that did nothing. The
/// lookup itself is the frontend's job; this only makes it visible.
#[cfg(desktop)]
fn register_deep_links(app: &tauri::AppHandle) {
    use tauri_plugin_deep_link::DeepLinkExt;

    // Installers register the scheme with the OS, but an AppImage that was
    // never integrated, or a development build, has nobody to do that for it.
    // Registering at runtime covers both. A failure only costs the scheme, so
    // it is reported rather than allowed to stop the app from starting.
    #[cfg(any(target_os = "linux", all(debug_assertions, windows)))]
    if let Err(error) = app.deep_link().register_all() {
        eprintln!("Failed to register the aictionary:// URL scheme: {error}");
    }

    let handle = app.clone();
    app.deep_link().on_open_url(move |_event| {
        tray::show_main_window(&handle);
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // rustls will not guess a CryptoProvider when the dependency graph offers
    // more than one, and the failure mode is a panic deep inside whichever
    // worker first builds a ClientConfig. Naming the provider up front makes
    // the choice deliberate and survives a dependency adding a second one.
    // Failure here only means someone else installed one first.
    let _ = rustls::crypto::ring::default_provider().install_default();

    let builder = tauri::Builder::default();

    // Single-instance arbitration has to be the first plugin: a second launch
    // must be caught and handed over before anything else initializes. On
    // Windows and Linux an `aictionary://` link arrives exactly that way, as
    // the only argument of a new process, and the plugin's `deep-link` feature
    // passes it on to the deep-link plugin of the instance already running.
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        tray::show_main_window(app);
    }));

    // Make the host available before the frontend's first render, including
    // iPads whose browser user agent may otherwise look like a Mac.
    #[cfg(target_os = "ios")]
    let builder = builder.plugin(
        tauri::plugin::Builder::<tauri::Wry, ()>::new("ios-host")
            .js_init_script(
                "Object.defineProperty(window, 'AictionaryHost', { value: Object.freeze({ platform: 'ios' }) });",
            )
            .build(),
    );

    // MCP automation bridge for development tooling only; binds to
    // localhost so nothing is exposed on the network.
    #[cfg(all(debug_assertions, desktop))]
    let builder = builder.plugin(
        tauri_plugin_mcp_bridge::Builder::new()
            .bind_address("127.0.0.1")
            .build(),
    );

    let builder = builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        // `aictionary://lookup?word=...` on every platform. The main window's
        // frontend reads the URLs (`src/shared/hooks/use-deep-link-lookup.ts`);
        // Rust only has to bring that window forward on desktop.
        .plugin(tauri_plugin_deep_link::init());

    // Global shortcuts, autostart and single-instance arbitration are desktop
    // window-manager concepts; the mobile platforms have no equivalent and the
    // plugins are not built for them.
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::Builder::new().build())
        // In-app updates only exist on desktop; Android installs APKs.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());

    builder
        .manage(http::HttpRequests::default())
        .setup(|_app| {
            #[cfg(desktop)]
            {
                use tauri::WindowEvent;

                let handle = _app.handle();

                // Initialize tray icon and menu.
                tray::init_tray(&handle)?;
                tray::register_menu_handler(&handle);

                // The popup lookup window, summoned by the tray icon and its
                // global shortcut.
                popup::init(&handle)?;

                register_deep_links(handle);

                // Prevent exiting the app when the main window is closed:
                // instead, hide the window so the app keeps running in the tray.
                if let Some(main_window) = handle.get_webview_window("main") {
                    let window_for_event = main_window.clone();
                    main_window.on_window_event(move |event| {
                        if let WindowEvent::CloseRequested { api, .. } = event {
                            api.prevent_close();
                            let _ = window_for_event.hide();
                        }
                    });
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            anki::anki_request,
            frequency::word_frequency,
            net::validate_custom_ca,
            http::start_http_request,
            http::cancel_http_request,
            // Dictionary commands
            dictionary::dictionary_query,
            dictionary::dictionary_suggest,
            dictionary::dictionary_reverse_query,
            dictionary::warm_reverse_index,
            dictionary::upsert_dictionary_entry,
            dictionary::get_default_dictionary_path,
            dictionary::check_dictionary_cache_exists,
            dictionary::count_dictionary_entries,
            dictionary::dictionary_metadata,
            // Export commands
            export::export_learned_words,
            export::export_query_metrics,
            // Download commands
            download::download_file,
            download::extract_gzip,
            download::fetch_text_file,
            // Audio cache commands
            audio_cache::resolve_audio_cache_entry,
            audio_cache::read_audio_cache_file,
            // TTS commands
            tts::start_tts_stream,
            tts::list_edge_voices,
            // Shortcuts commands
            shortcuts::setup_shortcuts,
            shortcuts::open_shortcut_permission_settings,
            // Tray commands
            set_tray_visibility,
            // Popup commands
            open_main_window,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, _event| {
            // Closing the window hides it. macOS delivers Dock clicks as a
            // Reopen event, not as another single-instance launch.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                tray::show_main_window(_app);
            }
        });
}
