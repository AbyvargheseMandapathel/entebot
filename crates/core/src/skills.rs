//! Skills: folders with a `SKILL.md` (instructions for one kind of task, plus any scripts or references
//! it needs), kept in one library and switched on per agent.
//!
//! An enabled skill is copied into the agent's workspace under `.agents/skills/<slug>/`, where every
//! backend can read it with its own file tools, and the agent is told which skills it has and when to
//! read them. Only the short description is sent up front; the agent opens SKILL.md when a task needs it.
use serde::Serialize;
use std::path::{Path, PathBuf};

pub const DIR_IN_WORKSPACE: &str = ".agents/skills";
const MARKER: &str = ".ente-skill"; // marks copies Ente manages, so it never deletes a folder the agent made
const MAX_FILES: usize = 300;
const MAX_BYTES: u64 = 25 * 1024 * 1024;
pub const MAX_SKILL_MD: usize = 200_000;

#[derive(Clone, Debug, Serialize)]
pub struct Skill { pub slug: String, pub name: String, pub description: String, pub files: usize }

pub fn valid_slug(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && !s.starts_with('-')
}

/// A slug from a name: "PDF tools" -> "pdf-tools".
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() { out.push(c); } else if !out.ends_with('-') && !out.is_empty() { out.push('-'); }
    }
    out.trim_matches('-').chars().take(64).collect()
}

/// `name` and `description` from the YAML front matter at the top of SKILL.md.
pub fn front_matter(md: &str) -> (Option<String>, Option<String>) {
    let mut lines = md.lines();
    if lines.next().map(str::trim) != Some("---") { return (None, None); }
    let (mut name, mut desc) = (None, None);
    for l in lines {
        if l.trim() == "---" { break; }
        if let Some((k, v)) = l.split_once(':') {
            let v = v.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
            match k.trim() { "name" if !v.is_empty() => name = Some(v), "description" if !v.is_empty() => desc = Some(v), _ => {} }
        }
    }
    (name, desc)
}

fn count_files(dir: &Path) -> usize {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| {
        let p = e.path();
        if p.is_dir() { count_files(&p) } else { 1 }
    }).sum()
}

pub fn list(lib: &Path) -> Vec<Skill> {
    let mut v: Vec<Skill> = std::fs::read_dir(lib).into_iter().flatten().flatten().filter_map(|e| {
        let slug = e.file_name().to_string_lossy().to_string();
        if !valid_slug(&slug) || !e.path().is_dir() { return None; }
        let md = std::fs::read_to_string(e.path().join("SKILL.md")).ok()?;
        let (name, description) = front_matter(&md);
        Some(Skill { name: name.unwrap_or_else(|| slug.clone()), description: description.unwrap_or_default(), files: count_files(&e.path()), slug })
    }).collect();
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

pub fn read(lib: &Path, slug: &str) -> anyhow::Result<String> {
    if !valid_slug(slug) { anyhow::bail!("bad skill id"); }
    Ok(std::fs::read_to_string(lib.join(slug).join("SKILL.md"))?)
}

/// Create or replace a skill's SKILL.md. Other files in its folder stay.
pub fn write(lib: &Path, slug: &str, content: &str) -> anyhow::Result<()> {
    if content.len() > MAX_SKILL_MD { anyhow::bail!("SKILL.md is too large (at most {} KB).", MAX_SKILL_MD / 1000); }
    if front_matter(content).1.is_none() { anyhow::bail!("SKILL.md needs a name and description at the top, like:\n---\nname: my-skill\ndescription: When to use this skill\n---"); }
    if !valid_slug(slug) { anyhow::bail!("Use lowercase letters, digits and dashes for the skill name."); }
    let dir = lib.join(slug);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("SKILL.md"), content)?;
    Ok(())
}

pub fn delete(lib: &Path, slug: &str) -> anyhow::Result<()> {
    if !valid_slug(slug) { anyhow::bail!("bad skill id"); }
    let d = lib.join(slug);
    if d.exists() { std::fs::remove_dir_all(d)?; }
    Ok(())
}

/// Copy a folder, skipping links (they could point anywhere), within the file and size limits.
fn copy_tree(from: &Path, to: &Path, files: &mut usize, bytes: &mut u64) -> anyhow::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let ft = e.file_type()?;
        if ft.is_symlink() { continue; }
        let name = e.file_name();
        if name == ".git" || name == "node_modules" { continue; }
        let (src, dst) = (e.path(), to.join(&name));
        if ft.is_dir() { copy_tree(&src, &dst, files, bytes)?; continue; }
        *files += 1;
        *bytes += e.metadata()?.len();
        if *files > MAX_FILES || *bytes > MAX_BYTES { anyhow::bail!("the skill folder is too large (at most {MAX_FILES} files and {} MB)", MAX_BYTES / 1024 / 1024); }
        std::fs::copy(&src, &dst)?;
    }
    Ok(())
}

/// Add a skill from a folder on this computer that holds SKILL.md. Returns its slug.
pub fn import(lib: &Path, src: &Path) -> anyhow::Result<String> {
    let md = std::fs::read_to_string(src.join("SKILL.md")).map_err(|_| anyhow::anyhow!("no SKILL.md in {}", src.display()))?;
    let (name, desc) = front_matter(&md);
    if desc.is_none() { anyhow::bail!("SKILL.md in {} has no description in its front matter", src.display()); }
    let from_folder = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let slug = slugify(name.as_deref().unwrap_or(&from_folder));
    if !valid_slug(&slug) { anyhow::bail!("could not make an id from the skill's name"); }
    let tmp = lib.join(format!(".import-{}", uuid::Uuid::new_v4().simple()));
    let r = copy_tree(src, &tmp, &mut 0, &mut 0);
    if let Err(e) = r { let _ = std::fs::remove_dir_all(&tmp); return Err(e); }
    let dst = lib.join(&slug);
    if dst.exists() { std::fs::remove_dir_all(&dst)?; }
    std::fs::rename(&tmp, &dst)?;
    Ok(slug)
}

/// Make the agent's workspace hold exactly its enabled skills (only folders Ente put there are removed).
pub fn sync(lib: &Path, workspace: &Path, enabled: &[String]) -> anyhow::Result<()> {
    let target = workspace.join(DIR_IN_WORKSPACE);
    if let Ok(rd) = std::fs::read_dir(&target) {
        for e in rd.flatten() {
            let slug = e.file_name().to_string_lossy().to_string();
            if e.path().join(MARKER).exists() && !enabled.contains(&slug) { let _ = std::fs::remove_dir_all(e.path()); }
        }
    }
    for slug in enabled.iter().filter(|s| valid_slug(s)) {
        let src = lib.join(slug);
        if !src.join("SKILL.md").exists() { continue; }
        let dst = target.join(slug);
        if dst.exists() && !dst.join(MARKER).exists() { continue; } // the agent's own folder of that name wins
        if dst.exists() { std::fs::remove_dir_all(&dst)?; }
        copy_tree(&src, &dst, &mut 0, &mut 0)?;
        std::fs::write(dst.join(MARKER), "Managed by Ente: edit the skill in Ente, changes here are replaced.\n")?;
    }
    Ok(())
}

/// What the agent is told about its skills, or "" when it has none.
pub fn prompt_block(lib: &Path, enabled: &[String]) -> String {
    let all = list(lib);
    let mine: Vec<&Skill> = all.iter().filter(|s| enabled.contains(&s.slug)).collect();
    if mine.is_empty() { return String::new(); }
    let mut s = String::from("You have skills: instructions for specific kinds of tasks, in your workspace. When a task matches a skill's description, read its SKILL.md first and follow it (it may point to other files in the same folder).\n");
    for k in mine {
        s.push_str(&format!("- {} ({}/{}/SKILL.md): {}\n", k.name, DIR_IN_WORKSPACE, k.slug, k.description));
    }
    s
}

pub fn library(workspaces: &Path) -> PathBuf {
    workspaces.parent().map(|p| p.join("skills")).unwrap_or_else(|| PathBuf::from("skills"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_front_matter() {
        let (n, d) = front_matter("---\nname: pdf-tools\ndescription: \"Fill and merge PDFs\"\n---\n# PDF\n");
        assert_eq!(n.as_deref(), Some("pdf-tools"));
        assert_eq!(d.as_deref(), Some("Fill and merge PDFs"));
        assert_eq!(front_matter("# no front matter").1, None);
    }
    #[test]
    fn slugs() {
        assert_eq!(slugify("PDF tools!"), "pdf-tools");
        assert!(valid_slug("a-1") && !valid_slug("A") && !valid_slug("../x") && !valid_slug("-x") && !valid_slug(""));
    }
    #[test]
    fn sync_adds_and_removes_only_managed_copies() {
        let root = std::env::temp_dir().join(format!("ente-skills-{}", uuid::Uuid::new_v4().simple()));
        let (lib, ws) = (root.join("lib"), root.join("ws"));
        write(&lib, "one", "---\ndescription: first\n---\nbody").unwrap();
        write(&lib, "two", "---\ndescription: second\n---\nbody").unwrap();
        std::fs::create_dir_all(ws.join(DIR_IN_WORKSPACE).join("mine")).unwrap(); // the agent's own
        sync(&lib, &ws, &["one".into(), "two".into()]).unwrap();
        assert!(ws.join(".agents/skills/two/SKILL.md").exists());
        sync(&lib, &ws, &["one".into()]).unwrap();
        assert!(!ws.join(".agents/skills/two").exists());
        assert!(ws.join(".agents/skills/one/SKILL.md").exists() && ws.join(".agents/skills/mine").exists());
        assert!(prompt_block(&lib, &["one".into()]).contains(".agents/skills/one/SKILL.md): first"));
        let _ = std::fs::remove_dir_all(root);
    }
}
