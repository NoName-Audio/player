mod playback_icon;
mod cache_usage;
pub mod about;
pub mod audio;
mod audio_codecs;
mod waveform;
mod waveform_cache;
pub mod loudness;
pub mod covers;
pub mod demo;
pub mod discovery;
mod file_rollback;
pub mod identify;
pub mod import;
mod import_paths;
#[cfg(target_os = "android")]
mod share_import;
#[cfg(target_os = "android")]
mod share_inbox;
mod indexing_service;
mod debug_sql;
pub mod library;
pub mod playback;
mod playback_queue;
mod video;
pub mod plugin_sources;
pub mod plugins;
pub mod sync;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::f32::consts::PI;
use std::sync::Once;

#[cfg(target_os = "android")]
#[no_mangle]
extern "system" fn Java_dev_verncat_player_MainActivity_restorePlaybackWindow(
    _env: jni::JNIEnv,
    _activity: jni::objects::JObject,
) {
    use tauri::Manager;
    if let Some(app) = playback::media_service_app() {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if handle.get_webview_window("main").is_none() {
                let Some(config) = handle.config().app.windows.iter().find(|window| window.label == "main") else {
                    return;
                };
                let result = tauri::WebviewWindowBuilder::from_config(&handle, config)
                    .and_then(|builder| builder.build());
                if let Err(error) = result {
                    tracing::error!(%error, "Could not restore Android player window");
                }
            }
        });
    }
}

#[tauri::command]
fn android_share_ready(app: tauri::AppHandle) {
    #[cfg(target_os = "android")]
    {
        static START: Once = Once::new();
        START.call_once(|| share_inbox::start(&app));
    }
    #[cfg(not(target_os = "android"))]
    let _ = app;
}

static INIT_TRACING: Once = Once::new();

#[cfg(feature = "tracy")]
struct TracyConfig {
    formatter: tracing_subscriber::fmt::format::DefaultFields,
}

#[cfg(feature = "tracy")]
impl Default for TracyConfig {
    fn default() -> Self {
        Self {
            formatter: tracing_subscriber::fmt::format::DefaultFields::new(),
        }
    }
}

#[cfg(feature = "tracy")]
impl tracing_tracy::Config for TracyConfig {
    type Formatter = tracing_subscriber::fmt::format::DefaultFields;

    fn formatter(&self) -> &Self::Formatter {
        &self.formatter
    }

    fn format_fields_in_zone_name(&self) -> bool {
        false
    }
}

fn play_sine(freq: f32) -> cpal::Stream {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .expect("no output device available");
    let config = device
        .default_output_config()
        .expect("no default output config");
    let sample_rate = config.sample_rate() as f32;
    let channels = config.channels() as usize;

    let mut sample_clock = 0f32;
    let stream = device
        .build_output_stream(
            &config.into(),
            move |data: &mut [f32], _| {
                for frame in data.chunks_mut(channels) {
                    let value = (2.0 * PI * freq * sample_clock / sample_rate).sin() * 0.2;
                    sample_clock = (sample_clock + 1.0) % sample_rate;
                    for sample in frame.iter_mut() {
                        *sample = value;
                    }
                }
            },
            |err| eprintln!("stream error: {err}"),
            None,
        )
        .expect("failed to build output stream");
    stream.play().expect("failed to play stream");
    stream
}

// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

fn init_tracing() {
    INIT_TRACING.call_once(|| {
        let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
            tracing_subscriber::EnvFilter::new("warn,player_lib=info")
        });

        #[cfg(feature = "tracy")]
        {
            use tracing_subscriber::{
                filter::filter_fn,
                layer::{Layer, SubscriberExt},
                util::SubscriberInitExt,
            };

            let fmt_layer = tracing_subscriber::fmt::layer()
                .with_target(true)
                .with_ansi(false)
                .compact()
                .with_filter(filter);
            let tracy_layer = tracing_tracy::TracyLayer::new(TracyConfig::default()).with_filter(
                filter_fn(|metadata| metadata.target() == "player_lib::profile"),
            );

            let _ = tracing_subscriber::registry()
                .with(fmt_layer)
                .with(tracy_layer)
                .try_init();
        }

        #[cfg(not(feature = "tracy"))]
        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_target(true)
            .with_ansi(false)
            .compact()
            .try_init();
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(desktop)]
    if let Err(error) = plugins::secrets::initialize_from_args() {
        eprintln!("Credential configuration error: {error}");
        std::process::exit(2);
    }
    // let _stream = play_sine(440.0);
    init_tracing();
    let demo_mode = demo::is_demo_mode_enabled();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .register_asynchronous_uri_scheme_protocol(covers::SCHEME, covers::handle_request);
    let builder = builder.register_asynchronous_uri_scheme_protocol("player-video", video::handle);
    #[cfg(feature = "native-video")]
    let builder = builder.manage(video::native::NativeVideo::default());

    #[cfg(target_os = "android")]
    let builder = builder.plugin(plugins::secrets::mobile_plugin())
        .plugin(plugins::android::mobile_plugin())
        .plugin(share_inbox::mobile_plugin())
        .plugin(indexing_service::mobile_plugin());

    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build());

    builder
        .setup(move |app| {
            use tauri::Manager;
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            playback_icon::install(app)?;
            // Bundled legacy icons acquire a background on macOS Tahoe. Use the
            // original transparent artwork for the running app, as in development.
            #[cfg(target_os = "macos")]
            {
                use objc2::{AllocAnyThread, MainThreadMarker};
                use objc2_app_kit::{NSApplication, NSImage};
                use objc2_foundation::NSData;

                let main_thread = MainThreadMarker::new()
                    .expect("Tauri setup must run on the main thread");
                let data = NSData::with_bytes(include_bytes!("../icons/icon.png"));
                let icon = NSImage::initWithData(NSImage::alloc(), &data)
                    .ok_or("could not decode application icon")?;
                // SAFETY: setup runs on the main thread and supplies a valid NSImage.
                unsafe {
                    NSApplication::sharedApplication(main_thread)
                        .setApplicationIconImage(Some(&icon));
                }
            }
            #[cfg(target_os = "android")]
            let data_dir = if demo_mode {
                std::path::PathBuf::from("/sdcard/Player Demo")
            } else {
                std::path::PathBuf::from("/sdcard/Player")
            };
            #[cfg(not(target_os = "android"))]
            let data_dir = if demo_mode {
                app.path().app_data_dir()?.join("demo-data")
            } else {
                app.path().app_data_dir()?.join("data")
            };
            if demo_mode {
                demo::prepare_demo_library(&data_dir)
                    .map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?;
            }
            let library = if demo_mode {
                library::LibraryState::new_demo(data_dir, app.handle().clone())
            } else {
                library::LibraryState::new(data_dir, app.handle().clone())
            }
            .map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?;
            let device_settings = library
                .get_device_settings()
                .map_err(|e| Box::<dyn std::error::Error>::from(e.to_string()))?;
            let sync_enabled = device_settings.sync_enabled;
            let playback_state = playback::PlaybackState::new(app.handle().clone());
            playback_state.set_normalize(device_settings.normalize_volume);
            #[cfg(target_os = "android")]
            playback_state.register_media_service();
            app.manage(library);
            app.manage(audio::AudioState::new());
            app.manage(playback_state);
            app.manage(discovery::DiscoveryState::new());
            app.manage(sync::SyncState::new(sync_enabled));
            if !demo_mode {
                // Auto-start discovery
                let _ = discovery::discovery_start(
                    app.state::<discovery::DiscoveryState>(),
                    app.handle().clone(),
                );
                sync::ensure_http_server_started(
                    &app.state::<sync::SyncState>(),
                    &app.state::<library::LibraryState>(),
                    &app.handle().clone(),
                );
            }
            plugins::start_initialization(app.handle());
            Ok(())
        })
        .invoke_handler(|invoke: tauri::ipc::Invoke<tauri::Wry>| {
            let dispatch: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
            greet,
            playback_icon::set_desktop_icon_motion,
            plugins::watch_plugin_startup,
            cache_usage::get_cache_usage,
            cache_usage::clear_cache,
            android_share_ready,
            plugins::plugins_list,
            plugins::android::plugins_android_discover,
            plugins::android::plugins_android_install_catalog,
            plugins::plugins_diagnostics,
            plugins::plugins_preview,
            plugins::plugins_preview_path,
            plugins::plugins_discard_preview,
            plugins::plugins_download,
            plugins::plugins_catalog,
            plugins::plugins_install,
            plugins::plugins_uninstall,
            plugins::plugins_clear_cache,
            plugins::plugins_set_enabled,
            plugins::plugin_load,
            plugins::native::plugin_native_call,
            plugins::native::plugin_native_reply,
            plugins::plugin_call,
            plugins::plugin_play_source,
            plugins::plugin_current_source,
            debug_sql::debug_execute_sql,
            library::search_tracks,
            library::get_all_tracks,
            library::get_track_waveform,
            library::get_tracks_page,
            library::get_smart_playlist_tracks_page,
            library::get_smart_playlist_cover,
            library::get_smart_playlist_values,
            library::index_track_by_path,
            library::reindex,
            library::update_track,
            library::get_embedded_track_tags,
            library::replace_track_with_file,
            library::toggle_like,
            library::get_artist_albums,
            library::get_data_dir,
            library::reveal_track_in_folder,
            library::delete_track_from_disk,
            library::record_play,
            library::get_recent_tracks,
            library::get_play_history,
            library::get_playlists,
            library::create_playlist,
            library::rename_playlist,
            library::delete_playlist,
            library::set_playlist_pinned,
            library::get_playlist_tracks,
            library::get_playlist_tracks_page,
            library::add_track_to_playlist,
            library::remove_track_from_playlist,
            library::get_smart_playlists,
            library::save_smart_playlist,
            library::delete_smart_playlist,
            library::set_smart_playlist_pinned,
            library::find_duplicates,
            library::apply_dedup,
            library::unmark_duplicates,
            library::mark_track_as_duplicate,
            import::import_dropped_files,
            library::get_device_emoji,
            library::set_device_emoji,
            library::get_device_settings,
            loudness::set_normalize_volume,
            library::set_device_settings,
            audio::get_output_devices,
            audio::set_output_device,
            audio::get_volume,
            audio::set_volume,
            about::about_info,
            about::about_release_notes,
            about::about_check_updates,
            about::about_do_update,
            about::about_update_status,
            about::about_update_continue,
            about::about_update_cancel,
            playback::playback_play,
            playback::playback_play_track,
            playback::playback_play_absolute,
            playback::playback_pause,
            playback::playback_resume,
            playback::playback_stop,
            playback::playback_seek,
            playback::playback_set_volume,
            playback::playback_spectrum,
            playback::playback_status,
            playback_queue::playback_queue_start,
            playback_queue::playback_queue_action,
            playback_queue::playback_queue_extend,
            playback_queue::playback_queue_move,
            #[cfg(feature = "native-video")]
            video::native::native_video_frame,
            video::native_video_enabled,
            library::set_video_frame_cover,
            playback::playback_session,
            identify::identify_tracks,
            discovery::discovery_start,
            discovery::discovery_stop,
            discovery::discovery_peers,
            sync::sync_set_enabled,
            sync::sync_get_enabled,
            sync::sync_with_peer,
            sync::remote_playback_status,
            sync::remote_playback_transfer,
            sync::remote_playback_pause,
            sync::remote_playback_resume,
            sync::remote_playback_stop,
            sync::remote_playback_seek,
            sync::remote_playback_volume,
            ];
            let command = invoke.message.command();
            if command.starts_with("plugins_") || command.starts_with("plugin_")
                || matches!(command, "get_cache_usage" | "clear_cache")
            {
                plugins::after_startup(invoke, dispatch)
            } else {
                dispatch(invoke)
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            #[cfg(target_os = "android")]
            if let tauri::RunEvent::ExitRequested { code: None, ref api, .. } = event {
                use tauri::Manager;
                let state = app.state::<playback::PlaybackState>();
                if state.has_background_session() {
                    api.prevent_exit();
                }
            }
            if matches!(event, tauri::RunEvent::Exit) {
                loudness::cancel();
                plugins::shutdown(app);
            }
        });
}
