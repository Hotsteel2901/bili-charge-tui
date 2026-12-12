//! The public Browser remains a small selection model. The interactive path reuses
//! an append-only folded index, and never formats rows outside the viewport.
use super::*;
#[derive(Default)]
pub struct Browser {
    pub filter: String,
    pub selected: HashSet<String>,
    pub cursor: usize,
}
impl Browser {
    pub fn visible<'a>(&self, r: &'a Report) -> Vec<&'a Part> {
        let query = self.filter.to_lowercase();
        r.parts
            .iter()
            .filter(|p| {
                query.is_empty()
                    || p.title.to_lowercase().contains(&query)
                    || p.bv.to_lowercase().contains(&query)
            })
            .collect()
    }
    pub fn mark(&mut self, r: &Report, key: char) {
        let mut index = Index::default();
        index.query(&self.filter);
        index.extend(r);
        self.mark_indexed(&index, key);
    }
    pub(super) fn mark_indexed(&mut self, index: &Index, key: char) {
        let mut toggle = |id: &str| {
            if !self.selected.remove(id) {
                self.selected.insert(id.to_string());
            }
        };
        match key {
            ' ' => {
                if let Some(r) = index.row(self.cursor) {
                    toggle(&r.key)
                }
            }
            'a' => self
                .selected
                .extend((0..index.len()).filter_map(|i| index.row(i).map(|r| r.key.clone()))),
            'i' => {
                for i in 0..index.len() {
                    if let Some(r) = index.row(i) {
                        toggle(&r.key);
                    }
                }
            }
            _ => {}
        }
    }
}

pub(super) struct Row {
    pub key: String,
    pub date: String,
    pub position: usize,
    search: String,
}
#[derive(Default)]
pub(super) struct Index {
    pub rows: Vec<Row>,
    by_id: HashMap<String, usize>,
    query: String,
    filtered: Vec<usize>,
}
impl Index {
    pub fn extend(&mut self, r: &Report) {
        for p in &r.parts[self.rows.len()..] {
            let position = self.rows.len();
            let key = p.key();
            let date = chrono::DateTime::from_timestamp(p.date, 0)
                .map(|d| d.format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "未知日期".into());
            let search = format!("{}\n{}", p.title, p.bv).to_lowercase();
            if !self.query.is_empty() && search.contains(&self.query) {
                self.filtered.push(position);
            }
            self.by_id.insert(key.clone(), position);
            self.rows.push(Row {
                key,
                position,
                date,
                search,
            });
        }
    }
    pub fn query(&mut self, raw: &str) {
        let q = raw.to_lowercase();
        if q == self.query {
            return;
        }
        if !self.query.is_empty() && q.starts_with(&self.query) {
            self.filtered.retain(|i| self.rows[*i].search.contains(&q));
        } else {
            self.filtered.clear();
            if !q.is_empty() {
                self.filtered.extend(
                    self.rows
                        .iter()
                        .filter(|r| r.search.contains(&q))
                        .map(|r| r.position),
                );
            }
        }
        self.query = q;
    }
    pub fn len(&self) -> usize {
        if self.query.is_empty() {
            self.rows.len()
        } else {
            self.filtered.len()
        }
    }
    pub fn pos(&self, k: &str) -> Option<usize> {
        self.by_id.get(k).copied()
    }
    pub fn visible_pos(&self, k: &str) -> Option<usize> {
        let pos = self.pos(k)?;
        if self.query.is_empty() {
            Some(pos)
        } else {
            self.filtered.binary_search(&pos).ok()
        }
    }
    pub fn row(&self, cur: usize) -> Option<&Row> {
        self.rows.get(if self.query.is_empty() {
            cur
        } else {
            *self.filtered.get(cur)?
        })
    }
}
