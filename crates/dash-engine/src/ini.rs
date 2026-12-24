//! models.ini, read and edited without disturbing comments, order or unknown keys. CRLF files stay CRLF.
use dash_types::{ModelSettings, ProfileModel};
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Clone, Default)]
pub struct Ini { pub text: String }

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IniModel { pub id: String, pub path: String, pub mmproj: Option<String>, pub settings: ModelSettings }

#[allow(unused_variables)]
impl Ini {
    pub fn read(path: &Path) -> anyhow::Result<Self> { todo!() }
    /// Written to a temporary file, then renamed over the old one.
    pub fn write(&self, path: &Path) -> anyhow::Result<()> { todo!() }
    pub fn models(&self) -> Vec<IniModel> { todo!() }
    pub fn defaults(&self) -> ModelSettings { todo!() }
    /// `model` may be `*`. `ctx` is per slot; `slots` None removes the setting. Same results as launcher.py's ini_write_settings.
    pub fn set(&mut self, model: &str, ctx: u64, slots: Option<u32>) -> anyhow::Result<()> { todo!() }
    /// Adds a section for each new .gguf in `dir` (mmproj files are attached, not added). Returns the new ids. Same rules as launcher.py's scan_models and rescan.
    pub fn rescan(&mut self, dir: &Path) -> anyhow::Result<Vec<String>> { todo!() }
    /// The first models.ini for a folder.
    pub fn create(dir: &Path, default_ctx: u64, gpu_layers: i64) -> anyhow::Result<Self> { todo!() }
    /// Preset text for a profile: this file with the profile's settings applied. Same results as launcher.py's profile_preset. `flags` go to `[*]`.
    pub fn preset(&self, models: &[ProfileModel], flags: &BTreeMap<String, String>) -> anyhow::Result<String> { todo!() }
}
