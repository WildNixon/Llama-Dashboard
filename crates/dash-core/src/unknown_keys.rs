//! Keys in a project file that mean nothing. The project works without them, but someone wrote them for a reason, so each
//! is named with its line and, where that can be told, with what was meant.
use dash_data::bench::is_flag;
use toml_edit::{Document, Item, TableLike};

/// What a key may hold.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Number,
    Texts,
    /// Looked at by the reader itself, which makes an error of a wrong value.
    Checked,
}
use Kind::*;

type Keys = &'static [(&'static str, Kind)];

const PROJECT: Keys = &[
    ("name", Text),
    ("engine", Text),
    ("auto_restart", Checked),
    ("allow_unattended", Checked),
    ("blocked_by", Texts),
    ("profile", Checked),
];
const PROFILE: Keys = &[
    ("description", Text),
    ("load_timeout_s", Number),
    ("models_max", Checked),
    ("flags", Checked),
    ("models", Checked),
    ("blocked_by", Texts),
    ("refuse_if_shiro_running", Checked),
];
const MODEL: Keys = &[
    ("role", Text),
    ("id", Checked),
    ("ctx", Checked),
    ("slots", Checked),
    ("flags", Checked),
    ("min_tps", Number),
];
/// Where each kind of key belongs, in words.
const PLACES: [(Keys, &str); 3] = [
    (PROJECT, "at the top of the file"),
    (PROFILE, "in the profile"),
    (MODEL, "in the entry of a model"),
];
/// Names people write for something this file calls otherwise.
const MEANT: &[(&str, &str)] = &[
    ("cache-type", "cache-type-k and cache-type-v in flags"),
    ("ctx-size", "ctx in the entry of a model"),
    ("c", "ctx in the entry of a model"),
    ("context", "ctx in the entry of a model"),
    ("parallel", "slots in the entry of a model"),
    ("np", "slots in the entry of a model"),
];

/// Empty when the text is no TOML: that is an error of its own.
pub fn unknown_keys(text: &str) -> Vec<String> {
    let Ok(doc) = Document::parse(text) else {
        return vec![];
    };
    let mut found = Found { text, all: vec![] };
    found.look(doc.as_table(), PROJECT, "");
    let profiles = doc.get("profile").and_then(Item::as_table_like);
    for (name, p) in profiles.iter().flat_map(|p| p.iter()) {
        let Some(p) = p.as_table_like() else { continue };
        let whose = format!(" in profile {name}");
        found.look(p, PROFILE, &whose);
        found.flags(p, &whose);
        for m in models(p) {
            let id = m.get("id").and_then(Item::as_str).unwrap_or("a model");
            let whose = format!(" in the entry of {id} in profile {name}");
            found.look(m, MODEL, &whose);
            found.flags(m, &whose);
        }
    }
    found.all.sort_by_key(|w| w.0);
    let said = found.all.into_iter();
    said.map(|(line, text)| format!("Line {line}: {text}"))
        .collect()
}

fn models(profile: &dyn TableLike) -> Vec<&dyn TableLike> {
    match profile.get("models") {
        Some(Item::ArrayOfTables(a)) => a.iter().map(|t| t as &dyn TableLike).collect(),
        Some(Item::Value(toml_edit::Value::Array(a))) => a
            .iter()
            .filter_map(|v| v.as_inline_table())
            .map(|t| t as &dyn TableLike)
            .collect(),
        _ => vec![],
    }
}

struct Found<'a> {
    text: &'a str,
    all: Vec<(usize, String)>,
}

impl Found<'_> {
    fn add(&mut self, t: &dyn TableLike, key: &str, what: String) {
        let at = t.get_key_value(key).and_then(|(k, _)| k.span());
        let before = self.text.get(..at.map_or(0, |s| s.start));
        let line = before.unwrap_or_default().matches('\n').count() + 1;
        self.all.push((line, what));
    }

    fn look(&mut self, t: &dyn TableLike, known: Keys, whose: &str) {
        for (key, item) in t.iter() {
            let Some((_, kind)) = known.iter().find(|k| k.0 == key) else {
                let meant = meant(key, known)
                    .map(|m| format!(" {m}"))
                    .unwrap_or_default();
                let text = format!("\"{key}\"{whose} means nothing and is left out.{meant}");
                self.add(t, key, text);
                continue;
            };
            let must = match kind {
                Text if !item.is_str() => "a text in quotes",
                Number
                    if !item
                        .as_float()
                        .or(item.as_integer().map(|n| n as f64))
                        .is_some_and(|n| n > 0.0) =>
                {
                    "a number above 0"
                }
                Texts if !is_list_of_texts(item) => "a list of names, such as [\"group\"]",
                _ => continue,
            };
            let text = format!("\"{key}\"{whose} is left out, because it must be {must}.");
            self.add(t, key, text);
        }
    }

    /// Flags go to llama-server as they are, and most of them are its own business. These it surely does not know.
    fn flags(&mut self, t: &dyn TableLike, whose: &str) {
        let Some(flags) = t.get("flags").and_then(Item::as_table_like) else {
            return;
        };
        for (key, _) in flags.iter() {
            let ours = MODEL.iter().any(|k| k.0 == key);
            let meant = match MEANT.iter().find(|m| m.0 == key) {
                Some(m) if key == "cache-type" => m.1.trim_end_matches(" in flags"),
                _ if ours => "it in the entry of a model, outside flags",
                _ => continue,
            };
            let text = format!(
                "\"{key}\" in the flags{whose} is no flag of llama-server, which may not start with it. Write {meant}."
            );
            self.add(flags, key, text);
        }
    }
}

fn is_list_of_texts(item: &Item) -> bool {
    item.as_array()
        .is_some_and(|a| a.iter().all(|v| v.is_str()))
}

/// What the writer of an unknown key had in mind, as a sentence.
fn meant(key: &str, here: Keys) -> Option<String> {
    let plain = key.trim_start_matches('-');
    if let Some(m) = MEANT.iter().find(|m| m.0 == plain) {
        return Some(format!("Write {}.", m.1));
    }
    if let Some(p) = PLACES.iter().find(|p| p.0.iter().any(|k| k.0 == plain)) {
        return Some(format!("It belongs {}.", p.1));
    }
    if is_flag(plain) {
        return Some(format!(
            "A flag of llama-server goes into flags = {{ {plain} = … }}."
        ));
    }
    let plain = plain.to_lowercase().replace('-', "_");
    // A slip of the pen, or a plural: at most one letter in three is wrong.
    let near = |keys: Keys| {
        let all = keys.iter().map(|k| (distance(&plain, k.0), k.0));
        all.min().filter(|(d, k)| d * 3 <= k.len())
    };
    if let Some((_, k)) = near(here) {
        return Some(format!("Did you mean \"{k}\"?"));
    }
    let elsewhere = PLACES.iter().filter_map(|p| near(p.0).map(|n| (n, p.1)));
    let ((_, k), place) = elsewhere.min()?;
    Some(format!("Did you mean \"{k}\"? It belongs {place}."))
}

/// Letters to add, drop or change to turn one word into the other.
fn distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.bytes().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.bytes().enumerate() {
            let changed = corner + usize::from(x != y);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_named_with_its_line_and_what_was_meant() {
        let text = r#"name = "One"
auto_restarts = true
blocked_by = "shiro"
ctx = 5
zzz = 1

[profile.p]
descripton = "x"
cache-type = "q8_0"
cache-ram = 2048
engine = "new"
load_timeout_s = "60"
flags = { cache-type = "q8_0", cache-reuse = 256, ctx = 9 }
models = [
  { id = "A", ctx = 8192, slot = 1 },
  { id = "B", parallel = 2, flags = { mlock = true } , ngl = 99 },
]

[[profile.q.models]]
id = "C"
min_tps = -1
[profile.q.models.extra]
a = 1

[profiles.r]
"#;
        let want = [
            "Line 2: \"auto_restarts\" means nothing and is left out. Did you mean \"auto_restart\"?",
            "Line 3: \"blocked_by\" is left out, because it must be a list of names, such as [\"group\"].",
            "Line 4: \"ctx\" means nothing and is left out. It belongs in the entry of a model.",
            "Line 5: \"zzz\" means nothing and is left out.",
            "Line 8: \"descripton\" in profile p means nothing and is left out. Did you mean \"description\"?",
            "Line 9: \"cache-type\" in profile p means nothing and is left out. Write cache-type-k and cache-type-v in flags.",
            "Line 10: \"cache-ram\" in profile p means nothing and is left out. A flag of llama-server goes into flags = { cache-ram = … }.",
            "Line 11: \"engine\" in profile p means nothing and is left out. It belongs at the top of the file.",
            "Line 12: \"load_timeout_s\" in profile p is left out, because it must be a number above 0.",
            "Line 13: \"cache-type\" in the flags in profile p is no flag of llama-server, which may not start with it. Write cache-type-k and cache-type-v.",
            "Line 13: \"ctx\" in the flags in profile p is no flag of llama-server, which may not start with it. Write it in the entry of a model, outside flags.",
            "Line 15: \"slot\" in the entry of A in profile p means nothing and is left out. Did you mean \"slots\"?",
            "Line 16: \"parallel\" in the entry of B in profile p means nothing and is left out. Write slots in the entry of a model.",
            "Line 16: \"ngl\" in the entry of B in profile p means nothing and is left out. A flag of llama-server goes into flags = { ngl = … }.",
            "Line 21: \"min_tps\" in the entry of C in profile q is left out, because it must be a number above 0.",
            "Line 22: \"extra\" in the entry of C in profile q means nothing and is left out.",
            "Line 25: \"profiles\" means nothing and is left out. Did you mean \"profile\"?",
        ];
        assert_eq!(unknown_keys(text), want);
    }

    #[test]
    fn a_good_file_has_none() {
        let text = include_str!("../../../projects/novel-foundry.toml");
        assert_eq!(unknown_keys(text), Vec::<String>::new());
        assert_eq!(unknown_keys("name = "), Vec::<String>::new());
    }
}
