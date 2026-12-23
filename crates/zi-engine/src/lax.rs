//! Reading a model's JSON without trusting its types. A wrong-typed field becomes its default;
//! a bad entry in a list is dropped on its own. What the values *mean* is checked elsewhere.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

pub fn any<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}
pub fn list<'de, D: Deserializer<'de>, T: DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(a) => a.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect(),
        Value::Null => vec![],
        one => serde_json::from_value(one).ok().into_iter().collect(),
    })
}
pub fn text<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    })
}
pub fn number<'de, D: Deserializer<'de>>(d: D) -> Result<i32, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Number(n) => n.as_f64().unwrap_or(0.0).clamp(-1e6, 1e6).round() as i32,
        Value::String(s) => s.trim().trim_start_matches('+').parse::<f64>().unwrap_or(0.0).clamp(-1e6, 1e6) as i32,
        Value::Bool(b) => b as i32,
        _ => 0,
    })
}
pub fn yes<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Bool(b) => b,
        Value::String(s) => matches!(s.trim().to_lowercase().as_str(), "true" | "yes"),
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        _ => false,
    })
}

/// Reads an answer. Models give a field twice or break a line inside a string, and a story that took a minute and a half
/// to write is not thrown away for that.
pub fn read<T: DeserializeOwned>(s: &str) -> serde_json::Result<T> {
    let s = object(s);
    let (mut out, mut inside, mut escaped) = (String::with_capacity(s.len()), false, false);
    for c in s.chars() {
        match c {
            '\n' if inside => out.push_str("\\n"),
            '\t' if inside => out.push_str("\\t"),
            c if inside && c.is_control() => {}
            c => {
                if c == '"' && !escaped {
                    inside = !inside;
                }
                out.push(c);
            }
        }
        escaped = c == '\\' && !escaped;
    }
    // By way of a map, where the later of two fields wins instead of being an error.
    serde_json::from_value(serde_json::from_str(&out)?)
}

/// The JSON object inside an answer that may be wrapped in a code fence or chatter.
pub fn object(s: &str) -> &str {
    match (s.find('{'), s.rfind('}')) {
        (Some(a), Some(b)) if b > a => &s[a..=b],
        _ => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_faults_are_read_past() {
        #[derive(serde::Deserialize)]
        struct Two {
            a: String,
            b: String,
        }
        let t: Two =
            read("Here:\n```json\n{\"a\": \"x\", \"b\": \"one \\\"1\\\"\n\ntwo\",\n \"a\": \"y\"}\n```").unwrap();
        assert_eq!((t.a.as_str(), t.b.as_str()), ("y", "one \"1\"\n\ntwo"));
        assert!(read::<Two>("no").is_err());
    }
}
