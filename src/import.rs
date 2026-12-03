use crate::store::{Task, Tasks};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::HashSet;

/// A task as the webapp exports it (Backup → Export data).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebTask {
    id: String,
    title: String,
    #[serde(default)]
    completed: bool,
    parent_id: Option<String>,
    /// Subtask ids. Unlike in the task file, this list is what orders the
    /// subtasks: their order in the exported array can differ after a paste.
    #[serde(default)]
    children: Vec<String>,
}

/// Reads a webapp export. Subtasks come in the order of their parent's
/// `children` list, top-level tasks in the order of the file. The tasks get
/// new ids, the webapp's long ones stay behind.
pub fn parse_web_export(json: &str) -> Result<Tasks> {
    let web: Vec<WebTask> = serde_json::from_str(json)
        .context("not an ampfive web export (expected a JSON array of tasks)")?;
    let mut ids = HashSet::new();
    if let Some(dup) = web.iter().find(|t| !ids.insert(t.id.as_str())) {
        bail!("duplicate id {}", dup.id);
    }

    // Siblings only need the right order relative to each other, `Tasks::new`
    // does the rest: listed subtasks first, in list order ...
    let mut placed: HashSet<&str> = HashSet::new();
    let mut parents: Vec<(&str, Option<&str>)> = Vec::with_capacity(web.len());
    for t in &web {
        for child in &t.children {
            if *child != t.id && ids.contains(child.as_str()) && placed.insert(child) {
                parents.push((child, Some(&t.id)));
            }
        }
    }
    // ... then every task no list mentions, so that none gets lost.
    for t in &web {
        if placed.insert(&t.id) {
            parents.push((&t.id, t.parent_id.as_deref()));
        }
    }

    let tasks = parents
        .into_iter()
        .map(|(id, parent)| {
            let t = web.iter().find(|t| t.id == id).expect("id from web");
            Task {
                id: t.id.clone(),
                title: t.title.clone(),
                completed: t.completed,
                parent_id: parent.map(str::to_string),
            }
        })
        .collect();
    Ok(Tasks::new(tasks).with_new_ids())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Titles of the subtasks of the task titled `parent`.
    fn titles(tasks: &Tasks, parent: Option<&str>) -> Vec<String> {
        let parent = parent.map(|title| &by_title(tasks, title).id);
        tasks
            .children(parent.map(String::as_str))
            .iter()
            .map(|t| t.title.clone())
            .collect()
    }

    fn by_title<'a>(tasks: &'a Tasks, title: &str) -> &'a crate::store::Task {
        tasks.iter().find(|t| t.title == title).expect("title")
    }

    #[test]
    fn orders_subtasks_by_children_list() {
        // As after cutting "one" and pasting it behind "two" in the webapp:
        // the array still has one before two, the children list has not.
        let tasks = parse_web_export(
            r#"[
              {"id":"w","title":"Work","completed":false,"parentId":null,"children":["2","1"]},
              {"id":"1","title":"one","completed":true,"parentId":"w","children":["1a"]},
              {"id":"2","title":"two","completed":false,"parentId":"w","children":[]},
              {"id":"h","title":"Home","completed":false,"parentId":null,"children":[]},
              {"id":"1a","title":"one a","completed":false,"parentId":"1","children":[]}
            ]"#,
        )
        .unwrap();
        assert_eq!(titles(&tasks, None), ["Work", "Home"]);
        assert_eq!(titles(&tasks, Some("Work")), ["two", "one"]);
        assert_eq!(titles(&tasks, Some("one")), ["one a"]);
        assert!(by_title(&tasks, "one").completed);
    }

    #[test]
    fn gives_new_short_ids() {
        let tasks = parse_web_export(
            r#"[
              {"id":"0b9f6c1e-3c1a-4a6e-9a67-2f8d5f0f6f11","title":"a","parentId":null,
               "children":["5d0c2a77-93b4-4f0e-8f35-0a4a4f1f7c22"]},
              {"id":"5d0c2a77-93b4-4f0e-8f35-0a4a4f1f7c22","title":"b",
               "parentId":"0b9f6c1e-3c1a-4a6e-9a67-2f8d5f0f6f11","children":[]}
            ]"#,
        )
        .unwrap();
        for t in tasks.iter() {
            assert!(t.id.len() == 5 && t.id.chars().all(|c| c.is_ascii_hexdigit()));
        }
        assert_ne!(by_title(&tasks, "a").id, by_title(&tasks, "b").id);
        assert_eq!(titles(&tasks, Some("a")), ["b"]);
    }

    #[test]
    fn keeps_tasks_the_lists_do_not_mention() {
        let tasks = parse_web_export(
            r#"[
              {"id":"a","title":"a","parentId":null,"children":["a1","gone"]},
              {"id":"a2","title":"unlisted","parentId":"a"},
              {"id":"a1","title":"listed","parentId":"a"},
              {"id":"o","title":"orphan","parentId":"nowhere"}
            ]"#,
        )
        .unwrap();
        assert_eq!(titles(&tasks, None), ["a", "orphan"]);
        assert_eq!(titles(&tasks, Some("a")), ["listed", "unlisted"]);
        assert_eq!(tasks.iter().count(), 4);
    }

    #[test]
    fn rejects_other_files() {
        assert!(parse_web_export(r#"{"tasks":[]}"#).is_err());
        assert!(parse_web_export("not json").is_err());
        let dup = r#"[{"id":"a","title":"a"},{"id":"a","title":"b"}]"#;
        let err = parse_web_export(dup).unwrap_err().to_string();
        assert!(err.contains("duplicate id a"), "{err}");
    }
}
