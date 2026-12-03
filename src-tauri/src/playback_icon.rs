#[cfg(any(target_os = "macos", target_os = "windows"))]
mod desktop {
    use std::{
        sync::{
            atomic::{AtomicU64, Ordering},
            Arc,
        },
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    use tauri::{image::Image, AppHandle, Listener, Manager};

    #[derive(Default)]
    pub(super) struct Motion(pub(super) Arc<AtomicU64>);

    const SIZE: u32 = if cfg!(target_os = "macos") { 128 } else { 32 };
    const FRAMES: usize = 12;
    // Keep a full jump shorter than the detector's 280 ms cooldown.
    const STEP: Duration = Duration::from_millis(20);

    fn frame(source: &image::RgbaImage, phase: f32, direction: f32) -> Image<'static> {
        let lift = (4.0 * phase * (1.0 - phase)).clamp(0.0, 1.0);
        let squash = (1.0 - (phase - 0.88).abs() * 9.0).max(0.0);
        let size = source.width() as f32;
        let base = if cfg!(target_os = "macos") { 32.0 } else { 23.0 };
        let scale_x = 0.5 * (base + 2.0 * lift + squash) / size;
        let scale_y = 0.5 * (base + 2.0 * lift - 3.0 * squash) / size;
        let (sin, cos) = (direction * lift * 8_f32.to_radians()).sin_cos();
        let zoom = SIZE as f32 / 32.0;
        let pixels = image::RgbaImage::from_fn(SIZE, SIZE, |x, y| {
            let x = x as f32 + 0.5 - SIZE as f32 / 2.0;
            let travel = if cfg!(target_os = "macos") { 7.0 } else { 5.0 };
            let y = y as f32 + 0.5 - SIZE as f32 / 2.0 + travel * lift * zoom;
            let sx = (x * cos + y * sin) / (scale_x * zoom) + size / 2.0;
            let sy = (-x * sin + y * cos) / (scale_y * zoom) + size / 2.0;
            if sx >= 0.0 && sy >= 0.0 && sx < size && sy < size {
                *source.get_pixel(sx as u32, sy as u32)
            } else {
                image::Rgba([0; 4])
            }
        });
        Image::new_owned(pixels.into_raw(), SIZE, SIZE)
    }

    #[cfg(target_os = "windows")]
    fn set_icon(app: &AppHandle, frame: Option<&Image<'static>>) {
        if let Some(window) = app.get_webview_window("main") {
            let icon = frame.map(|icon| Image::new(icon.rgba(), icon.width(), icon.height()))
                .or_else(|| app.default_window_icon().cloned());
            if let Some(icon) = icon {
                let _ = window.set_icon(icon);
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn set_icon(app: &AppHandle, frame: Option<&Arc<Vec<u8>>>) {
        use objc2::{AllocAnyThread, MainThreadMarker};
        use objc2_app_kit::{NSApplication, NSImage};
        use objc2_foundation::NSData;

        let frame = frame.cloned();
        let _ = app.run_on_main_thread(move || {
            let mtm = MainThreadMarker::new().expect("main thread");
            let bytes = frame.as_deref().map(Vec::as_slice)
                .unwrap_or(include_bytes!("../icons/icon.png"));
            let data = NSData::with_bytes(bytes);
            if let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) {
                // SAFETY: this closure runs on AppKit's main thread.
                unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&image)) };
            }
        });
    }

    #[cfg(target_os = "macos")]
    fn encode(icon: Image<'_>) -> Arc<Vec<u8>> {
        use image::ImageEncoder;
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(icon.rgba(), SIZE, SIZE, image::ExtendedColorType::Rgba8)
            .expect("encoding an RGBA frame into memory");
        Arc::new(bytes)
    }

    pub(crate) fn install(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
        let source = image::load_from_memory(include_bytes!("../icons/128x128.png"))?
            .resize_exact(SIZE, SIZE, image::imageops::FilterType::Lanczos3)
            .into_rgba8();
        let frames: [[_; FRAMES]; 2] = [1.0, -1.0].map(|direction| {
            std::array::from_fn(|i| frame(&source, (i + 1) as f32 / (FRAMES + 1) as f32, direction))
        });
        #[cfg(target_os = "macos")]
        let frames = frames.map(|frames| frames.map(encode));
        let handle = app.handle().clone();

        let motion = Motion::default();
        let generation = motion.0.clone();
        app.manage(motion);
        let (beats, mut next_beat) = tokio::sync::mpsc::channel(16);
        app.listen("beat", move |event| {
            let current = generation.load(Ordering::Relaxed);
            if current % 2 == 1 {
                if let Ok(timestamp) = event.payload().parse::<u64>() {
                    let _ = beats.try_send((current, timestamp));
                }
            }
        });
        let generation = app.state::<Motion>().0.clone();
        tauri::async_runtime::spawn(async move {
            let mut direction = 0;
            while let Some((current, timestamp)) = next_beat.recv().await {
                if generation.load(Ordering::Relaxed) != current {
                    continue;
                }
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
                    if generation.load(Ordering::Relaxed) != current {
                        break;
                    }
                    set_icon(&handle, Some(icon));
                    tokio::time::sleep_until((start + STEP * (i as u32 + 1)).into()).await;
                }
                set_icon(&handle, None);
            }
        });
        Ok(())
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) use desktop::install;

#[tauri::command]
pub(crate) fn set_desktop_icon_motion(app: tauri::AppHandle, enabled: bool) {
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
