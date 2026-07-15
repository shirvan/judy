//! Bounded conversion between host-owned JSON and Janet values.
//!
//! JSON is Judy's only data boundary. We recursively construct Janet values
//! rather than interpolating source, and reject values that cannot round-trip
//! exactly. The depth/node limits protect both directions: untrusted requests
//! cannot force unbounded conversion work, and Janet cannot return an unbounded
//! result to the worker protocol.

use std::collections::BTreeMap;

use janetrs::{Janet, JanetArray, JanetKeyword, JanetString, JanetSymbol, JanetTable, TaggedJanet};
use serde_json::{Map, Number, Value};

use crate::VmError;

/// Maximum nesting accepted by Judy's JSON boundary.
const MAX_VALUE_DEPTH: usize = 64;
/// Maximum aggregate values accepted by Judy's JSON boundary.
const MAX_VALUE_NODES: usize = 100_000;

/// Installs a private host value using Janet's definition-table representation.
///
/// The wrapper table matches `JanetClient::add_def` bindings. Keeping this
/// mechanical detail here prevents lifecycle code from constructing values by
/// source interpolation.
pub fn insert_binding(environment: &mut JanetTable<'_>, name: &str, value: Janet) {
    let mut binding = JanetTable::with_capacity(1);
    binding.insert(JanetKeyword::new("value"), value);
    environment.insert(JanetSymbol::new(name), binding);
}

/// Converts host JSON into a Janet value under the shared depth and node limits.
pub fn json_to_janet(
    value: &Value,
    path: &str,
    depth: usize,
    nodes: &mut usize,
) -> Result<Janet, VmError> {
    *nodes += 1;
    if depth > MAX_VALUE_DEPTH || *nodes > MAX_VALUE_NODES {
        return Err(VmError::UnsupportedValue {
            path: path.to_owned(),
            reason: "value exceeds Judy boundary limits".to_owned(),
        });
    }
    match value {
        Value::Null => Ok(Janet::nil()),
        Value::Bool(value) => Ok(Janet::boolean(*value)),
        Value::Number(value) => json_number_to_janet(value, path),
        Value::String(value) => Ok(Janet::from(JanetString::new(value))),
        Value::Array(values) => {
            let mut result = JanetArray::with_capacity(values.len());
            for (index, value) in values.iter().enumerate() {
                result.push(json_to_janet(value, &format!("{path}[{index}]"), depth + 1, nodes)?);
            }
            Ok(Janet::from(result))
        }
        Value::Object(values) => {
            let mut result = JanetTable::with_capacity(values.len());
            for (key, value) in values {
                result.insert(
                    JanetKeyword::new(key),
                    json_to_janet(value, &format!("{path}.{key}"), depth + 1, nodes)?,
                );
            }
            Ok(Janet::from(result))
        }
    }
}

/// Preserves JSON integer semantics across Janet's f64 number representation.
fn json_number_to_janet(value: &Number, path: &str) -> Result<Janet, VmError> {
    const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
    const MAX_SAFE_INTEGER_U64: u64 = 9_007_199_254_740_991;
    if let Some(integer) = value.as_i64() {
        if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&integer) {
            return value.as_f64().map(Janet::number).ok_or_else(|| VmError::UnsupportedValue {
                path: path.to_owned(),
                reason: "integer is not representable by Janet".to_owned(),
            });
        }
        return Err(VmError::UnsupportedValue {
            path: path.to_owned(),
            reason: "integer exceeds the exact Janet/JSON range".to_owned(),
        });
    }
    if let Some(integer) = value.as_u64() {
        if integer <= MAX_SAFE_INTEGER_U64 {
            return value.as_f64().map(Janet::number).ok_or_else(|| VmError::UnsupportedValue {
                path: path.to_owned(),
                reason: "integer is not representable by Janet".to_owned(),
            });
        }
        return Err(VmError::UnsupportedValue {
            path: path.to_owned(),
            reason: "integer exceeds the exact Janet/JSON range".to_owned(),
        });
    }
    value.as_f64().filter(|number| number.is_finite()).map_or_else(
        || {
            Err(VmError::UnsupportedValue {
                path: path.to_owned(),
                reason: "number is not a finite f64".to_owned(),
            })
        },
        |number| Ok(Janet::number(number)),
    )
}

/// Converts one Janet result into deterministic JSON under boundary limits.
pub fn janet_to_json(value: Janet) -> Result<Value, VmError> {
    let mut nodes = 0;
    janet_to_json_at(value, "$", 0, &mut nodes)
}

/// Recursive conversion that carries the diagnostic path and aggregate budget.
fn janet_to_json_at(
    value: Janet,
    path: &str,
    depth: usize,
    nodes: &mut usize,
) -> Result<Value, VmError> {
    *nodes += 1;
    if depth > MAX_VALUE_DEPTH || *nodes > MAX_VALUE_NODES {
        return Err(VmError::UnsupportedValue {
            path: path.to_owned(),
            reason: "result exceeds Judy boundary limits".to_owned(),
        });
    }
    match value.unwrap() {
        TaggedJanet::Nil => Ok(Value::Null),
        TaggedJanet::Boolean(value) => Ok(Value::Bool(value)),
        TaggedJanet::Number(value) => exact_json_integer(value).map_or_else(
            || {
                Number::from_f64(value).map(Value::Number).ok_or_else(|| {
                    VmError::UnsupportedValue {
                        path: path.to_owned(),
                        reason: "Janet returned a non-finite number".to_owned(),
                    }
                })
            },
            |integer| Ok(Value::Number(Number::from(integer))),
        ),
        TaggedJanet::String(value) => {
            Ok(Value::String(String::from_utf8_lossy(value.as_bytes()).into_owned()))
        }
        TaggedJanet::Array(values) => sequence_to_json(values.iter().copied(), path, depth, nodes),
        TaggedJanet::Tuple(values) => sequence_to_json(values.iter().copied(), path, depth, nodes),
        TaggedJanet::Table(values) => object_to_json(
            values.iter().map(|(key, value)| (*key, *value)),
            "table",
            path,
            depth,
            nodes,
        ),
        TaggedJanet::Struct(values) => object_to_json(
            values.iter().map(|(key, value)| (*key, *value)),
            "struct",
            path,
            depth,
            nodes,
        ),
        other => Err(VmError::UnsupportedValue {
            path: path.to_owned(),
            reason: format!("Janet type {:?} is not supported", other.kind()),
        }),
    }
}

/// Converts Janet arrays and tuples through one ordering-preserving path.
fn sequence_to_json(
    values: impl Iterator<Item = Janet>,
    path: &str,
    depth: usize,
    nodes: &mut usize,
) -> Result<Value, VmError> {
    values
        .enumerate()
        .map(|(index, value)| {
            janet_to_json_at(value, &format!("{path}[{index}]"), depth + 1, nodes)
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Value::Array)
}

/// Converts Janet table-like values while sorting their string-compatible keys.
fn object_to_json(
    values: impl Iterator<Item = (Janet, Janet)>,
    aggregate: &str,
    path: &str,
    depth: usize,
    nodes: &mut usize,
) -> Result<Value, VmError> {
    let mut ordered = BTreeMap::new();
    for (key, value) in values {
        let key = match key.unwrap() {
            TaggedJanet::Keyword(value) => String::from_utf8_lossy(value.as_bytes()).into_owned(),
            TaggedJanet::String(value) => String::from_utf8_lossy(value.as_bytes()).into_owned(),
            other => {
                return Err(VmError::UnsupportedValue {
                    path: path.to_owned(),
                    reason: format!("{aggregate} key type {:?} is not supported", other.kind()),
                });
            }
        };
        ordered.insert(
            key.clone(),
            janet_to_json_at(value, &format!("{path}.{key}"), depth + 1, nodes)?,
        );
    }
    Ok(Value::Object(ordered.into_iter().collect::<Map<_, _>>()))
}

#[allow(clippy::cast_possible_truncation)]
fn exact_json_integer(value: f64) -> Option<i64> {
    // The range guard is the IEEE-754 safe-integer interval, and the fraction
    // guard proves the cast cannot discard a fractional component.
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    (value.fract() == 0.0 && (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value))
        .then_some(value as i64)
}
