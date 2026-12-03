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
/// `children` list, top-level tasks in the order of the file.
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
    Ok(Tasks::new(tasks))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(tasks: &Tasks, parent: Option<&str>) -> Vec<String> {
        tasks
            .children(parent)
            .iter()
            .map(|t| t.title.clone())
            .collect()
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
        assert_eq!(titles(&tasks, Some("w")), ["two", "one"]);
        assert_eq!(titles(&tasks, Some("1")), ["one a"]);
        assert!(tasks.get("1").unwrap().completed);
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
