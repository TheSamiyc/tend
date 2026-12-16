//! Search across a profile's tasks and events.

use serde::{Deserialize, Serialize};

use crate::{Event, Result, Store, Task};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SearchResults {
    pub tasks: Vec<Task>,
    pub events: Vec<Event>,
    #[serde(default)]
    pub notes: Vec<crate::Note>,
}

/// `%`, `_` and `\` match themselves.
pub(crate) fn like(word: &str) -> String {
    let mut s = String::from("%");
    for c in word.chars() {
        if matches!(c, '%' | '_' | '\\') {
            s.push('\\');
        }
        s.push(c);
    }
    s.push('%');
    s
}

impl Store {
    /// Tasks (open first) and events whose text holds every word of `query`,
    /// ignoring case. Tasks match on title, notes and tags; events on title,
    /// notes and location. At most `limit` of each.
    pub fn search(&self, query: &str, limit: usize) -> Result<SearchResults> {
        let words: Vec<String> =
            query.split_whitespace().map(|w| like(&w.trim_start_matches('#').to_lowercase())).collect();
        if words.is_empty() {
            return Ok(SearchResults::default());
        }
        let limit = limit.clamp(1, 500);
        let task_cond = |i: usize| {
            format!(
                "(lower(title) LIKE ?{i} ESCAPE '\\' OR lower(notes) LIKE ?{i} ESCAPE '\\' \
                 OR id IN (SELECT task_id FROM task_tags WHERE tag LIKE ?{i} ESCAPE '\\'))"
            )
        };
        let args: Vec<&dyn rusqlite::ToSql> = words.iter().map(|w| w as &dyn rusqlite::ToSql).collect();
        let cond: Vec<String> = (1..=words.len()).map(task_cond).collect();
        let mut tasks = self.query_tasks(&cond.join(" AND "), &args)?;
        tasks.truncate(limit);

        let event_cond: Vec<String> = (1..=words.len())
            .map(|i| {
                format!(
                    "(lower(title) LIKE ?{i} ESCAPE '\\' OR lower(notes) LIKE ?{i} ESCAPE '\\' \
                     OR lower(location) LIKE ?{i} ESCAPE '\\')"
                )
            })
            .collect();
        let events = self.query_events(&event_cond.join(" AND "), &args, limit)?;
        let notes = self.notes(Some(query.trim_start_matches('#')), limit)?;
        Ok(SearchResults { tasks, events, notes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventInput, TaskInput};

    #[test]
    fn finds_tasks_and_events_by_every_word() {
        let s = Store::open_in_memory().unwrap();
        let task = |title: &str, notes: &str, tags: &[&str]| {
            s.create_task(TaskInput {
                title: title.into(),
                notes: notes.into(),
                tags: tags.iter().map(|t| t.to_string()).collect(),
                ..Default::default()
            })
            .unwrap()
        };
        task("Pay rent", "", &["home"]);
        task("Call landlord", "about the RENT increase", &[]);
        task("Buy milk", "", &["errands"]);
        task("100% done", "", &[]);
        s.create_event(EventInput {
            title: "Viewing".into(),
            location: "Rent office".into(),
            start: "2026-12-20T10:00".into(),
            ..Default::default()
        })
        .unwrap();
        let r = s.search("rent", 50).unwrap();
        let mut titles: Vec<_> = r.tasks.iter().map(|t| t.title.as_str()).collect();
        titles.sort();
        assert_eq!(titles, vec!["Call landlord", "Pay rent"]);
        assert_eq!(r.events.len(), 1);
        // Every word must match; tags count, with or without '#'.
        assert_eq!(s.search("rent #home", 50).unwrap().tasks.len(), 1);
        assert_eq!(s.search("errands", 50).unwrap().tasks[0].title, "Buy milk");
        // Wildcards are plain characters.
        assert_eq!(s.search("%", 50).unwrap().tasks.len(), 1);
        assert!(s.search("   ", 50).unwrap().tasks.is_empty());
    }
}
