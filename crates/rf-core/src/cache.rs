//! Non-persistent object cache (`WP_Object_Cache`), one per request.

use crate::Value;
use std::collections::HashMap;

#[derive(Default, Debug)]
pub struct ObjectCache {
    groups: HashMap<String, HashMap<String, Value>>,
    pub hits: u64,
    pub misses: u64,
}

fn grp(g: &str) -> &str {
    if g.is_empty() { "default" } else { g }
}

impl ObjectCache {
    /// `wp_cache_get()`.
    pub fn get(&mut self, key: &str, group: &str) -> Option<Value> {
        let r = self.groups.get(grp(group)).and_then(|m| m.get(key)).cloned();
        if r.is_some() {
            self.hits += 1;
        } else {
            self.misses += 1;
        }
        r
    }
    /// `wp_cache_set()`.
    pub fn set(&mut self, key: &str, value: Value, group: &str) {
        self.groups.entry(grp(group).to_string()).or_default().insert(key.to_string(), value);
    }
    /// `wp_cache_add()` — only if missing; returns whether added.
    pub fn add(&mut self, key: &str, value: Value, group: &str) -> bool {
        let m = self.groups.entry(grp(group).to_string()).or_default();
        if m.contains_key(key) {
            return false;
        }
        m.insert(key.to_string(), value);
        true
    }
    /// `wp_cache_replace()`.
    pub fn replace(&mut self, key: &str, value: Value, group: &str) -> bool {
        match self.groups.get_mut(grp(group)).and_then(|m| m.get_mut(key)) {
            Some(slot) => {
                *slot = value;
                true
            }
            None => false,
        }
    }
    /// `wp_cache_delete()`.
    pub fn delete(&mut self, key: &str, group: &str) -> bool {
        self.groups.get_mut(grp(group)).map(|m| m.remove(key).is_some()).unwrap_or(false)
    }
    /// `wp_cache_incr()`.
    pub fn incr(&mut self, key: &str, by: i64, group: &str) -> Option<i64> {
        let m = self.groups.get_mut(grp(group))?;
        let v = m.get_mut(key)?;
        let n = crate::php::value_intval(v) + by;
        let n = n.max(0);
        *v = Value::from(n);
        Some(n)
    }
    /// `wp_cache_flush_group()`.
    pub fn flush_group(&mut self, group: &str) {
        self.groups.remove(grp(group));
    }
    /// `wp_cache_flush()`.
    pub fn flush(&mut self) {
        self.groups.clear();
    }
    pub fn contains(&self, key: &str, group: &str) -> bool {
        self.groups.get(grp(group)).map(|m| m.contains_key(key)).unwrap_or(false)
    }
}
