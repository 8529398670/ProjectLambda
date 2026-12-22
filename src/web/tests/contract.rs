//! Runs the example calls in `tests/contract/`, which any other client of the host
//! can use as well.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::client::send;
use super::sign_in::{Browser, set_up};
use super::{HOME, Host, Setup};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Example {
    about: String,
    r#as: String,
    /// `new` or `ready`, for an example that signs in: it gets a host of its own,
    /// before or after setup. `{link}`, `{cookie}` and `{csrf}` in the request stand
    /// for the ones of its owner.
    #[serde(default)]
    host: String,
    #[serde(default)]
    http: Http,
    #[serde(default)]
    request: Value,
    body: Option<String>,
    answer: Value,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Http {
    #[serde(default)]
    method: String,
    #[serde(default)]
    headers: BTreeMap<String, String>,
}

#[test]
fn every_example_call() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/contract");
    let shared = Host::start(Setup::Pretended);
    let mut seen = 0;
    for entry in folder.read_dir().unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let example: Example = serde_json::from_str(&fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let answer = run(&shared, &example, &name);
        if let Err(problem) = compare("answer", &example.answer, &answer) {
            panic!("{name}: {}\n{problem}\ngot {answer}", example.about);
        }
        seen += 1;
    }
    assert!(seen >= 60, "{seen}");
}

fn run(shared: &Host, example: &Example, name: &str) -> Value {
    let mut request = example.request.clone();
    let mut headers = BTreeMap::from([("Content-Type".to_owned(), "application/json".to_owned())]);
    let mut set = |name: &str, value: &str| headers.insert(name.to_owned(), value.to_owned());
    let own;
    let mut host = shared;
    if !example.host.is_empty() {
        own = match example.host.as_str() {
            "new" => Host::start(Setup::New),
            "ready" => set_up(),
            other => panic!("{name}: no host is {other}"),
        };
        host = &own;
        let owner = if example.r#as.starts_with("owner") {
            Browser::signed_in(host)
        } else {
            Browser::default()
        };
        let link = super::sign_in::link(host);
        let text = request
            .to_string()
            .replace("{link}", &link)
            .replace("{cookie}", &owner.cookie)
            .replace("{csrf}", &owner.csrf);
        request = serde_json::from_str(&text).unwrap();
        if example.r#as == "owner" {
            request["csrf"] = owner.csrf.into();
        }
        if !owner.cookie.is_empty() {
            set("Cookie", &format!("__Host-lambda={}", owner.cookie));
        }
    }
    match example.r#as.as_str() {
        "page" => {
            set("Origin", HOME);
            set("Authorization", "Bearer page-key");
            // An example with another key in the header has the page's in the body.
            if example.http.headers.contains_key("Authorization") {
                request["key"] = "page-key".into();
            }
        }
        "lambda" => drop(set("Authorization", "Bearer lambda-key")),
        "nobody" => {}
        "visitor" | "owner" | "owner without csrf" => drop(set("Origin", HOME)),
        other => panic!("{name}: nobody is called {other}"),
    }
    headers.extend(example.http.headers.clone());
    let headers: Vec<_> =
        headers.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
    let method = if example.http.method.is_empty() { "POST" } else { &example.http.method };
    let body = example.body.clone().unwrap_or_else(|| request.to_string());
    send(host, method, "/_host/api", &headers, &body).envelope()
}

/// Says where an answer is not what was wanted. "*" takes any value but null.
fn compare(path: &str, want: &Value, got: &Value) -> Result<(), String> {
    match (want, got) {
        (Value::String(any), got) if any == "*" && !got.is_null() => Ok(()),
        (Value::Object(want), Value::Object(got)) => {
            if let Some(more) = got.keys().find(|name| !want.contains_key(*name)) {
                return Err(format!("{path}.{more} should not be there"));
            }
            want.iter().try_for_each(|(name, value)| {
                compare(&format!("{path}.{name}"), value, got.get(name).unwrap_or(&Value::Null))
            })
        }
        _ if want == got => Ok(()),
        _ => Err(format!("{path}: want {want}, got {got}")),
    }
}
