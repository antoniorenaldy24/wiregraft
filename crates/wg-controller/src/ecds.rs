//! ECDS resources and transports (design §8.3, REQ-CT-03, task 3).
//!
//! - `vm_id = wg-<module_sha256[:12]>-<slot_id>`, reused across OFF/OBSERVE/ENFORCE; `-r<gen>` is appended
//!   only for a VM-trap recovery re-push (§6.7).
//! - `version_info = <graft_id>.<mode>.<generation>`.
//! - Transports: `FileEcds` is option F (atomic write + rename into Envoy's `watched_directory`);
//!   `AdsModel` is an in-memory model of option G's ADS stream state. A gRPC ECDS server needs protobuf
//!   and gRPC dependencies and is not in this crate `[VERIFY-BUILD: GO-3, GO-14]`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::plugin::PluginConfig;
use crate::profile::FailurePolicy;
use crate::types::Mode;

pub const SLOT_RESOURCE_PREFIX: &str = "wg.graft.";
pub const TYPED_EXTENSION: &str = "type.googleapis.com/envoy.config.core.v3.TypedExtensionConfig";
pub const WASM_FILTER: &str = "type.googleapis.com/envoy.extensions.filters.http.wasm.v3.Wasm";

/// `wg.graft.<slot_id>`, e.g. `wg.graft.slot1`.
pub fn resource_name(slot_id: &str) -> String {
    format!("{SLOT_RESOURCE_PREFIX}{slot_id}")
}

pub fn vm_id(module_sha256: &str, slot_id: &str, recovery_gen: Option<u32>) -> String {
    let short = module_sha256.get(..12).unwrap_or(module_sha256);
    match recovery_gen {
        Some(g) => format!("wg-{short}-{slot_id}-r{g}"),
        None => format!("wg-{short}-{slot_id}"),
    }
}

pub fn version_info(graft_id: &str, mode: Mode, generation: u64) -> String {
    format!("{graft_id}.{}.{generation}", mode.as_str())
}

/// A Wasm module from the controller's module store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmModule {
    /// `wg-normalize`, `wg-block` or `wg-passthrough`.
    pub name: String,
    pub sha256: String,
    /// Path Envoy reads the module from (`vm_config.code.local.filename`).
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcdsResource {
    pub slot_id: String,
    /// `None` for an unload to `wg-passthrough`.
    pub graft_id: Option<String>,
    pub mode: Mode,
    pub generation: u64,
    pub vm_id: String,
    pub version_info: String,
    pub module: WasmModule,
    pub plugin_config: PluginConfig,
    pub failure_policy: FailurePolicy,
}

impl EcdsResource {
    pub fn is_passthrough(&self) -> bool {
        self.module.name == "wg-passthrough"
    }

    /// `TypedExtensionConfig{name, typed_config: Wasm{config: PluginConfig}}`.
    /// `[VERIFY-BUILD: field names match deploy/render_ecds.py and GO-14 S3]`.
    pub fn typed_extension_config(&self) -> Value {
        let name = resource_name(&self.slot_id);
        json!({
            "@type": TYPED_EXTENSION,
            "name": name,
            "typed_config": {
                "@type": WASM_FILTER,
                "config": {
                    "name": name,
                    "root_id": "wiregraft",
                    "vm_config": {
                        "vm_id": self.vm_id,
                        "runtime": "envoy.wasm.runtime.v8",
                        "code": {"local": {"filename": self.module.path}},
                    },
                    // Canonical JSON is UTF-8, so the exact bytes travel as a StringValue.
                    "configuration": {
                        "@type": "type.googleapis.com/google.protobuf.StringValue",
                        "value": String::from_utf8_lossy(&self.plugin_config.bytes),
                    },
                    "failure_policy": self.failure_policy.as_str(),
                    "allow_on_headers_stop_iteration": true,
                },
            },
        })
    }

    /// The file option F writes: a discovery response with one resource.
    pub fn discovery_response(&self) -> Value {
        json!({
            "version_info": self.version_info,
            "resources": [self.typed_extension_config()],
        })
    }
}

/// Where pushes go. A push either takes effect completely or not at all.
pub trait EcdsSink {
    fn push(&mut self, r: &EcdsResource) -> Result<(), String>;
}

/// Step at which a test can make `FileEcds` fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStep {
    Create,
    Write,
    Sync,
    Rename,
}

/// Mode of an option F file: `0640` (Envoy reads it as a member of the directory's group).
pub const FILE_MODE: u32 = 0o640;

/// Option F: write the resource to a temporary file in the watched directory, sync it, then rename it over
/// the target. Envoy reloads on the move, so it only ever sees a complete file.
#[derive(Debug, Clone)]
pub struct FileEcds {
    dir: PathBuf,
    file_name: String,
    fail_once: Option<FileStep>,
    pub pushes: u64,
}

/// The option F file of a slot: `wg.graft.<slot_id>.json`. The content is JSON and Envoy picks the parser by
/// extension, so the extension is `.json`; `deploy/render_envoy.py` (`ECDS_PATH`) names the same file
/// (`tests/deploy_contract.rs`).
pub fn ecds_file_name(slot_id: &str) -> String {
    format!("{}.json", resource_name(slot_id))
}

impl FileEcds {
    pub fn new(dir: &Path, slot_id: &str) -> FileEcds {
        FileEcds { dir: dir.to_path_buf(), file_name: ecds_file_name(slot_id), fail_once: None, pushes: 0 }
    }

    pub fn target(&self) -> PathBuf {
        self.dir.join(&self.file_name)
    }

    /// Make the next push fail at `step` (fault injection for the atomic-swap tests).
    pub fn inject_fault(&mut self, step: FileStep) {
        self.fail_once = Some(step);
    }

    fn fault(&mut self, step: FileStep) -> Result<(), String> {
        if self.fail_once == Some(step) {
            self.fail_once = None;
            return Err(format!("injected failure at {step:?}"));
        }
        Ok(())
    }

    fn write_all(&mut self, tmp: &Path, bytes: &[u8]) -> Result<(), String> {
        self.fault(FileStep::Create)?;
        let mut f = fs::File::create(tmp).map_err(|e| format!("create {}: {e}", tmp.display()))?;
        if self.fail_once == Some(FileStep::Write) {
            // A torn write: half the bytes reach the temporary file, never the target.
            let half = bytes.get(..bytes.len() / 2).unwrap_or(&[]);
            let _ = f.write_all(half);
            return self.fault(FileStep::Write);
        }
        f.write_all(bytes).map_err(|e| format!("write: {e}"))?;
        // Envoy reads the file through the watched directory's group, so the mode must not depend on this
        // process's umask: owner read-write, group read, nothing for others (FILE_MODE).
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(fs::Permissions::from_mode(FILE_MODE)).map_err(|e| format!("chmod: {e}"))?;
        }
        self.fault(FileStep::Sync)?;
        f.sync_all().map_err(|e| format!("sync: {e}"))
    }
}

impl EcdsSink for FileEcds {
    fn push(&mut self, r: &EcdsResource) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&r.discovery_response()).map_err(|e| e.to_string())?;
        // Dot-prefixed temporary name in the same directory, so the rename stays on one filesystem.
        let tmp = self.dir.join(format!(".{}.{}.tmp", self.file_name, r.generation));
        let result = self.write_all(&tmp, &bytes).and_then(|_| {
            self.fault(FileStep::Rename)?;
            fs::rename(&tmp, self.target()).map_err(|e| format!("rename: {e}"))
        });
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        } else {
            self.pushes += 1;
        }
        result
    }
}

/// Option G, modeled: the state of one ADS stream for the slot (last sent, last ACKed, connected).
#[derive(Debug, Clone, Default)]
pub struct AdsModel {
    pub connected: bool,
    pub sent: Vec<EcdsResource>,
    pub acked_version: Option<String>,
}

impl AdsModel {
    pub fn connect(&mut self) {
        self.connected = true;
    }

    pub fn disconnect(&mut self) {
        self.connected = false;
    }

    pub fn ack(&mut self, version: &str) {
        if self.sent.last().is_some_and(|r| r.version_info == version) {
            self.acked_version = Some(version.to_string());
        }
    }
}

impl EcdsSink for AdsModel {
    fn push(&mut self, r: &EcdsResource) -> Result<(), String> {
        if !self.connected {
            return Err("ADS stream is not connected".into());
        }
        self.sent.push(r.clone());
        Ok(())
    }
}
