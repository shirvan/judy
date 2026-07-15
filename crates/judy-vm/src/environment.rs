//! Construction of the Janet environment visible to verification policy.
//!
//! Janet starts with a capable standard environment. Judy copies only bindings
//! that are useful for pure computation and rejects families that can observe or
//! mutate the host. This is an authority boundary, not a convenience filter:
//! scenario code must be unable to acquire files, sockets, processes, clocks,
//! randomness, FFI, module loading, or standard streams.

use janetrs::{JanetSymbol, JanetTable, client::JanetClient};

use crate::VmError;

/// Builds the deterministic environment used by Judy's private Janet machine.
///
/// The returned names are sorted so the caller can bind the exact restriction
/// policy into [`crate::RuntimeIdentity`]. A policy change therefore invalidates
/// existing images even if the Janet source itself did not change.
pub fn restricted_environment(
    client: &JanetClient,
) -> Result<(JanetTable<'static>, Vec<String>), VmError> {
    let root = client.env().ok_or_else(|| {
        VmError::Initialization("Janet default environment is unavailable".to_owned())
    })?;
    let mut restricted = JanetTable::with_capacity(root.table().len());
    let mut names = Vec::new();
    for (key, value) in root.table() {
        let Ok(symbol) = JanetSymbol::try_from(*key) else {
            // Root-environment metadata that is not a named binding cannot be
            // invoked by checked-in source and has no place in the policy hash.
            continue;
        };
        let name = String::from_utf8_lossy(symbol.as_bytes()).into_owned();
        if !is_blocked(&name) {
            restricted.insert(*key, *value);
            names.push(name);
        }
    }
    names.sort();
    Ok((restricted, names))
}

/// Identifies bindings that would grant ambient authority or bypass the fixed
/// source and value-codec entry points owned by Rust.
fn is_blocked(name: &str) -> bool {
    const PREFIXES: &[&str] = &["ev/", "ffi/", "file/", "module/", "net/", "os/", "thread/"];
    const NAMES: &[&str] = &[
        "*err*",
        "*out*",
        "asm",
        "debug",
        "disasm",
        "dofile",
        "eprint",
        "eprintf",
        "eval",
        "exit",
        "getline",
        "import",
        "import*",
        "load-image",
        "load-image-dict",
        "make-image",
        "make-image-dict",
        "marshal",
        "math/random",
        "math/rng",
        "math/seedrandom",
        "native",
        "prin",
        "prinf",
        "print",
        "printf",
        "prompt",
        "quit",
        "repl",
        "require",
        "root-env",
        "stderr",
        "stdin",
        "stdout",
        "unmarshal",
    ];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix)) || NAMES.contains(&name)
}
