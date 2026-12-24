//! Pages: dashboards and documents an agent makes. A page opens full screen in the app, at `/pages/<id>`,
//! and the agent can update it later (same id), so it stays live. Markdown pages render like replies
//! (tables, ```chart and ```mermaid blocks); HTML pages run in a sandbox with no access to KochuKunj.
use crate::runtime::Runtime;
use crate::store::{now_ms, Page};
use serde_json::{json, Value};
use crate::tool::{ok, fail};
use std::sync::Arc;

pub const NAMES: [&str; 3] = ["save_page", "list_pages", "read_page"];
pub const MAX_BYTES: usize = 2_000_000;
const MAX_PER_AGENT: usize = 200;

pub fn tools() -> Vec<Value> {
    vec![
        json!({"name":"save_page","description":"Create or update a page: a dashboard or document that opens full screen in KochuKunj and can be shared by link. Use `markdown` (headings, tables, ```chart JSON blocks, ```mermaid diagrams) unless you need a custom layout, then `html` (a whole document; it runs sandboxed, with no network access to KochuKunj). Pass `id` to update a page you made before. Returns the link: put it in your reply as [Title](/pages/<id>).",
            "inputSchema":{"type":"object","properties":{
                "id":{"type":"string","description":"An existing page's id, to update it"},
                "title":{"type":"string"},
                "kind":{"type":"string","enum":["markdown","html"],"description":"Default markdown"},
                "content":{"type":"string"}},
              "required":["title","content"]}}),
        json!({"name":"list_pages","description":"Your pages: id, title, kind, last update.","inputSchema":{"type":"object","properties":{}}}),
        json!({"name":"read_page","description":"Read one of your pages' content, to change it.","inputSchema":{"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}}),
    ]
}


pub fn valid_id(id: &str) -> bool { !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') }

pub fn call(rt: &Arc<Runtime>, agent_id: &str, name: &str, args: &Value) -> Value {
    match name {
        "list_pages" => {
            let v: Vec<Value> = rt.store.pages(Some(agent_id)).iter().map(|p| json!({"id": p.id, "title": p.title, "kind": p.kind, "updated_ms": p.updated, "link": format!("/pages/{}", p.id)})).collect();
            ok(serde_json::to_string(&v).unwrap_or_default())
        }
        "read_page" => match rt.store.page(args["id"].as_str().unwrap_or("")) {
            Some(p) if p.agent_id == agent_id => ok(json!({"id": p.id, "title": p.title, "kind": p.kind, "content": p.content}).to_string()),
            _ => fail("No such page of yours. Call list_pages."),
        },
        _ => {
            let title = args["title"].as_str().unwrap_or("").trim();
            let content = args["content"].as_str().unwrap_or("");
            let kind = args["kind"].as_str().unwrap_or("markdown");
            if title.is_empty() || title.chars().count() > 120 { return fail("Give the page a title (at most 120 characters)."); }
            if content.trim().is_empty() { return fail("The page has no content."); }
            if content.len() > MAX_BYTES { return fail(format!("The page is too large (at most {} MB).", MAX_BYTES / 1_000_000)); }
            if !matches!(kind, "markdown" | "html") { return fail("kind is markdown or html."); }
            let now = now_ms();
            let page = match args["id"].as_str().filter(|s| !s.is_empty()) {
                Some(id) => match rt.store.page(id) {
                    Some(p) if p.agent_id == agent_id => Page { title: title.into(), kind: kind.into(), content: content.into(), updated: now, ..p },
                    Some(_) => return fail("That page belongs to another agent."),
                    None => return fail("No such page. Leave out id to make a new one."),
                },
                None => {
                    if rt.store.pages(Some(agent_id)).len() >= MAX_PER_AGENT { return fail("You have too many pages. Update one instead."); }
                    Page { id: crate::store::new_id()[..12].to_string(), agent_id: agent_id.into(), title: title.into(), kind: kind.into(), content: content.into(), created: now, updated: now }
                }
            };
            match rt.store.save_page(&page) {
                Ok(()) => ok(format!("Saved. Link: /pages/{} (write it as [{}](/pages/{}) in your reply).", page.id, page.title, page.id)),
                Err(e) => fail(e.to_string()),
            }
        }
    }
}
