//! Rewriting `profiles.json` and `projects/*.toml`. Text in, text out: `Registry::change` reads and writes the files.
use super::{DEFAULT_TIMEOUT_S, Loaded};
use dash_types::ProfileModel;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use toml_edit::{DocumentMut, InlineTable, Item, Table, TableLike, value};

const GONE: &str = "the profile has gone from the file";

/// One change to the profiles of one file. Everything else in the file stays as it was.
pub(crate) enum Change<'a> {
    /// A model's context and slots in one profile.
    Settings {
        profile: &'a str,
        model: &'a str,
        ctx: u64,
        slots: Option<u32>,
    },
    /// A new profile. Only profiles.json takes one.
    Add {
        name: &'a str,
        models: &'a [ProfileModel],
        description: &'a str,
    },
    Copy {
        from: &'a str,
        name: &'a str,
        description: &'a str,
    },
    Rename {
        from: &'a str,
        to: &'a str,
    },
    Delete(&'a str),
}

pub(super) fn json(text: &str, change: &Change) -> Result<String, String> {
    let mut all = match serde_json::from_str(text) {
        Ok(Value::Object(m)) => m,
        Ok(_) => return Err("top level must be an object".into()),
        Err(e) => return Err(e.to_string()),
    };
    match *change {
        Change::Settings {
            profile,
            model,
            ctx,
            slots,
        } => {
            let models = all
                .get_mut(profile)
                .and_then(|p| p.get_mut("models"))
                .and_then(Value::as_array_mut);
            for m in models
                .into_iter()
                .flatten()
                .filter_map(Value::as_object_mut)
                .filter(|m| m.get("id").and_then(Value::as_str) == Some(model))
            {
                m.insert("ctx".into(), ctx.into());
                match slots {
                    Some(n) => _ = m.insert("slots".into(), n.into()),
                    None => _ = m.shift_remove("slots"),
                }
            }
        }
        Change::Add {
            name,
            models,
            description,
        } => {
            let models: Vec<Value> = models.iter().map(json_model).collect();
            let new = json!({"description": description, "models": models, "load_timeout_s": DEFAULT_TIMEOUT_S});
            all.insert(name.into(), new);
        }
        Change::Copy {
            from,
            name,
            description,
        } => {
            let old = all.get(from).filter(|p| p.is_object());
            let mut new = old.ok_or(GONE)?.clone();
            new["description"] = description.into();
            all.insert(name.into(), new);
        }
        Change::Rename { from, to } => {
            if !all.contains_key(from) {
                return Err(GONE.into());
            }
            // Built again, so that it keeps its place.
            let renamed = |(k, v)| (if k == from { to.into() } else { k }, v);
            all = all.into_iter().map(renamed).collect();
        }
        Change::Delete(name) => _ = all.shift_remove(name).ok_or(GONE)?,
    }
    serde_json::to_string_pretty(&all).map_err(|e| e.to_string())
}

fn json_model(m: &ProfileModel) -> Value {
    let mut row = Map::new();
    row.insert("id".into(), m.id.as_str().into());
    if let Some(n) = m.ctx {
        row.insert("ctx".into(), n.into());
    }
    if let Some(n) = m.slots {
        row.insert("slots".into(), n.into());
    }
    row.into()
}

pub(super) fn toml(text: &str, change: &Change) -> Result<String, String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let profiles = doc
        .get_mut("profile")
        .and_then(Item::as_table_like_mut)
        .ok_or(GONE)?;
    match *change {
        Change::Settings {
            profile,
            model,
            ctx,
            slots,
        } => {
            let models = profiles
                .get_mut(profile)
                .and_then(|p| p.get_mut("models"))
                .ok_or(GONE)?;
            set_model(models, model, ctx, slots)?;
        }
        Change::Add { .. } => return Err("a new profile goes into profiles.json".into()),
        Change::Copy {
            from,
            name,
            description,
        } => {
            let mut new = profiles.get(from).ok_or(GONE)?.clone();
            to_the_end_of_file(&mut new);
            if let Item::Table(t) = &mut new {
                t.decor_mut().set_prefix("\n");
            }
            if let Some(t) = new.as_table_like_mut() {
                put(t, "description", description);
            }
            profiles.insert(name, new);
        }
        Change::Rename { from, to } => {
            let it = profiles.remove(from).ok_or(GONE)?;
            profiles.insert(to, it);
        }
        Change::Delete(name) => _ = profiles.remove(name).ok_or(GONE)?,
    }
    Ok(doc.to_string())
}

/// `models` is a list of tables in braces, or tables of their own.
fn set_model(models: &mut Item, id: &str, ctx: u64, slots: Option<u32>) -> Result<(), String> {
    let ctx = i64::try_from(ctx).map_err(|e| e.to_string())?;
    let set = |t: &mut dyn TableLike| {
        if t.get("id").and_then(Item::as_str) != Some(id) {
            return;
        }
        put(t, "ctx", ctx);
        match slots {
            Some(n) => put(t, "slots", i64::from(n)),
            None => _ = t.remove("slots"),
        }
    };
    if let Some(a) = models.as_array_mut() {
        a.iter_mut()
            .filter_map(|v| v.as_inline_table_mut())
            .for_each(|t| set(t));
    } else if let Some(a) = models.as_array_of_tables_mut() {
        a.iter_mut().for_each(|t| set(t));
    }
    Ok(())
}

fn put(t: &mut dyn TableLike, key: &str, new: impl Into<toml_edit::Value>) {
    let mut new = new.into();
    // Only the value is replaced: line breaks and comments before it belong to the key.
    if let Some(old) = t.get_mut(key).and_then(Item::as_value_mut) {
        *new.decor_mut() = old.decor().clone();
        *old = new;
    } else {
        t.insert(key, Item::Value(new));
    }
}

/// Moves a copied table, and the tables inside it, behind everything else in the file.
fn to_the_end_of_file(item: &mut Item) {
    match item {
        Item::Table(t) => {
            t.set_position(Some(isize::MAX));
            t.iter_mut().for_each(|(_, v)| to_the_end_of_file(v));
        }
        Item::ArrayOfTables(a) => a.iter_mut().for_each(|t| {
            t.set_position(Some(isize::MAX));
            t.iter_mut().for_each(|(_, v)| to_the_end_of_file(v));
        }),
        _ => {}
    }
}

/// All of profiles.json as one project file.
pub(super) fn imported(l: &Loaded) -> String {
    let mut doc = DocumentMut::new();
    doc.decor_mut()
        .set_prefix("# Made from profiles.json, which is unchanged. Edit this file from now on.\n");
    doc["name"] = value("Imported profiles");
    doc["auto_restart"] = value(false);
    doc["allow_unattended"] = value(false);
    let mut profiles = Table::new();
    profiles.set_implicit(true);
    let table = |m: &BTreeMap<String, String>| {
        m.iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect::<InlineTable>()
    };
    for p in &l.project.profiles {
        let mut t = Table::new();
        t["description"] = value(&p.description);
        t["load_timeout_s"] = value(p.load_timeout_s as i64);
        if let Some(n) = p.models_max {
            t["models_max"] = value(i64::from(n));
        }
        if let Some(b) = l.blocked_by.get(&p.name) {
            t["blocked_by"] = value(b.iter().collect::<toml_edit::Array>());
        }
        if !p.flags.is_empty() {
            t["flags"] = value(table(&p.flags));
        }
        let mut models = toml_edit::Array::new();
        for m in &p.models {
            let mut row = InlineTable::new();
            row.insert("role", m.role.as_str().into());
            row.insert("id", m.id.as_str().into());
            if let Some(n) = m.ctx {
                row.insert("ctx", (n as i64).into());
            }
            if let Some(n) = m.slots {
                row.insert("slots", i64::from(n).into());
            }
            if !m.flags.is_empty() {
                row.insert("flags", table(&m.flags).into());
            }
            let mut row = toml_edit::Value::from(row);
            row.decor_mut().set_prefix("\n  ");
            models.push_formatted(row);
        }
        models.set_trailing("\n");
        models.set_trailing_comma(true);
        t["models"] = value(models);
        profiles.insert(&p.name, Item::Table(t));
    }
    doc["profile"] = Item::Table(profiles);
    doc.to_string()
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            ANY_WATCHED, DEFAULT_PROJECT,
            tests::{NEW, OLD, registry},
        },
        *,
    };

    #[test]
    fn what_can_be_read_can_be_saved_and_checked() {
        // TOML 1.1: a table in braces over several lines, with a comma at its end.
        let text = r#"name = "P"
colour = 1
[profile.p]
models = [
  {
    id = "A",
    ctx = 4096, # the writer
    slots = 1,
  },
]
"#;
        ::toml::from_str::<::toml::Table>(text).unwrap();
        let new = toml(
            text,
            &Change::Settings {
                profile: "p",
                model: "A",
                ctx: 8192,
                slots: Some(2),
            },
        )
        .unwrap();
        let want = text
            .replace("4096", "8192")
            .replace("slots = 1", "slots = 2");
        assert_eq!(new, want);
        assert_eq!(crate::unknown_keys::unknown_keys(text).len(), 1);
    }

    #[test]
    fn editing_keeps_comments_and_order() {
        let (d, r) = registry(&[("projects/one.toml", NEW)]);
        let t = r.resolve("both", None).unwrap();
        assert!(r.save_settings(&t, "A", 8192, None).unwrap());
        assert!(!r.save_settings(&t, "Z", 8192, None).unwrap());
        let text = std::fs::read_to_string(d.path().join("projects/one.toml")).unwrap();
        assert!(
            text.contains("id = \"A\", ctx = 8192, min_tps = 20 }, # first"),
            "{text}"
        );
        assert!(text.contains("# keep") && text.starts_with("# mine"));
        let t = r.resolve("long", None).unwrap();
        r.save_settings(&t, "A", 9, Some(2)).unwrap();
        let text = std::fs::read_to_string(d.path().join("projects/one.toml")).unwrap();
        assert!(text.contains("ctx = 9 # small\nslots = 2"), "{text}");
    }

    #[test]
    fn editing_profiles_json() {
        let (d, r) = registry(&[("profiles.json", OLD)]);
        let t = r.resolve("both", None).unwrap();
        r.save_settings(&t, "A", 512, None).unwrap();
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path().join("profiles.json")).unwrap())
                .unwrap();
        assert_eq!(
            v["both"]["models"][0],
            serde_json::json!({"id": "A", "role": "w", "ctx": 512})
        );
        assert_eq!(
            v.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["both", "only-old", "bad"]
        );
    }

    fn copy<'a>(from: &'a str, name: &'a str, description: &'a str) -> Change<'a> {
        Change::Copy {
            from,
            name,
            description,
        }
    }

    fn add(models: &[ProfileModel]) -> Change<'_> {
        Change::Add {
            name: "x",
            models,
            description: "",
        }
    }

    #[test]
    fn adding_renaming_and_deleting_keep_the_rest_of_the_file() {
        let (d, r) = registry(&[("profiles.json", OLD), ("projects/one.toml", NEW)]);
        let toml = || std::fs::read_to_string(d.path().join("projects/one.toml")).unwrap();
        let names = |id: &str| {
            let all = r.load();
            let l = all.iter().find(|l| l.project.id == id).unwrap();
            let names = l.project.profiles.iter().map(|p| p.name.clone());
            names.collect::<Vec<_>>()
        };

        // A copy is a whole new table at the end; what was there is as before.
        r.change("one", &copy("both", "a copy", "new words"))
            .unwrap();
        assert!(toml().starts_with(NEW), "{}", toml());
        let a = r.resolve("one/both", None).unwrap().profile;
        let b = r.resolve("one/a copy", None).unwrap().profile;
        assert_eq!((a.models, a.flags), (b.models, b.flags));
        assert_eq!(b.description, "new words");
        // Also one written as tables of its own.
        r.change("one", &copy("long", "long2", "")).unwrap();
        assert_eq!(
            r.resolve("long2", None).unwrap().profile.models[0].ctx,
            Some(7)
        );

        r.change(
            "one",
            &Change::Rename {
                from: "a copy",
                to: "b.c",
            },
        )
        .unwrap();
        assert!(r.resolve("one/b.c", None).is_ok() && r.resolve("one/a copy", None).is_err());
        r.change("one", &Change::Delete("b.c")).unwrap();
        r.change("one", &Change::Delete("long2")).unwrap();
        assert_eq!(toml(), NEW);

        r.change(
            "default",
            &Change::Rename {
                from: "both",
                to: "first",
            },
        )
        .unwrap();
        assert_eq!(names("default"), ["first", "only-old", "bad"]);
        r.change("default", &copy("first", "again", "")).unwrap();
        assert_eq!(r.resolve("again", None).unwrap().blocked_by, [ANY_WATCHED]);
        r.change("default", &Change::Delete("again")).unwrap();
        r.change("default", &Change::Delete("bad")).unwrap();
        assert_eq!(r.locate("first").unwrap().0, "default");
        assert!(r.locate("bad").is_err());

        assert!(
            r.name_error("one", "BOTH", None)
                .unwrap()
                .contains("already")
        );
        assert!(r.name_error("one", "both", Some("both")).is_none());
        assert!(r.name_error("one", "a/b", None).is_some());
        assert!(r.name_error("one", "", None).is_some());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_rewritten() {
        let (d, r) = registry(&[("profiles.json", "{oops")]);
        assert!(
            r.change(DEFAULT_PROJECT, &add(&[]))
                .unwrap_err()
                .contains("profiles.json")
        );
        let text = std::fs::read_to_string(d.path().join("profiles.json")).unwrap();
        assert_eq!(text, "{oops");
        // And one that is not there yet is made.
        std::fs::remove_file(d.path().join("profiles.json")).unwrap();
        let m = ProfileModel {
            id: "A".into(),
            ctx: Some(4096),
            ..ProfileModel::default()
        };
        r.change(DEFAULT_PROJECT, &add(&[m])).unwrap();
        assert_eq!(
            r.resolve("x", None).unwrap().profile.models[0].ctx,
            Some(4096)
        );
    }
}
