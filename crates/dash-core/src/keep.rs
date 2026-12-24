//! What to write into a project's file to keep a change that a speed test recommends.
use crate::{projects::Target, util};
use dash_types::ProfileModel;
use serde_json::{Map, Value, json};
use toml_edit::{DocumentMut, InlineTable};

/// The text to paste, and where it goes. `tested` is the model with the change, `t` the profile as it was tested.
/// The text is TOML, or JSON for a profile of profiles.json. None when the change changes nothing.
pub fn keep(t: &Target, tested: &ProfileModel) -> Option<(String, String)> {
    let now = t.profile.models.iter().find(|m| m.id == tested.id)?;
    let toml = t.file.is_some();
    let line = |key: &str, v: Value| match (toml, &v) {
        (false, _) => format!("\"{key}\": {v}"),
        (true, Value::Object(m)) => format!("{key} = {}", inline(m)),
        (true, _) => format!("{key} = {v}"),
    };
    let (new, old) = if tested.ctx != now.ctx {
        (
            line("ctx", json!(tested.ctx?)),
            now.ctx.map(|n| line("ctx", json!(n))),
        )
    } else if tested.slots != now.slots {
        let old = now.slots.map(|n| line("slots", json!(n)));
        (line("slots", json!(tested.slots?)), old)
    } else if tested.flags != now.flags {
        // The whole of them: a second `flags` in one entry would be an error.
        let old = (!now.flags.is_empty()).then(|| "its flags".to_string());
        (line("flags", flags(tested)), old)
    } else {
        return None;
    };
    let file = match &t.file {
        Some(p) => format!("projects/{}", p.file_name()?.to_string_lossy()),
        None => "profiles.json".into(),
    };
    let how = match old {
        Some(old) => format!("put this in place of {old}"),
        None if has_own_lines(t) => "add this as a line of its own".into(),
        None => "add this after its id, with a comma between them".into(),
    };
    let place = format!(
        "In {file}, profile {}, in the entry of {}: {how}.",
        t.profile.name, tested.id
    );
    Some((new, place))
}

/// Numbers and true/false are written as such, the way a person would.
fn flags(m: &ProfileModel) -> Value {
    let plain = |text: &str| {
        let read = serde_json::from_str::<Value>(text).unwrap_or_default();
        let same = read.to_string();
        let is_plain = matches!(read, Value::Bool(_) | Value::Number(_)) && same == text;
        if is_plain { read } else { json!(text) }
    };
    m.flags
        .iter()
        .map(|(k, v)| (k.clone(), plain(v)))
        .collect::<Map<_, _>>()
        .into()
}

fn inline(m: &Map<String, Value>) -> String {
    let mut t = InlineTable::new();
    for (k, v) in m {
        let v = match v {
            Value::Bool(b) => (*b).into(),
            // One that TOML cannot hold as a number is as good as a text.
            Value::Number(n) => match (n.as_i64(), n.as_f64()) {
                (Some(n), _) => n.into(),
                (None, Some(f)) if n.is_f64() => f.into(),
                _ => n.to_string().into(),
            },
            Value::String(s) => s.as_str().into(),
            _ => continue,
        };
        t.insert(k, v);
    }
    t.to_string().trim().into()
}

/// Whether the file writes each model as a `[[profile.x.models]]` of its own rather than in braces.
fn has_own_lines(t: &Target) -> bool {
    let text = t.file.as_ref().and_then(|p| util::read_text(p).ok());
    let Some(doc) = text.and_then(|t| t.parse::<DocumentMut>().ok()) else {
        return false;
    };
    let models = doc
        .get("profile")
        .and_then(|p| p.get(&t.profile.name)?.get("models"));
    models.is_some_and(|m| m.is_array_of_tables())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::Registry;
    use dash_types::BenchChange;

    /// Does by hand what the advice says, in the entry of model A.
    fn paste(text: &str, new: &str, place: &str, old_flags: &str) -> String {
        if let Some((_, old)) = place.split_once("in place of ") {
            let old = old.trim_end_matches('.');
            let old = if old == "its flags" { old_flags } else { old };
            assert_eq!(text.matches(old).count(), 1, "{old} in {text}");
            return text.replace(old, new);
        }
        let (id, with) = if text.starts_with('{') {
            ("\"id\": \"A\"", format!(", {new}"))
        } else if place.contains("a line of its own") {
            ("id = \"A\"", format!("\n{new}"))
        } else {
            ("id = \"A\"", format!(", {new}"))
        };
        assert!(
            with.starts_with('\n') || place.contains("a comma"),
            "{place}"
        );
        assert_eq!(text.matches(id).count(), 1);
        text.replace(id, &format!("{id}{with}"))
    }

    fn change(setting: &str, value: &str) -> BenchChange {
        BenchChange {
            setting: setting.into(),
            value: value.into(),
        }
    }

    #[test]
    fn what_is_pasted_loads_as_what_was_tested() {
        let toml = |a: &str| {
            let b = "{ id = \"B\", ctx = 2048, slots = 3, flags = { mlock = false } }";
            format!(
                "name = \"One\" # mine\n[profile.p]\nflags = {{ cache-ram = 2048 }}\nmodels = [\n  {{ role = \"w\", {a} }}, # first\n  {b},\n]\n"
            )
        };
        const FLAGS: &str =
            "flags = { ub = 256, mlock = true, ctk = \"q4_0\", x = \"1.50\", temp = 0.5 }";
        let files = [
            ("projects/one.toml", toml("id = \"A\"")),
            (
                "projects/one.toml",
                toml("id = \"A\", ctx = 8192, slots = 1"),
            ),
            (
                "projects/one.toml",
                toml(&format!("id = \"A\", ctx = 8192, {FLAGS}")),
            ),
            (
                "projects/one.toml",
                "[[profile.p.models]]\nid = \"A\"\n\n[[profile.p.models]]\nid = \"B\"\n".into(),
            ),
            (
                "projects/one.toml",
                format!("[[profile.p.models]]\nid = \"A\"\nctx = 8192 # small\n{FLAGS} # mine\n"),
            ),
            (
                "profiles.json",
                "{\"p\": {\"models\": [{\"id\": \"A\"}, {\"id\": \"B\"}]}}".into(),
            ),
            (
                "profiles.json",
                format!(
                    "{{\"p\": {{\"models\": [{{\"id\": \"A\", \"ctx\": 8192, {}}}]}}}}",
                    OLD_JSON
                ),
            ),
        ];
        const OLD_JSON: &str = "\"flags\": {\"ub\": 256}";
        for (name, text) in &files {
            for (setting, value) in [
                ("ctx", "6144"),
                ("cache-type", "q8_0"),
                ("spec-type", "ngram-mod"),
                ("slots", "2"),
                ("--ub", "1024"),
                ("tensor-split", "3,1"),
            ] {
                let dir = tempfile::tempdir().unwrap();
                std::fs::create_dir(dir.path().join("projects")).unwrap();
                let file = dir.path().join(name);
                std::fs::write(&file, text).unwrap();
                let r = Registry::new(dir.path());
                let before = r.resolve("p", None).unwrap();
                let a = &before.profile.models[0];
                let tested = dash_data::bench::apply(a, &change(setting, value)).unwrap();
                let (new, place) = keep(&before, &tested).unwrap();
                assert!(place.starts_with(&format!("In {name}, profile p, in the entry of A: ")));
                assert!(!new.contains("cache-type ") && !new.contains('\n'), "{new}");
                let json = *name == "profiles.json";
                if !json {
                    new.parse::<DocumentMut>().unwrap();
                }
                let after = paste(text, &new, &place, if json { OLD_JSON } else { FLAGS });
                std::fs::write(&file, &after).unwrap();
                let now = r
                    .resolve("p", None)
                    .unwrap_or_else(|e| panic!("{e}\n{after}"));
                assert_eq!(now.profile.models[0], tested, "{after}");
                assert_eq!(now.profile.models[1..], before.profile.models[1..]);
                assert_eq!(now.profile.flags, before.profile.flags);
            }
        }
    }

    #[test]
    fn what_it_reads_like() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("projects")).unwrap();
        let text = "[profile.p]\nmodels = [{ id = \"A\", ctx = 8192, flags = { mlock = true } }]\n";
        std::fs::write(dir.path().join("projects/one.toml"), text).unwrap();
        let t = Registry::new(dir.path()).resolve("p", None).unwrap();
        let said = |s: &str, v: &str| {
            let tested = dash_data::bench::apply(&t.profile.models[0], &change(s, v)).unwrap();
            keep(&t, &tested)
        };
        let entry = "In projects/one.toml, profile p, in the entry of A: ";
        let is = |text: &str, how: &str| Some((text.to_string(), format!("{entry}{how}")));
        assert_eq!(
            said("ctx", "6144"),
            is("ctx = 6144", "put this in place of ctx = 8192.")
        );
        let how = "add this after its id, with a comma between them.";
        assert_eq!(said("slots", "2"), is("slots = 2", how));
        let text = "flags = { cache-type-k = \"q8_0\", cache-type-v = \"q8_0\", mlock = true }";
        assert_eq!(
            said("cache-type", "q8_0"),
            is(text, "put this in place of its flags.")
        );
        assert_eq!(said("ctx", "8192"), None);
    }
}
