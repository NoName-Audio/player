pub fn run() {
    init_tracing();
    tauri::Builder::default().setup(|app| {
        let handle = app.handle().clone();
        std::thread::spawn(move || {
            let root = std::path::PathBuf::from(std::env::var_os("INDEX_BENCH_ROOT").unwrap());
            let dir = root.join("music");
            let db = rusqlite::Connection::open(dir.join("app.db")).unwrap();
            library::init_schema(&db).unwrap();
            waveform_cache::init(&db).unwrap();
            loudness::init(&db).unwrap();
            let conn = std::sync::Arc::new(std::sync::Mutex::new(db));
            for mode in ["cold", "unchanged"] {
                while !root.join(mode).exists() { std::thread::sleep(std::time::Duration::from_millis(10)); }
                // Experimental upper bound only; normal paired runs leave autocommit alone.
                let grouped = std::env::var_os("INDEX_BENCH_SINGLE_TX").is_some();
                let t = std::time::Instant::now();
                if grouped { conn.lock().unwrap().execute_batch("BEGIN").unwrap(); }
                library::index_directory_async(&conn, &dir, &handle);
                if grouped { conn.lock().unwrap().execute_batch("COMMIT").unwrap(); }
                std::fs::write(root.join(format!("{mode}.ns")), t.elapsed().as_nanos().to_string()).unwrap();
            }
            std::thread::sleep(std::time::Duration::from_secs(3));
            handle.exit(0);
        }); Ok(())
    }).run(tauri::generate_context!()).unwrap();
}
