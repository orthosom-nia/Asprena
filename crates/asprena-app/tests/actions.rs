//! The SteamVR action manifest and its default bindings agree: every output a binding
//! file names is declared, and every binding file binds the same inputs.

use std::collections::BTreeSet;

fn read(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/actions").join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

/// Every "output" string anywhere in the value.
fn outputs(v: &serde_json::Value, out: &mut BTreeSet<String>) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, v) in m {
                match (k.as_str(), v) {
                    ("output", serde_json::Value::String(s)) => {
                        out.insert(s.clone());
                    }
                    _ => outputs(v, out),
                }
            }
        }
        serde_json::Value::Array(a) => a.iter().for_each(|v| outputs(v, out)),
        _ => {}
    }
}

#[test]
fn bindings_match_the_manifest() {
    let manifest = read("actions.json");
    let declared: BTreeSet<String> =
        manifest["actions"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap().to_string()).collect();
    for lang in manifest["localization"].as_array().unwrap() {
        for name in &declared {
            assert!(lang.get(name).is_some(), "{name} has no {} text", lang["language_tag"]);
        }
    }
    let sets: BTreeSet<&str> = manifest["action_sets"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    for name in &declared {
        let set = name.rsplitn(3, '/').nth(2).unwrap();
        assert!(sets.contains(set), "{name}: no set {set}");
    }
    let mut first: Option<BTreeSet<String>> = None;
    for b in manifest["default_bindings"].as_array().unwrap() {
        let file = b["binding_url"].as_str().unwrap();
        let mut used = BTreeSet::new();
        let bindings = read(file)["bindings"].take();
        outputs(&bindings, &mut used);
        // SteamVR takes an input from the game by its set, so a set binds only its own actions.
        for (set, b) in bindings.as_object().unwrap() {
            let mut of = BTreeSet::new();
            outputs(b, &mut of);
            assert!(of.iter().all(|o| o.starts_with(&format!("{set}/"))), "{file}: {set}");
        }
        for o in &used {
            assert!(declared.contains(o), "{file}: {o} is not in actions.json");
        }
        assert_eq!(used, declared, "{file} binds every action");
        if let Some(f) = &first {
            assert_eq!(f, &used);
        }
        first = Some(used);
    }
}
