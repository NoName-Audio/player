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
    const JUMP_MS: u64 = 360;

    fn frame(source: &image::RgbaImage, phase: f32, direction: f32) -> Image<'static> {
        let lift = (std::f32::consts::PI * phase).sin().powi(2);
        let squash = (1.0 - (phase - 0.88).abs() * 9.0).max(0.0);
        let size = source.width() as f32;
        // Ease from the resting size to 80% scale and back, without a size snap.
        let t = (lift * 3.0).min(1.0);
        let shrink = 1.0 - 0.2 * t * t * (3.0 - 2.0 * t);
        // A smooth pulse centered at the apex, separate from the landing squash.
        let apex = (1.0 - (phase - 0.5).abs() * 4.0).max(0.0);
        let jelly = apex * apex * (3.0 - 2.0 * apex);
        let scale_x = shrink * (32.0 + squash) * (1.0 + 0.14 * jelly) / size;
        let scale_y = shrink * (32.0 - 3.0 * squash) * (1.0 - 0.22 * jelly) / size;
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
            let overlay = frame.map(|icon| Image::new(icon.rgba(), icon.width(), icon.height()));
            if let Err(error) = window.set_overlay_icon(overlay) {
                tracing::debug!(%error, "could not update taskbar beat overlay");
            }
        }
    }

    #[cfg(target_os = "windows")]
    mod taskbar {
        use super::{AppHandle, Image, Manager, SIZE};
        use windows_sys::Win32::{
            System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD},
            UI::WindowsAndMessaging::{CreateIcon, DestroyIcon, SendMessageW, ICON_BIG, WM_SETICON},
        };

        pub(super) struct Icon(usize);

        impl Icon {
            pub(super) fn new(frame: &Image<'_>) -> Option<Self> {
                let mut pixels = [0; (SIZE * SIZE * 4) as usize];
                pixels.copy_from_slice(frame.rgba());
                let mut mask = [0; (SIZE * SIZE / 8) as usize];
                for (i, pixel) in pixels.chunks_exact_mut(4).enumerate() {
                    pixel.swap(0, 2);
                    if pixel[3] == 0 {
                        mask[i / 8] |= 0x80 >> (i % 8);
                    }
                }
                // SAFETY: the buffers match the 32×32 monochrome mask and BGRA layout.
                let handle = unsafe {
                    CreateIcon(std::ptr::null_mut(), SIZE as i32, SIZE as i32, 1, 32,
                        mask.as_ptr(), pixels.as_ptr())
                };
                (!handle.is_null()).then_some(Self(handle as usize))
            }
        }

        impl Drop for Icon {
            fn drop(&mut self) {
                // SAFETY: the handle is owned by this frame.
                unsafe { DestroyIcon(self.0 as _) };
            }
        }

        pub(super) struct Button {
            window: tauri::WebviewWindow,
            previous: Option<isize>,
        }

        impl Button {
            pub(super) fn ungrouped(app: &AppHandle) -> Option<Self> {
                let window = app.get_webview_window("main")?;
                let primary = window.primary_monitor().ok()??;
                let current = window.current_monitor().ok()??;
                let name = if current.position() == primary.position() {
                    "TaskbarGlomLevel"
                } else {
                    "MMTaskbarGlomLevel"
                };
                let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced\0"
                    .encode_utf16().collect();
                let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
                let mut mode = 0u32;
                let mut size = size_of::<u32>() as u32;
                // SAFETY: strings are NUL-terminated and the output buffer holds one DWORD.
                let status = unsafe {
                    RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD,
                        std::ptr::null_mut(), (&mut mode as *mut u32).cast(), &mut size)
                };
                (status == 0 && mode == 2).then_some(Self { window, previous: None })
            }

            pub(super) fn set(&mut self, frame: &Icon) {
                if let Ok(hwnd) = self.window.hwnd() {
                    // SAFETY: prebuilt frames stay alive until after the original icon is restored.
                    let old = unsafe {
                        SendMessageW(hwnd.0 as _, WM_SETICON, ICON_BIG as usize, frame.0 as isize)
                    };
                    self.previous.get_or_insert(old);
                }
            }
        }

        impl Drop for Button {
            fn drop(&mut self) {
                if let (Some(icon), Ok(hwnd)) = (self.previous, self.window.hwnd()) {
                    // SAFETY: restore the borrowed icon to its original window.
                    unsafe { SendMessageW(hwnd.0 as _, WM_SETICON, ICON_BIG as usize, icon) };
                }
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
        let source = image::load_from_memory(include_bytes!("../icons/icon.png"))?
            .resize_exact(SIZE, SIZE, image::imageops::FilterType::Lanczos3)
            .into_rgba8();
        #[cfg(target_os = "windows")]
        if let Some(window) = app.get_webview_window("main") {
            let icon = app.default_window_icon().cloned().unwrap_or_else(|| {
                Image::new(source.as_raw(), SIZE, SIZE)
            });
            window.set_icon(icon)?;
        }
        let frames: [[_; FRAMES]; 2] = [1.0, -1.0].map(|direction| {
            std::array::from_fn(|i| frame(&source, (i + 1) as f32 / (FRAMES + 1) as f32, direction))
        });
        #[cfg(target_os = "macos")]
        let frames = frames.map(|frames| frames.map(encode));
        #[cfg(target_os = "windows")]
        let native_frames = frames.each_ref().map(|frames| {
            frames.iter().map(taskbar::Icon::new).collect::<Option<Vec<_>>>()
        });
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
            let mut pending = None;
            loop {
                let (current, timestamp) = match pending.take() {
                    Some(beat) => beat,
                    None => match next_beat.recv().await {
                        Some(beat) => beat,
                        None => break,
                    },
                };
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
                // Without lookahead, use the detector's minimum beat spacing.
                pending = next_beat.try_recv().ok();
                let interval = pending
                    .filter(|&(epoch, next)| epoch == current && next > timestamp)
                    .map_or(280, |(_, next)| next - timestamp);
                let elapsed = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                let available = interval.saturating_sub(elapsed.saturating_sub(timestamp));
                let duration = Duration::from_millis(available.saturating_sub(12).min(JUMP_MS));
                if duration < Duration::from_millis(65) {
                    continue;
                }
                let step = duration / (FRAMES as u32 + 1);
                let start = Instant::now();
                direction ^= 1;
                #[cfg(target_os = "windows")]
                let mut button = native_frames[direction].as_ref()
                    .and_then(|_| taskbar::Button::ungrouped(&handle));
                for (i, icon) in frames[direction].iter().enumerate() {
                    if generation.load(Ordering::Relaxed) != current {
                        break;
                    }
                    tokio::time::sleep_until((start + step * (i as u32 + 1)).into()).await;
                    if generation.load(Ordering::Relaxed) != current {
                        break;
                    }
                    #[cfg(target_os = "windows")]
                    if let (Some(button), Some(native)) = (&mut button, &native_frames[direction]) {
                        button.set(&native[i]);
                        continue;
                    }
                    set_icon(&handle, Some(icon));
                }
                if generation.load(Ordering::Relaxed) == current {
                    tokio::time::sleep_until((start + duration).into()).await;
                }
                #[cfg(target_os = "windows")]
                if button.is_some() {
                    continue;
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
