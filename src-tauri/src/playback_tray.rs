#[cfg(any(target_os = "macos", target_os = "windows"))]
mod desktop {
    use std::{
        sync::{
            atomic::{AtomicU64, Ordering},
            Arc,
        },
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    use tauri::{
        image::Image,
        tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
        Listener, Manager,
    };

    #[derive(Default)]
    pub(super) struct Motion(pub(super) Arc<AtomicU64>);

    const TEMPLATE: bool = cfg!(target_os = "macos");
    const SIZE: u32 = 32;
    const FRAMES: usize = 12;
    const STEP: Duration = Duration::from_millis(25);

    fn frame(source: &image::RgbaImage, phase: f32, direction: f32) -> Image<'static> {
        let lift = (4.0 * phase * (1.0 - phase)).clamp(0.0, 1.0);
        let squash = (1.0 - (phase - 0.88).abs() * 9.0).max(0.0);
        let size = source.width() as f32;
        let scale_x = (23.0 + 2.0 * lift + squash) / size;
        let scale_y = (23.0 + 2.0 * lift - 3.0 * squash) / size;
        let (sin, cos) = (direction * lift * 8_f32.to_radians()).sin_cos();
        let pixels = image::RgbaImage::from_fn(SIZE, SIZE, |x, y| {
            let x = x as f32 + 0.5 - SIZE as f32 / 2.0;
            let y = y as f32 + 0.5 - SIZE as f32 / 2.0 + 5.0 * lift;
            let sx = (x * cos + y * sin) / scale_x + size / 2.0;
            let sy = (-x * sin + y * cos) / scale_y + size / 2.0;
            if sx >= 0.0 && sy >= 0.0 && sx < size && sy < size {
                *source.get_pixel(sx as u32, sy as u32)
            } else {
                image::Rgba([0; 4])
            }
        });
        Image::new_owned(pixels.into_raw(), SIZE, SIZE)
    }

    fn set_icon(tray: &TrayIcon, image: &Image<'_>) {
        let icon = Some(Image::new(image.rgba(), image.width(), image.height()));
        #[cfg(target_os = "macos")]
        let result = tray.set_icon_with_as_template(icon, TEMPLATE);
        #[cfg(target_os = "windows")]
        let result = tray.set_icon(icon);
        if let Err(error) = result {
            tracing::debug!(%error, "could not update playback tray icon");
        }
    }

    pub(crate) fn install(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
        let source = image::load_from_memory(include_bytes!("../icons/128x128.png"))?
            .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
            .into_rgba8();
        let idle = frame(&source, 0.0, 0.0);
        let frames: [[_; FRAMES]; 2] = [1.0, -1.0].map(|direction| {
            std::array::from_fn(|i| frame(&source, (i + 1) as f32 / (FRAMES + 1) as f32, direction))
        });
        let tray = TrayIconBuilder::with_id("playback")
            .icon(Image::new(idle.rgba(), SIZE, SIZE))
            .icon_as_template(TEMPLATE)
            .tooltip("player")
            .on_tray_icon_event(|tray, event| {
                if matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    }
                ) {
                    if let Some(window) = tray.app_handle().get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.unminimize();
                        let _ = window.set_focus();
                    }
                }
            })
            .build(app)?;

        let motion = Motion::default();
        let generation = motion.0.clone();
        app.manage(motion);
        let (beats, mut next_beat) = tokio::sync::watch::channel(None);
        app.listen("beat", move |event| {
            let current = generation.load(Ordering::Relaxed);
            if current % 2 == 1 {
                if let Ok(timestamp) = event.payload().parse::<u64>() {
                    beats.send_replace(Some((current, timestamp)));
                }
            }
        });
        let generation = app.state::<Motion>().0.clone();
        tauri::async_runtime::spawn(async move {
            let mut direction = 0;
            while next_beat.changed().await.is_ok() {
                let Some((current, timestamp)) = *next_beat.borrow_and_update() else {
                    continue;
                };
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                tokio::time::sleep(Duration::from_millis(timestamp.saturating_sub(now))).await;
                if generation.load(Ordering::Relaxed) != current {
                    continue;
                }
                let start = Instant::now();
                direction ^= 1;
                for (i, icon) in frames[direction].iter().enumerate() {
                    if generation.load(Ordering::Relaxed) != current
                        || next_beat.has_changed().unwrap_or(false)
                    {
                        break;
                    }
                    set_icon(&tray, icon);
                    tokio::time::sleep_until((start + STEP * (i as u32 + 1)).into()).await;
                }
                set_icon(&tray, &idle);
            }
        });
        Ok(())
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) use desktop::install;

#[tauri::command]
pub(crate) fn set_tray_motion(app: tauri::AppHandle, enabled: bool) {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        use std::sync::atomic::Ordering;
        use tauri::Manager;
        let state = app.state::<desktop::Motion>();
        let _ = state
            .0
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                (current % 2 != u64::from(enabled)).then_some(current.wrapping_add(1))
            });
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = (app, enabled);
}
