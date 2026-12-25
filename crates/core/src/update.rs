//! "Check for updates": ask GitHub for the newest release and compare it with this build.
//! Nothing about the user or their data is sent, only a plain request for the public release.
use serde::Serialize;

const REPO: &str = "AbyvargheseMandapathel/kochukunj";

#[derive(Serialize)]
pub struct UpdateInfo { pub current: String, pub latest: Option<String>, pub newer: bool, pub url: String, pub notes: String }

fn parts(v: &str) -> Vec<u64> { v.trim_start_matches('v').split(['.', '-']).map_while(|p| p.parse().ok()).collect() }

pub async fn check() -> anyhow::Result<UpdateInfo> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let page = format!("https://github.com/{REPO}/releases");
    let res = reqwest::Client::new().get(format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .header("User-Agent", "kochukunj-update-check").header("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15)).send().await?;
    if res.status() == reqwest::StatusCode::NOT_FOUND { return Ok(UpdateInfo { current, latest: None, newer: false, url: page, notes: String::new() }); }
    if !res.status().is_success() { anyhow::bail!("GitHub answered {}", res.status()); }
    let v: serde_json::Value = res.json().await?;
    let tag = v["tag_name"].as_str().unwrap_or("").to_string();
    let newer = parts(&tag) > parts(&current);
    Ok(UpdateInfo { url: v["html_url"].as_str().unwrap_or(&page).to_string(), notes: v["body"].as_str().unwrap_or("").chars().take(600).collect(), latest: Some(tag), newer, current })
}
