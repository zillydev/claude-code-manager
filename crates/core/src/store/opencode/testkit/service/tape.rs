//! A recording being made of what passes between ccm and the real service, and of the rows that one stores meanwhile. It
//! keeps nothing of the machine it is made on.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use rusqlite::types::ValueRef;
use serde_json::{json, Map, Value};

use super::super::http::Asked;
use super::super::model::SCRIPT;
use super::contract::{split, swap, SESSION_VAR};
use super::play::{FOLDER, HOME, SANDBOX, TABLES};
use super::times::now_ms;
use crate::store::opencode::db;

/// Names an account or lets one in, wherever it stands.
const SECRET: [&str; 4] = ["apiKey", "credentialID", "hostname", "password"];

/// A model's script and the space before it: a playing asks no model.
static SCRIPTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"\s*{SCRIPT}")).unwrap());

#[derive(Default)]
pub(super) struct Tape {
    pub records: Vec<Value>,
    asked: u64,
    /// The folders the session was in, in the order they came.
    folders: Vec<String>,
    /// Every row as last recorded, by its table and name.
    rows: BTreeMap<(usize, String), Map<String, Value>>,
}

impl Tape {
    pub fn note(&mut self, dir: &str, fields: Value) {
        let mut record = json!({ "t": now_ms(), "dir": dir });
        record.as_object_mut().unwrap().extend(fields.as_object().cloned().unwrap_or_default());
        self.records.push(record);
    }

    /// Notes a request, and gives its number.
    pub fn asked(&mut self, asked: &Asked) -> u64 {
        self.asked += 1;
        let mut body: Value = serde_json::from_slice(&asked.body).unwrap_or(Value::Null);
        let (route, query) = split(&asked.path);
        if route.ends_with("/environment") {
            // The rest is the recorder's own, its keys and tokens included.
            body = json!({ "variables": { SESSION_VAR: body["variables"][SESSION_VAR] } });
        }
        let named = query.into_iter().find(|(key, _)| key == "location[directory]").map(|(_, folder)| folder);
        for folder in named.as_deref().into_iter().chain(body["location"]["directory"].as_str()).chain(body["directory"].as_str()) {
            if !self.folders.iter().any(|known| known == folder) {
                self.folders.push(folder.to_owned());
            }
        }
        let mut fields = json!({ "n": self.asked, "method": asked.method, "path": asked.path });
        if !body.is_null() {
            fields["body"] = body;
        }
        self.note("req", fields);
        self.asked
    }

    /// Notes the answer to request `n`, which was to `asked`.
    pub fn answered(&mut self, n: u64, asked: &Asked, status: u16, body: &[u8]) {
        let mut fields = json!({ "n": n, "status": status });
        if !body.is_empty() {
            fields["body"] = serde_json::from_slice(body).unwrap_or_else(|_| json!(String::from_utf8_lossy(body)));
        }
        if split(&asked.path).0 == "/api/skill" {
            // OpenCode's own skills hold 200 KB of text that ccm never reads.
            for skill in fields["body"]["data"].as_array_mut().into_iter().flatten() {
                skill.as_object_mut().map(|skill| skill.remove("content"));
            }
        }
        self.note("res", fields);
    }

    /// Notes how the rows of the database at `path` differ from when they were last looked at.
    pub fn look(&mut self, path: &Path) -> Result<(), String> {
        let found = db::snapshot(path, |conn| {
            let mut found = BTreeMap::new();
            for (n, (table, names)) in TABLES.iter().enumerate() {
                let mut all = conn.prepare(&format!("select * from {table}"))?;
                let columns: Vec<String> = all.column_names().into_iter().map(str::to_owned).collect();
                let mut rows = all.query([])?;
                while let Some(row) = rows.next()? {
                    let mut fields = Map::new();
                    for (n, column) in columns.iter().enumerate() {
                        fields.insert(column.clone(), read(column, row.get_ref(n)?));
                    }
                    let name: Vec<String> = names.iter().map(|name| fields[*name].to_string()).collect();
                    found.insert((n, name.join(" ")), fields);
                }
            }
            Ok(found)
        });
        let found = found.map_err(|e| format!("{e:#}"))?;
        let before = std::mem::take(&mut self.rows);
        for (key, last) in before.iter().filter(|(key, _)| !found.contains_key(*key)) {
            let (table, names) = TABLES[key.0];
            let gone: Map<_, _> = names.iter().map(|name| ((*name).to_owned(), last[*name].clone())).collect();
            self.note("row", json!({ "table": table, "gone": gone }));
        }
        for (key, now) in &found {
            let (table, names) = TABLES[key.0];
            let last = before.get(key);
            let changed = |name: &String, value: &Value| last.map_or(&Value::Null, |last| &last[name]) != value;
            if last.is_none() || now.iter().any(|(name, value)| changed(name, value)) {
                let row = now.iter().filter(|(name, value)| names.contains(&name.as_str()) || changed(name, value));
                let row: Map<_, _> = row.map(|(name, value)| (name.clone(), value.clone())).collect();
                self.note("row", json!({ "table": table, "row": row }));
            }
        }
        self.rows = found;
        Ok(())
    }

    /// Writes the recording to `out`, `home`, each folder and what lies beside them under the names every recording gives
    /// them. One that names the user's own home is refused: the service read files of theirs.
    pub fn write(&self, home: &Path, out: &Path) -> Result<(), String> {
        let mut names: Vec<(String, String)> = Vec::new();
        let mut name = |path: &Path, to: String| {
            // OpenCode names a folder as it was told, or by its real path.
            for path in [Some(path.to_path_buf()), path.canonicalize().ok()].into_iter().flatten() {
                let path = path.display().to_string();
                names.push((encoded(&path), encoded(&to)));
                names.push((path, to.clone()));
            }
        };
        name(home, HOME.to_owned());
        home.parent().into_iter().for_each(|beside| name(beside, SANDBOX.to_owned()));
        for (n, folder) in self.folders.iter().enumerate() {
            name(Path::new(folder), if n == 0 { FOLDER.to_owned() } else { format!("{FOLDER}-{}", n + 1) });
        }
        names.sort_by_key(|(path, _)| std::cmp::Reverse(path.len()));
        let text: String = self.records.iter().map(|record| format!("{}\n", clean(record, &names))).collect();
        let user = dirs::home_dir().map(|home| home.display().to_string()).unwrap_or_default();
        if let Some(line) = text.lines().find(|line| !user.is_empty() && line.contains(&user)) {
            let at = line.find(&user).unwrap_or(0);
            let named: String = line[at..].chars().take_while(|c| *c != '"').collect();
            return Err(format!("the recording names {named}: keep the service from the user's own files"));
        }
        std::fs::write(out, text).map_err(|e| format!("{}: {e}", out.display()))
    }
}

fn read(column: &str, value: ValueRef) -> Value {
    match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(n) => json!(n),
        ValueRef::Real(n) => json!(n),
        ValueRef::Text(text) => {
            let text = String::from_utf8_lossy(text);
            let nested = serde_json::from_str(&text).ok().filter(|value: &Value| value.is_object() || value.is_array());
            nested.filter(|_| column != "title").unwrap_or_else(|| json!(text))
        }
        ValueRef::Blob(_) => unreachable!("{column} is a blob in no table that is recorded"),
    }
}

fn clean(value: &Value, names: &[(String, String)]) -> Value {
    match value {
        Value::String(text) => json!(swap(&SCRIPTED.replace_all(text, ""), names.iter().map(|(from, to)| (from.as_str(), to.as_str())))),
        Value::Array(items) => items.iter().map(|item| clean(item, names)).collect(),
        Value::Object(fields) => {
            let fields = fields.iter().filter(|(key, _)| !SECRET.contains(&key.as_str()));
            Value::Object(fields.map(|(key, value)| (key.clone(), clean(value, names))).collect())
        }
        other => other.clone(),
    }
}

/// `path` as it stands in a query.
fn encoded(path: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    path.bytes().map(|b| if plain(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}
