#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod browser;
use std::{path::PathBuf, sync::Arc};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            // ENTE_DATA_DIR lets a second, throwaway instance (demos, tests) run without touching your data.
            let data = match std::env::var_os("ENTE_DATA_DIR") { Some(d) => PathBuf::from(d), None => app.path().app_data_dir()? };
            std::fs::create_dir_all(&data)?;
            // Bundled UI (installed) or the workspace build (dev).
            let web = app.path().resource_dir()?.join("web");
            let web = if web.join("index.html").exists() { web } else {
                // A bare exe (not installed) has no resource folder: unpack the UI embedded in the binary,
                // so it works from any folder, not only the repo root.
                let out = data.join("web");
                let _ = std::fs::remove_dir_all(&out);
                // iter() yields the stored (compressed) bytes; get() returns them decompressed.
                let resolver = app.asset_resolver();
                let paths: Vec<String> = resolver.iter().map(|(p, _)| p.to_string()).collect();
                for path in paths {
                    let rel = path.trim_start_matches('/');
                    if rel.is_empty() || rel.split('/').any(|p| p == "..") { continue; }
                    let Some(asset) = resolver.get(path.clone()) else { continue };
                    let dest = out.join(rel);
                    if let Some(dir) = dest.parent() { std::fs::create_dir_all(dir)?; }
                    std::fs::write(dest, asset.bytes)?;
                }
                if out.join("index.html").exists() { out } else { PathBuf::from("web/dist") }
            };
            // Pick up data from before the rename (Kootu): its folder sits beside ours.
            if let Some(parent) = data.parent() {
                let _ = entebot_server::migrate_legacy_db(&parent.join("app.kootu.desktop").join("kootu.db"), &data.join("entebot.db"));
            }
            let rt = entebot_server::open_runtime(&data.join("entebot.db"))?;
            let (router, remote) = entebot_server::router_and_remote(rt.clone(), Some(web));
            // Bind before opening the window so the page never loads against a dead port.
            let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
            listener.set_nonblocking(true)?;
            let port = listener.local_addr()?.port();
            // Agents reach the browser through this server's MCP endpoint.
            rt.set_mcp_base(format!("http://127.0.0.1:{port}"));
            rt.set_browser(Arc::new(browser::TauriBrowsers::new(app.handle().clone(), data.join("browsers"))));
            let rt2 = rt.clone();
            std::thread::spawn(move || {
                tokio::runtime::Runtime::new().unwrap().block_on(async move {
                    rt2.start_scheduler();
                    remote.start(); // reconnects phones if this computer is signed in to KochuKunj Remote
                    let l = tokio::net::TcpListener::from_std(listener).unwrap();
                    entebot_server::serve(l, router).await;
                });
            });
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(format!("http://127.0.0.1:{port}").parse()?))
                .title("KochuKunj")
                // The page's own splash covers loading; this keeps the window from flashing white first.
                .background_color(tauri::window::Color(10, 10, 11, 255))
                .inner_size(1100.0, 760.0)
                .min_inner_size(640.0, 480.0)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running KochuKunj");
}
