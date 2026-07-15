#![deny(missing_docs)]

//! Restricted Janet runtime used by Judy workers.
//!
//! [`Machine`] is the only public surface. It owns a Janet interpreter whose
//! visible bindings have been stripped of ambient authority, transports values
//! through a bounded JSON codec, and validates opaque images before restore.
//! Checked-in Janet source defines pure policy; this crate owns isolation and
//! the host/runtime boundary.

use janetrs::{
    Janet, JanetBuffer, JanetKeyword, JanetString, JanetTable, client::JanetClient, env::DefOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

mod environment;
mod recovery;
mod value_codec;

use environment::restricted_environment;
use value_codec::{insert_binding, janet_to_json, json_to_janet};

// Fixed order is part of runtime identity and dependency structure: generic
// helpers, scenario vocabulary, temporal automata, lifecycle, then the entry-point self-check.
const SOURCES: &[(&str, &str)] = &[
    ("core.janet", include_str!("../../../janet/core.janet")),
    ("scenario_rules.janet", include_str!("../../../janet/scenario_rules.janet")),
    ("scenario_temporal.janet", include_str!("../../../janet/scenario_temporal.janet")),
    ("scenario_lifecycle.janet", include_str!("../../../janet/scenario_lifecycle.janet")),
    ("bootstrap.janet", include_str!("../../../janet/bootstrap.janet")),
];
const MACHINE: &str = "__judy_machine";
const SOURCE: &str = "__judy_source";
const INPUT: &str = "__judy_input";
const IMAGE: &str = "__judy_image";
const IMAGE_FORMAT: &str = "judy-janet-image-v1:janetrs-0.8.0";
const VALUE_CODEC: &str = "judy-json-v1";

/// Stable runtime and bootstrap identity reported during worker handshake.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeIdentity {
    /// Judy image envelope and Janet binding identity.
    pub image_format: String,
    /// Digest of the exact checked-in Janet bootstrap bytes.
    pub source_digest: String,
    /// Digest of the resolved restricted binding names.
    pub policy_digest: String,
    /// Typed value codec identity.
    pub value_codec: String,
    /// Platform ABI identity used to reject unproven cross-platform images.
    pub target: String,
}

impl RuntimeIdentity {
    /// Returns a content-derived identity for cache and protocol validation.
    #[must_use]
    pub fn digest(&self) -> String {
        let encoded = format!(
            "{}\n{}\n{}\n{}\n{}",
            self.image_format,
            self.source_digest,
            self.policy_digest,
            self.value_codec,
            self.target
        );
        blake3::hash(encoded.as_bytes()).to_hex().to_string()
    }
}

/// Verified opaque Janet machine image.
///
/// An image is derived state, never an authority for an external effect or a
/// substitute for checked-in Janet source. Its envelope binds bytes to the
/// exact runtime, restriction policy, codec, platform ABI, and image format.
#[derive(Clone, Debug)]
pub struct Image {
    format: String,
    runtime_digest: String,
    payload_hash: String,
    payload: Vec<u8>,
}

impl Image {
    /// Returns the content digest of the opaque Janet bytes.
    #[must_use]
    pub fn digest(&self) -> &str {
        &self.payload_hash
    }
}

/// Structured failure from Judy's Janet boundary.
#[derive(Debug, Error)]
pub enum VmError {
    /// Janet could not initialize.
    #[error("Janet initialization failed: {0}")]
    Initialization(String),
    /// Checked-in Janet bootstrap failed.
    #[error("Janet bootstrap failed: {0}")]
    Bootstrap(String),
    /// A private Janet evaluation failed.
    #[error("Janet evaluation failed: {0}")]
    Evaluation(String),
    /// A JSON value cannot cross the restricted boundary.
    #[error("unsupported boundary value at {path}: {reason}")]
    UnsupportedValue {
        /// JSON-style path to the rejected value.
        path: String,
        /// Stable explanation.
        reason: String,
    },
    /// Image creation failed.
    #[error("Janet image creation failed: {0}")]
    Snapshot(String),
    /// Image validation or restoration failed.
    #[error("Janet image restore failed: {0}")]
    Restore(String),
    /// A semantic scenario-state snapshot failed strict decoding or validation.
    #[error("Janet scenario state failed validation: {0}")]
    State(String),
    /// An acknowledged replay prefix could not reconstruct exact prior state.
    #[error("Janet replay restore failed: {0}")]
    Replay(String),
}

/// One living, single-owner Janet verification machine.
#[derive(Debug)]
pub struct Machine {
    client: JanetClient,
    identity: RuntimeIdentity,
    baseline: Image,
}

impl Machine {
    /// Boots a fresh restricted machine from checked-in source and captures its baseline.
    ///
    /// # Errors
    ///
    /// Returns an error when Janet cannot initialize, the checked-in bootstrap fails,
    /// the semantic self-check fails, or the baseline cannot be snapshotted.
    pub fn boot() -> Result<Self, VmError> {
        let mut client = JanetClient::init_with_default_env()
            .map_err(|error| VmError::Initialization(error.to_string()))?;
        let (restricted, binding_names) = restricted_environment(&client)?;
        client.add_def(DefOptions::new(MACHINE, restricted));

        let mut source_hasher = blake3::Hasher::new();
        for (name, source) in SOURCES {
            source_hasher.update(&(name.len() as u64).to_be_bytes());
            source_hasher.update(name.as_bytes());
            source_hasher.update(&(source.len() as u64).to_be_bytes());
            source_hasher.update(source.as_bytes());
        }
        let source_digest = source_hasher.finalize().to_hex().to_string();
        let policy_digest = blake3::hash(binding_names.join("\n").as_bytes()).to_hex().to_string();
        let identity = RuntimeIdentity {
            image_format: IMAGE_FORMAT.to_owned(),
            source_digest,
            policy_digest,
            value_codec: VALUE_CODEC.to_owned(),
            target: format!(
                "{}-{}-{}-{}",
                std::env::consts::OS,
                std::env::consts::ARCH,
                usize::BITS,
                if cfg!(target_endian = "little") { "little" } else { "big" }
            ),
        };

        let placeholder = Image {
            format: IMAGE_FORMAT.to_owned(),
            runtime_digest: identity.digest(),
            payload_hash: String::new(),
            payload: Vec::new(),
        };
        let mut machine = Self { client, identity, baseline: placeholder };
        for (name, source) in SOURCES {
            machine
                .eval_source(source)
                .map_err(|error| VmError::Bootstrap(format!("{name}: {error}")))?;
        }
        let self_check = machine.eval_source("(judy/self-check)")?;
        if !bool::try_from(self_check).unwrap_or(false) {
            return Err(VmError::Bootstrap("judy/self-check did not pass".to_owned()));
        }
        machine.baseline = machine.snapshot()?;
        Ok(machine)
    }

    /// Returns the complete runtime compatibility identity.
    #[must_use]
    pub const fn identity(&self) -> &RuntimeIdentity {
        &self.identity
    }

    /// Returns the immutable boot baseline image digest.
    #[must_use]
    pub fn baseline_digest(&self) -> &str {
        self.baseline.digest()
    }

    /// Restores the immutable baseline and initializes one campaign case.
    ///
    /// # Errors
    ///
    /// Returns an error when the baseline fails validation, case initialization fails,
    /// or the Janet result cannot cross the typed value boundary.
    pub fn start_case(&mut self, case_id: &str, seed: &str) -> Result<Value, VmError> {
        self.reset()?;
        let mut input = JanetTable::with_capacity(2);
        input.insert(JanetKeyword::new("case-id"), JanetString::new(case_id));
        input.insert(JanetKeyword::new("seed"), JanetString::new(seed));
        self.install_input(Janet::from(input))?;
        let result = self.eval_source(
            "(judy/start-case! (get __judy_input :case-id) (get __judy_input :seed))",
        )?;
        janet_to_json(result)
    }

    /// Delivers one typed JSON request to checked-in Janet dispatch logic.
    ///
    /// # Errors
    ///
    /// Returns an error for unsupported input/output values or a Janet evaluation
    /// failure. Callers should reset or replace the machine after an error.
    pub fn dispatch(&mut self, request: &Value) -> Result<Value, VmError> {
        let mut nodes = 0;
        let input = json_to_janet(request, "$", 0, &mut nodes)?;
        self.install_input(input)?;
        let result = self.eval_source("(judy/dispatch __judy_input)")?;
        janet_to_json(result)
    }

    /// Evaluates one pure scenario source and returns its `judy/scenario` value.
    ///
    /// # Errors
    ///
    /// Returns an error when source evaluation fails, `judy/scenario` is absent or
    /// fails, or the returned declarative Scenario IR cannot cross the typed value
    /// boundary. The machine is reset first, and arbitrary entry-point selection is
    /// deliberately unavailable.
    pub fn compile_scenario(&mut self, source: &str) -> Result<Value, VmError> {
        self.reset()?;
        self.eval_source(source)?;
        let result = self.eval_source("(judy/scenario)")?;
        janet_to_json(result)
    }

    /// Restores the boot baseline, discarding all case-local mutation.
    ///
    /// # Errors
    ///
    /// Returns an error if the baseline is corrupt, incompatible, or cannot be restored.
    pub fn reset(&mut self) -> Result<(), VmError> {
        let baseline = self.baseline.clone();
        self.restore(&baseline)
    }

    /// Places a constructed value in the private environment without source
    /// interpolation. Scenario strings therefore remain data, never Janet code.
    fn install_input(&self, input: Janet) -> Result<(), VmError> {
        let mut machine = self.machine_table()?;
        insert_binding(&mut machine, INPUT, input);
        Ok(())
    }

    /// Resolves the one restricted environment owned by this machine and checks
    /// its representation before a host binding is installed.
    fn machine_table(&self) -> Result<JanetTable<'static>, VmError> {
        let value =
            self.client.env().and_then(|environment| environment.resolve(MACHINE)).ok_or_else(
                || VmError::Initialization("private machine environment is missing".to_owned()),
            )?;
        JanetTable::try_from(value).map_err(|_| {
            VmError::Initialization("private machine environment is not a table".to_owned())
        })
    }

    /// Evaluates source inside the restricted environment. Callers remain fixed
    /// lifecycle methods; no public API accepts an entry-point expression.
    fn eval_source(&mut self, source: &str) -> Result<Janet, VmError> {
        self.client.add_def(DefOptions::new(SOURCE, JanetString::new(source)));
        self.client
            .run(format!("(eval-string {SOURCE} {MACHINE})"))
            .map_err(|error| VmError::Evaluation(error.to_string()))
    }

    /// Captures the private Janet environment as an identity-bound image.
    ///
    /// Janet's serializer is deliberately unavailable inside the restricted
    /// environment. Only Rust lifecycle code can request an image.
    fn snapshot(&self) -> Result<Image, VmError> {
        let value = self
            .client
            .run(format!("(make-image {MACHINE})"))
            .map_err(|error| VmError::Snapshot(error.to_string()))?;
        let payload = JanetString::try_from(value).map_or_else(
            |_| {
                JanetBuffer::try_from(value).map(|buffer| buffer.as_bytes().to_vec()).map_err(
                    |_| {
                        VmError::Snapshot(
                            "make-image returned neither string nor buffer".to_owned(),
                        )
                    },
                )
            },
            |string| Ok(string.as_bytes().to_vec()),
        )?;
        let payload_hash = blake3::hash(&payload).to_hex().to_string();
        Ok(Image {
            format: IMAGE_FORMAT.to_owned(),
            runtime_digest: self.identity.digest(),
            payload_hash,
            payload,
        })
    }

    /// Validates every image-envelope identity before Janet sees its payload.
    ///
    /// Payload hashing detects corruption, while runtime identity rejects a
    /// byte stream produced by different source, bindings, codec, ABI, or image
    /// format. The semantic self-check catches a structurally loadable image
    /// that does not contain Judy's expected entry points.
    fn restore(&mut self, image: &Image) -> Result<(), VmError> {
        if image.format != IMAGE_FORMAT {
            return Err(VmError::Restore("image format mismatch".to_owned()));
        }
        if image.runtime_digest != self.identity.digest() {
            return Err(VmError::Restore("runtime identity mismatch".to_owned()));
        }
        if image.payload.is_empty()
            || blake3::hash(&image.payload).to_hex().as_str() != image.payload_hash
        {
            return Err(VmError::Restore("image payload hash mismatch".to_owned()));
        }
        self.client.add_def(DefOptions::new(IMAGE, JanetString::new(&image.payload)));
        let restored = self
            .client
            .run(format!("(load-image {IMAGE})"))
            .map_err(|error| VmError::Restore(error.to_string()))?;
        let table = JanetTable::try_from(restored)
            .map_err(|_| VmError::Restore("load-image did not return a table".to_owned()))?;
        self.client.add_def(DefOptions::new(MACHINE, table));
        let check = self.eval_source("(judy/self-check)")?;
        if !bool::try_from(check).unwrap_or(false) {
            return Err(VmError::Restore("restored machine failed self-check".to_owned()));
        }
        Ok(())
    }
}

// A child module keeps private-state probes such as corrupt-image rejection
// possible without burying the production lifecycle below hundreds of tests.
#[cfg(test)]
mod temporal_tests;
#[cfg(test)]
mod vm_tests;
