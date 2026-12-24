//! Opening a GGUF file and reading typed values from its header.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use candle_core::quantized::gguf_file::{Content, Value};
use candle_core::quantized::{GgmlDType, QTensor, ggml_file};
use candle_core::{Device, Tensor};

pub struct GgufFile {
    pub path: PathBuf,
    pub content: Content,
    file: File,
}

impl GgufFile {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).with_context(|| {
            format!(
                "Cannot open {}. Check the path given with --model.",
                path.display()
            )
        })?;
        let content = match Content::read(&mut file) {
            Ok(content) => content,
            Err(e) => return Err(explain_unreadable(&mut file, path, &e.to_string())),
        };
        Ok(Self {
            path: path.to_path_buf(),
            content,
            file,
        })
    }

    pub fn architecture(&self) -> Result<&str> {
        self.text("general.architecture").ok_or_else(|| {
            anyhow!(
                "{} does not say which architecture it holds (general.architecture is missing). Use a complete model file.",
                self.path.display()
            )
        })
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        match self.content.metadata.get(key) {
            Some(Value::String(s)) => Some(s),
            _ => None,
        }
    }

    pub fn number(&self, key: &str) -> Option<usize> {
        self.content.metadata.get(key).and_then(as_usize)
    }

    pub fn real(&self, key: &str) -> Option<f64> {
        match self.content.metadata.get(key)? {
            Value::F32(v) => Some(*v as f64),
            Value::F64(v) => Some(*v),
            other => as_usize(other).map(|v| v as f64),
        }
    }

    /// A value given once for the whole model or once per layer.
    pub fn per_layer(&self, key: &str, layers: usize) -> Result<Option<Vec<usize>>> {
        let Some(value) = self.content.metadata.get(key) else {
            return Ok(None);
        };
        let values = match value {
            Value::Array(items) => items.iter().map(as_usize).collect::<Option<Vec<_>>>(),
            one => as_usize(one).map(|v| vec![v; layers]),
        };
        match values {
            Some(values) if values.len() == layers => Ok(Some(values)),
            _ => bail!(
                "The value of {key} does not fit the model's {layers} layers. The file may be damaged: download it again."
            ),
        }
    }

    pub fn has(&self, tensor: &str) -> bool {
        self.content.tensor_infos.contains_key(tensor)
    }

    pub fn shape(&self, tensor: &str) -> Result<&[usize]> {
        match self.content.tensor_infos.get(tensor) {
            Some(info) => Ok(info.shape.dims()),
            None => bail!(
                "The file has no tensor named {tensor}. It may hold only part of a model: use the complete file."
            ),
        }
    }

    pub fn tensor(&mut self, name: &str, device: &Device) -> Result<QTensor> {
        self.content
            .tensor(&mut self.file, name, device)
            .with_context(|| {
                format!("Cannot read the tensor {name}. The file may be incomplete: check its size or download it again.")
            })
    }

    /// Reads only the given rows of a matrix, as plain numbers. The embedding
    /// of a large vocabulary takes gigabytes, and a prompt needs a few rows.
    pub fn rows(&mut self, name: &str, rows: &[u32], device: &Device) -> Result<Tensor> {
        let (row_count, width) = match self.shape(name)? {
            [r, w] => (*r, *w),
            other => bail!(
                "The tensor {name} has shape {other:?}, not a table. The file may be damaged."
            ),
        };
        let info = &self.content.tensor_infos[name];
        let dtype = info.ggml_dtype;
        if !width.is_multiple_of(dtype.block_size()) {
            bail!(
                "The rows of {name} do not fit its compression {dtype:?}. The file may be damaged."
            );
        }
        let row_bytes = width / dtype.block_size() * dtype.type_size();
        let start = self.content.tensor_data_offset + info.offset;
        let mut raw = vec![0u8; row_bytes * rows.len()];
        for (row, bytes) in rows.iter().zip(raw.chunks_exact_mut(row_bytes)) {
            if *row as usize >= row_count {
                bail!("Row {row} is past the end of {name}, which has {row_count}.");
            }
            self.file
                .seek(SeekFrom::Start(start + *row as u64 * row_bytes as u64))?;
            self.file
                .read_exact(bytes)
                .with_context(|| format!("Cannot read {name}. The file may be incomplete."))?;
        }
        let table =
            ggml_file::qtensor_from_ggml(dtype, &raw, vec![rows.len(), width], &Device::Cpu)?;
        Ok(table.dequantize(&Device::Cpu)?.to_device(device)?)
    }
}

/// Bytes a tensor takes as the file stores it.
pub fn stored_bytes(dtype: GgmlDType, elements: usize) -> u64 {
    (elements / dtype.block_size() * dtype.type_size()) as u64
}

fn as_usize(value: &Value) -> Option<usize> {
    match value {
        Value::U8(v) => Some(*v as usize),
        Value::U16(v) => Some(*v as usize),
        Value::U32(v) => Some(*v as usize),
        Value::U64(v) => usize::try_from(*v).ok(),
        Value::I8(v) => usize::try_from(*v).ok(),
        Value::I16(v) => usize::try_from(*v).ok(),
        Value::I32(v) => usize::try_from(*v).ok(),
        Value::I64(v) => usize::try_from(*v).ok(),
        _ => None,
    }
}

/// Candle stops at the first tensor type it does not know, before anything can
/// be read from the header. The architecture is what the user needs to hear
/// first, so it is looked up again by hand.
fn explain_unreadable(file: &mut File, path: &Path, reason: &str) -> anyhow::Error {
    if let Some(arch) = first_architecture(file)
        && !crate::config::is_supported(&arch)
    {
        return crate::config::unsupported(&arch);
    }
    if reason.contains("unknown dtype") {
        return anyhow!(
            "{} uses a compression that dash-lab cannot read ({reason}). Use a Q4_K_M, Q5_K_M, Q6_K, Q8_0 or F16 file of the same model.",
            path.display()
        );
    }
    anyhow!(
        "{} cannot be read as a GGUF model ({reason}). Check that the download is complete.",
        path.display()
    )
}

/// `general.architecture` is the first key in files written by llama.cpp's tools.
fn first_architecture(file: &mut File) -> Option<String> {
    const TEXT: u32 = 8;
    file.seek(SeekFrom::Start(24)).ok()?;
    let key = short_string(file)?;
    let mut kind = [0u8; 4];
    file.read_exact(&mut kind).ok()?;
    if key != "general.architecture" || u32::from_le_bytes(kind) != TEXT {
        return None;
    }
    short_string(file)
}

fn short_string(file: &mut File) -> Option<String> {
    let mut length = [0u8; 8];
    file.read_exact(&mut length).ok()?;
    let length = u64::from_le_bytes(length);
    if length > 256 {
        return None;
    }
    let mut bytes = vec![0u8; length as usize];
    file.read_exact(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}
