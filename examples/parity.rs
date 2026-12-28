//! Test-only pipe to compare pure functions with the Python reference.
//! Run in a private environment, never pass secrets. This program does not
//! apply the CLI's input validation, store snapshots or run shell commands.
use exactfold::{count, diff, json};
use serde_json::{Value, json};
use std::io::{BufRead, stdin};

fn probe(v: &Value) -> Value {
    if v[0] == "counts" {
        use exactfold::tokens::within;
        let lengths = v[1]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                let text = item.as_str().unwrap();
                let n = count(text);
                assert_eq!(within(text, n), Some(n));
                assert_eq!(within(text, n + 1), Some(n));
                if n > 0 {
                    assert_eq!(within(text, n - 1), None);
                }
                n
            })
            .collect::<Vec<_>>();
        return json!(lengths);
    }
    let s = v[1].as_str().unwrap();
    let t = v[2].as_str().unwrap_or_default();
    match v[0].as_str().unwrap() {
        "count" => json!(count(s)),
        "delta" => json!(diff::delta(
            s,
            t,
            v[3].as_str().unwrap(),
            v[4].as_u64().unwrap_or(2) as usize
        )),
        "inline" => json!(diff::inline(s, t, v[3].as_str().unwrap())),
        "first" => json!(diff::first_difference(s, t)),
        "changes" => {
            let list = diff::rows(s, t);
            json!([
                list.iter().map(|r| (&r.label, &r.text)).collect::<Vec<_>>(),
                list.iter()
                    .enumerate()
                    .filter_map(|(i, r)| r.mate.map(|m| (i, m)))
                    .collect::<Vec<_>>()
            ])
        }
        "json" => {
            let mut items = Vec::new();
            json::candidates(s, |mode, x| items.push((mode, x)));
            json!(items)
        }
        "pointer" => json!(json::pointer(s, t).ok()),
        "rows" => json!(
            json::rows(s).map(|r| r.into_iter().map(|x| (x.label, x.text)).collect::<Vec<_>>())
        ),
        "python" => {
            let names = serde_json::from_value::<Vec<String>>(v[2].clone()).unwrap();
            json!(
                exactfold::python::source(s, &names, v[3].as_bool().unwrap_or(false))
                    .ok()
                    .map(|r| (r.body, r.spans, r.hints, r.missing))
            )
        }
        "numeric" => json!(exactfold::text::numeric(s)),
        "prefix" => json!(exactfold::text::prefixes(s).as_deref().unwrap_or(s)),
        "numbered" => json!(exactfold::text::numbered(s).as_deref().unwrap_or(s)),
        "runs" => json!(exactfold::text::runs(s)),
        "validate" => json!(exactfold::input::validate(s).err().map(|e| e.to_string())),
        "select" => {
            let terms = serde_json::from_value::<Vec<String>>(v[2].clone()).unwrap();
            json!(exactfold::text::select(
                s,
                &terms,
                v[3].as_u64().unwrap() as usize
            ))
        }
        "preview" => {
            use exactfold::budget::{Options, preview};
            let terms = serde_json::from_value::<Vec<String>>(v[4].clone()).unwrap();
            let opts = Options {
                terms: &terms,
                context: v[5].as_u64().unwrap() as usize,
                structured: v[7].as_bool().unwrap_or(true),
                missing: v[8].as_bool().unwrap_or(false),
                old: v[6]
                    .as_array()
                    .map(|o| (o[0].as_str().unwrap(), o[1].as_str().unwrap())),
                ..Default::default()
            };
            json!(preview(s, t, v[3].as_u64().unwrap() as usize, opts).ok())
        }
        "render" | "fold" => {
            use exactfold::budget::Options;
            let previous: Vec<Vec<[u8; 16]>> = serde_json::from_value(v[3].clone()).unwrap();
            let salt: Vec<u8> = serde_json::from_value(v[4].clone()).unwrap();
            if v[0] == "fold" {
                return json!(exactfold::repeat::fold(s, &previous, &salt));
            }
            let opts = Options {
                old: v[5]
                    .as_array()
                    .map(|o| (o[0].as_str().unwrap(), o[1].as_str().unwrap())),
                ..Default::default()
            };
            let view = exactfold::render::render(s, t, &previous, &salt, &opts);
            json!([view.mode, view.text, view.source, view.shown])
        }
        "visible" => {
            let salt: Vec<u8> = serde_json::from_value(v[4].clone()).unwrap();
            json!(exactfold::repeat::visible(
                s,
                t,
                v[3].as_str().unwrap(),
                &salt
            ))
        }
        "hashes" => {
            let salt: Vec<u8> = serde_json::from_value(v[2].clone()).unwrap();
            json!(exactfold::repeat::fingerprints(&exactfold::lines(s), &salt))
        }
        _ => panic!("invalid request"),
    }
}
fn main() {
    for line in stdin().lock().lines() {
        let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
        println!("{}", probe(&v));
    }
}
