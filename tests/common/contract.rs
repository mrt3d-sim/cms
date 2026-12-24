//! The contract of `platform`, and answers held against it.

use std::{collections::BTreeSet, path::Path};

use jsonschema::Validator;
use serde_json::{Value, json};

use super::{http::Answer, required};

/// `None` (skip) without it, unless `CMS_REQUIRE_PLATFORM=1`.
pub fn contract() -> Option<Value> {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../platform/contracts/cms/openapi.yaml");
    if !file.exists() && !required("CMS_REQUIRE_PLATFORM") {
        eprintln!("skipped: {} not found", file.display());
        return None;
    }
    Some(serde_saphyr::from_str(&std::fs::read_to_string(file).unwrap()).unwrap())
}

/// Of a schema that may refer to others in the contract.
pub fn validator(contract: &Value, schema: &Value) -> Validator {
    let mut schema = schema
        .as_object()
        .expect("the contract has the schema")
        .clone();
    schema.insert("components".into(), contract["components"].clone());
    jsonschema::draft202012::new(&schema.into()).unwrap()
}

/// Method, path and status of an answer.
pub type Key = (String, String, String);

/// Validates status, media type, body and required headers; returns the key of what it checked.
pub fn check(contract: &Value, method: &str, path: &str, answer: &Answer) -> Key {
    let status = answer.status.to_string();
    let mut declared = &contract["paths"][path][method]["responses"][&status];
    if let Some(reference) = declared["$ref"].as_str() {
        declared = contract.pointer(&reference[1..]).unwrap();
    }
    assert!(declared.is_object(), "{method} {path}: {status}");

    let body = &declared["content"][answer.header("content-type")]["schema"];
    let body = validator(contract, body);
    assert!(!body.is_valid(&json!({ "status": "unknown" })), "{path}");
    body.validate(&answer.json())
        .unwrap_or_else(|e| panic!("{path} {status}: {e}"));
    for (name, header) in declared["headers"].as_object().into_iter().flatten() {
        assert_eq!(header["required"], true, "{name}");
        let text = answer.headers[name.as_str()].to_str().unwrap();
        let value = match header["schema"]["type"].as_str() {
            Some("string") => json!(text),
            _ => serde_json::from_str(text).unwrap(),
        };
        validator(contract, &header["schema"])
            .validate(&value)
            .unwrap_or_else(|e| panic!("{path} {name}: {e}"));
    }
    assert!((1..=64).contains(&answer.header("x-request-id").len()));
    assert_eq!(answer.header("x-content-type-options"), "nosniff");
    (method.into(), path.into(), status)
}

/// Every answer in the contract, for the paths that `of` chooses.
pub fn declared(contract: &Value, of: impl Fn(&str) -> bool) -> BTreeSet<Key> {
    let mut all = BTreeSet::new();
    for (path, item) in contract["paths"].as_object().unwrap() {
        for (method, operation) in item.as_object().unwrap() {
            for status in operation["responses"].as_object().unwrap().keys() {
                all.insert((method.clone(), path.clone(), status.clone()));
            }
        }
    }
    all.retain(|(_, path, _)| of(path));
    all
}
