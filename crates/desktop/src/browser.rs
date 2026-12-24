//! The agent browser: a normal Tauri window with its own private profile, driven over the
//! Chrome DevTools Protocol (WebView2 on Windows). The profile is separate from the KochuKunj window's,
//! so the debugging port (random, loopback only) never exposes the app's own UI.
use async_trait::async_trait;
use kochukunj_core::browser::{Bounds, Browser, BrowserHost, BrowserInfo};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, path::PathBuf, sync::{Arc, Mutex}, time::Duration};
use tauri::{webview::WebviewBuilder, AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl};
use tokio_tungstenite::tungstenite::Message;

/// Named browsers per agent: each has its own webview, profile folder (cookies, storage, cache) and
/// debugging port, so none of them shares a session. Only the one you are looking at is shown.
pub struct TauriBrowsers {
    app: AppHandle,
    root: PathBuf,
    views: Mutex<HashMap<(String, String), Arc<TauriBrowser>>>,
    saved: Arc<Saved>,
    restored: Mutex<HashSet<String>>,
}

/// Which browsers each agent had open and where they were, kept in `sessions.json` so they come back
/// after a restart (cookies and storage already persist in each browser's profile folder).
pub struct Saved { path: PathBuf, data: Mutex<HashMap<String, HashMap<String, String>>> }
impl Saved {
    fn load(path: PathBuf) -> Self {
        let data = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        Self { path, data: Mutex::new(data) }
    }
    fn set(&self, agent: &str, name: &str, url: &str) {
        if !(url.starts_with("http://") || url.starts_with("https://")) { return; }
        let mut d = self.data.lock().unwrap();
        if d.entry(agent.to_string()).or_default().insert(name.to_string(), url.to_string()).as_deref() == Some(url) { return; }
        let _ = std::fs::write(&self.path, serde_json::to_string(&*d).unwrap_or_default());
    }
    fn remove(&self, agent: &str, name: &str) {
        let mut d = self.data.lock().unwrap();
        if d.get_mut(agent).and_then(|m| m.remove(name)).is_some() { let _ = std::fs::write(&self.path, serde_json::to_string(&*d).unwrap_or_default()); }
    }
    fn agent(&self, agent: &str) -> Vec<(String, String)> {
        self.data.lock().unwrap().get(agent).map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default()
    }
}

impl TauriBrowsers {
    pub fn new(app: AppHandle, root: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&root);
        let saved = Arc::new(Saved::load(root.join("sessions.json")));
        Self { app, root, views: Default::default(), saved, restored: Default::default() }
    }
}

/// Ids and names end up in a folder name and a window label: keep only safe characters.
fn safe(id: &str) -> String { id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(64).collect() }
/// A hidden webview stops rendering (screenshots hang), so "hiding" one parks it far off screen instead.
fn park(v: &tauri::Webview) { let _ = v.set_position(LogicalPosition::new(-30000.0, -30000.0)); }

fn label(agent: &str, name: &str) -> String { format!("browser-{agent}-{name}") }

#[async_trait]
impl BrowserHost for TauriBrowsers {
    fn for_agent(&self, agent_id: &str, name: &str) -> Arc<dyn Browser> {
        let (a, n) = (safe(agent_id), safe(name));
        let mut v = self.views.lock().unwrap();
        v.entry((a.clone(), n.clone())).or_insert_with(|| Arc::new(TauriBrowser::new(self.app.clone(), label(&a, &n), self.root.join(&a).join(&n), self.saved.clone(), a.clone(), n.clone()))).clone()
    }

    async fn set_layout(&self, agent_id: &str, name: &str, bounds: Option<Bounds>) -> anyhow::Result<()> {
        let key = (safe(agent_id), safe(name));
        // Hide every other browser first, so two never overlap in the panel.
        let others: Vec<(String, String)> = self.views.lock().unwrap().keys().filter(|k| **k != key).cloned().collect();
        for (a, n) in others { if let Some(v) = self.app.get_webview(&label(&a, &n)) { park(&v); } }
        self.for_agent(agent_id, name).set_bounds(bounds).await
    }

    async fn list(&self, agent_id: &str) -> Vec<BrowserInfo> {
        let a = safe(agent_id);
        // First look at this agent since the app started: reopen the pages it had before.
        if self.restored.lock().unwrap().insert(a.clone()) {
            for (name, url) in self.saved.agent(&a) {
                let b = self.for_agent(&a, &name);
                tokio::spawn(async move { let _ = b.navigate(&url).await; });
            }
        }
        let mine: Vec<(String, Arc<TauriBrowser>)> = self.views.lock().unwrap().iter().filter(|(k, _)| k.0 == a).map(|(k, v)| (k.1.clone(), v.clone())).collect();
        let mut out = vec![];
        for (name, b) in mine {
            let cur = b.current().await;
            if let Some(c) = &cur { self.saved.set(&a, &name, &c.0); }
            out.push(BrowserInfo { name, url: cur.as_ref().map(|c| c.0.clone()), title: cur.map(|c| c.1) });
        }
        out.sort_by(|x, y| x.name.cmp(&y.name));
        out
    }

    async fn close(&self, agent_id: &str, name: &str) -> anyhow::Result<()> {
        let key = (safe(agent_id), safe(name));
        if self.views.lock().unwrap().remove(&key).is_none() { anyhow::bail!("no browser named `{name}`"); }
        self.saved.remove(&key.0, &key.1);
        if let Some(v) = self.app.get_webview(&label(&key.0, &key.1)) { v.close()?; }
        Ok(())
    }
}

pub struct TauriBrowser {
    app: AppHandle,
    label: String,
    profile: PathBuf,
    port: tokio::sync::Mutex<Option<u16>>,
    saved: Arc<Saved>,
    agent: String,
    name: String,
}

impl TauriBrowser {
    fn new(app: AppHandle, label: String, profile: PathBuf, saved: Arc<Saved>, agent: String, name: String) -> Self {
        Self { app, label, profile, port: Default::default(), saved, agent, name }
    }

    /// Create the browser view inside the main window if it is missing. It starts hidden;
    /// the web UI places it over its browser panel (`set_bounds`).
    fn ensure_view(&self) -> anyhow::Result<()> {
        if self.app.get_webview(&self.label).is_some() { return Ok(()); }
        // A window that holds several webviews is no longer a "webview window": look it up as a plain window.
        let main = self.app.get_window("main").ok_or_else(|| anyhow::anyhow!("the main window is not open"))?;
        let _ = std::fs::create_dir_all(&self.profile);
        let _ = std::fs::remove_file(self.profile.join("EBWebView").join("DevToolsActivePort"));
        #[allow(unused_mut)]
        let mut b = WebviewBuilder::new(self.label.as_str(), WebviewUrl::External("about:blank".parse()?));
        #[cfg(windows)]
        {
            // Own profile, so the debugging port never exposes the KochuKunj window itself.
            b = b.data_directory(self.profile.clone())
                .additional_browser_args("--remote-debugging-port=0 --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection");
        }
        main.add_child(b, LogicalPosition::new(-30000.0, -30000.0), LogicalSize::new(520.0, 420.0))?;
        Ok(())
    }

    /// Make sure the view exists and return its debugging port.
    async fn ensure(&self) -> anyhow::Result<u16> {
        self.ensure_view()?;
        let mut port = self.port.lock().await;
        if let Some(p) = *port { return Ok(p); }
        #[cfg(not(windows))]
        anyhow::bail!("agent browser control is only implemented for Windows so far");
        #[cfg(windows)]
        {
            let file = self.profile.join("EBWebView").join("DevToolsActivePort");
            for _ in 0..80 {
                if let Some(p) = std::fs::read_to_string(&file).ok().and_then(|s| s.lines().next().and_then(|l| l.trim().parse::<u16>().ok())) {
                    *port = Some(p);
                    return Ok(p);
                }
                tokio::time::sleep(Duration::from_millis(125)).await;
            }
            anyhow::bail!("the browser view did not open its control port")
        }
    }

    /// One DevTools command on the window's page.
    async fn cdp(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        let port = self.ensure().await?;
        let targets: Vec<Value> = reqwest::get(format!("http://127.0.0.1:{port}/json")).await?.json().await?;
        let ws_url = targets.iter().find(|t| t["type"] == "page").and_then(|t| t["webSocketDebuggerUrl"].as_str())
            .ok_or_else(|| anyhow::anyhow!("no page in the browser window"))?.to_string();
        let (mut ws, _) = tokio_tungstenite::connect_async(ws_url).await?;
        ws.send(Message::text(json!({"id": 1, "method": method, "params": params}).to_string())).await?;
        let reply = tokio::time::timeout(Duration::from_secs(30), async {
            while let Some(m) = ws.next().await {
                if let Message::Text(t) = m? {
                    let v: Value = serde_json::from_str(&t)?;
                    if v["id"] == 1 { return Ok::<Value, anyhow::Error>(v); }
                }
            }
            anyhow::bail!("the browser closed the connection")
        }).await.map_err(|_| anyhow::anyhow!("the browser did not answer in time"))??;
        let _ = ws.close(None).await;
        if let Some(e) = reply["error"]["message"].as_str() { anyhow::bail!("{e}"); }
        Ok(reply["result"].clone())
    }
}

#[async_trait]
impl Browser for TauriBrowser {
    async fn navigate(&self, url: &str) -> anyhow::Result<()> {
        let r = self.cdp("Page.navigate", json!({"url": url})).await?;
        if let Some(e) = r["errorText"].as_str() { anyhow::bail!("could not open the page: {e}"); }
        // Let the old document go away before trusting `readyState`.
        tokio::time::sleep(Duration::from_millis(400)).await;
        for _ in 0..60 {
            if self.eval("document.readyState").await.ok().and_then(|v| v.as_str().map(|s| s == "complete")) == Some(true) { break; }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        self.saved.set(&self.agent, &self.name, url);
        Ok(())
    }

    async fn eval(&self, js: &str) -> anyhow::Result<Value> {
        let r = self.cdp("Runtime.evaluate", json!({"expression": js, "returnByValue": true, "awaitPromise": true})).await?;
        if let Some(e) = r["exceptionDetails"]["exception"]["description"].as_str() { anyhow::bail!("{e}"); }
        Ok(r["result"]["value"].clone())
    }

    async fn screenshot(&self) -> anyhow::Result<Vec<u8>> {
        use base64::Engine;
        let r = self.cdp("Page.captureScreenshot", json!({"format": "png"})).await?;
        Ok(base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap_or(""))?)
    }

    async fn show(&self) -> anyhow::Result<()> {
        self.ensure().await.map(|_| ())
    }

    async fn set_bounds(&self, b: Option<Bounds>) -> anyhow::Result<()> {
        match b {
            Some(b) => {
                self.ensure_view()?;
                if let Some(v) = self.app.get_webview(&self.label) {
                    v.set_position(LogicalPosition::new(b.x, b.y))?;
                    v.set_size(LogicalSize::new(b.width.max(1.0), b.height.max(1.0)))?;
                    v.show()?;
                }
            }
            None => { if let Some(v) = self.app.get_webview(&self.label) { park(&v); } }
        }
        Ok(())
    }

    async fn current(&self) -> Option<(String, String)> {
        self.app.get_webview(&self.label)?;
        let v = self.eval("location.href + '\\n' + document.title").await.ok()?;
        let s = v.as_str()?;
        let (u, t) = s.split_once('\n').unwrap_or((s, ""));
        Some((u.to_string(), t.to_string()))
    }

    async fn insert_text(&self, text: &str) -> anyhow::Result<()> {
        self.cdp("Input.insertText", json!({"text": text})).await.map(|_| ())
    }

    async fn press_enter(&self) -> anyhow::Result<()> {
        for kind in ["keyDown", "keyUp"] {
            let mut p = json!({"type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "nativeVirtualKeyCode": 13});
            if kind == "keyDown" { p["text"] = json!("\r"); }
            self.cdp("Input.dispatchKeyEvent", p).await?;
        }
        Ok(())
    }
}
