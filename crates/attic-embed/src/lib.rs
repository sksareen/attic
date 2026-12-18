//! The local embedding model behind Attic's search by meaning.
//!
//! The model runs on this machine with ONNX Runtime. Its files are fetched
//! once, by an explicit `attic model pull`, pinned to a fixed revision and
//! checked against SHA-256 hashes. Loading never touches the network: if the
//! files are missing, [`best_available`] falls back to the [`HashEmbedder`].

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use attic_store::{normalize, Embedder, HashEmbedder};
use fastembed::{
    InitOptionsUserDefined, Pooling, QuantizationMode, TextEmbedding, TokenizerFiles,
    UserDefinedEmbeddingModel,
};
use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error)]
pub enum EmbedError {
    #[error("model is not installed in {0} (run `attic model pull`)")]
    NotInstalled(PathBuf),
    #[error("{file}: checksum mismatch (expected {expected}, got {got})")]
    Checksum {
        file: String,
        expected: String,
        got: String,
    },
    #[error("downloading {file}: {msg}")]
    Download { file: String, msg: String },
    #[error("loading model: {0}")]
    Load(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// One file of a model: where it is served from, the name it is stored
/// under, and its expected SHA-256.
pub struct ModelFile {
    pub remote: &'static str,
    pub local: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub struct ModelSpec {
    /// Stored next to each vector; a change triggers re-embedding.
    pub name: &'static str,
    pub repo: &'static str,
    pub revision: &'static str,
    pub dim: usize,
    pub query_prefix: &'static str,
    /// Dynamically quantized exports must be run one text at a time, or
    /// vectors from different batches are not comparable.
    pub dynamic_quant: bool,
    pub files: &'static [ModelFile],
}

/// BAAI bge-small-en-v1.5, int8-quantized ONNX export (34 MB, 384 dims).
/// Picked in the bake-off recorded in docs/embeddings.md.
pub const BGE_SMALL: ModelSpec = ModelSpec {
    name: "bge-small-en-v1.5-q8",
    repo: "Xenova/bge-small-en-v1.5",
    revision: "ea104dacec62c0de699686887e3f920caeb4f3e3",
    dim: 384,
    query_prefix: "Represent this sentence for searching relevant passages: ",
    dynamic_quant: true,
    files: &[
        ModelFile {
            remote: "onnx/model_quantized.onnx",
            local: "model.onnx",
            sha256: "6c9c6101a956d62dfb5e7190c538226c0c5bb9cb27b651234b6df063ee7dbfe4",
            bytes: 34_014_426,
        },
        ModelFile {
            remote: "tokenizer.json",
            local: "tokenizer.json",
            sha256: "d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66",
            bytes: 711_396,
        },
        ModelFile {
            remote: "config.json",
            local: "config.json",
            sha256: "fa73f90bf92c8cace1fbcb709626306f2bdbc9ea3e5b5f94b440df9b6aa56350",
            bytes: 683,
        },
        ModelFile {
            remote: "special_tokens_map.json",
            local: "special_tokens_map.json",
            sha256: "b6d346be366a7d1d48332dbc9fdf3bf8960b5d879522b7799ddba59e76237ee3",
            bytes: 125,
        },
        ModelFile {
            remote: "tokenizer_config.json",
            local: "tokenizer_config.json",
            sha256: "9261e7d79b44c8195c1cada2b453e55b00aeb81e907a6664974b4d7776172ab3",
            bytes: 366,
        },
    ],
};

impl ModelSpec {
    /// Where this model lives under an Attic home directory.
    pub fn dir(&self, home: &Path) -> PathBuf {
        home.join("models").join(self.name)
    }

    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    /// True when every file is present with the expected size. (Hashes are
    /// checked on pull; checking 34 MB on every start would be slow.)
    pub fn is_installed(&self, home: &Path) -> bool {
        let dir = self.dir(home);
        self.files.iter().all(|f| {
            fs::metadata(dir.join(f.local))
                .map(|m| m.len() == f.bytes)
                .unwrap_or(false)
        })
    }

    fn url(&self, f: &ModelFile) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, f.remote
        )
    }

    /// Download the model files into `home`, verifying each hash. Files
    /// already present and correct are skipped. This is the only function in
    /// Attic that makes a network request, and only the user starts it.
    pub fn pull(&self, home: &Path, mut progress: impl FnMut(&str, u64, u64)) -> Result<(), EmbedError> {
        let dir = self.dir(home);
        fs::create_dir_all(&dir)?;
        for f in self.files {
            let dest = dir.join(f.local);
            if dest.exists() && sha256_file(&dest)? == f.sha256 {
                progress(f.local, f.bytes, f.bytes);
                continue;
            }
            let part = dir.join(format!("{}.part", f.local));
            let res = self.download(f, &part, &mut progress);
            if let Err(e) = res {
                let _ = fs::remove_file(&part);
                return Err(e);
            }
            fs::rename(&part, &dest)?;
        }
        Ok(())
    }

    fn download(
        &self,
        f: &ModelFile,
        part: &Path,
        progress: &mut impl FnMut(&str, u64, u64),
    ) -> Result<(), EmbedError> {
        let err = |msg: String| EmbedError::Download {
            file: f.local.into(),
            msg,
        };
        let resp = ureq::get(&self.url(f)).call().map_err(|e| err(e.to_string()))?;
        let mut body = resp.into_body();
        let mut reader = body.with_config().limit(f.bytes + 1).reader();
        let mut out = fs::File::create(part)?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        let mut done = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| err(e.to_string()))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            done += n as u64;
            progress(f.local, done, f.bytes);
        }
        out.sync_all()?;
        let got = hex::encode(hasher.finalize());
        if got != f.sha256 {
            return Err(EmbedError::Checksum {
                file: f.local.into(),
                expected: f.sha256.into(),
                got,
            });
        }
        Ok(())
    }
}

fn sha256_file(p: &Path) -> Result<String, EmbedError> {
    let mut h = Sha256::new();
    let mut file = fs::File::open(p)?;
    std::io::copy(&mut file, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

/// A local ONNX embedding model.
pub struct LocalEmbedder {
    spec: &'static ModelSpec,
    model: Mutex<TextEmbedding>,
}

impl LocalEmbedder {
    /// Load an installed model. Never downloads.
    pub fn load(spec: &'static ModelSpec, home: &Path) -> Result<LocalEmbedder, EmbedError> {
        if !spec.is_installed(home) {
            return Err(EmbedError::NotInstalled(spec.dir(home)));
        }
        LocalEmbedder::load_dir(spec, &spec.dir(home))
    }

    /// Load from a directory holding the model's files under their local names.
    pub fn load_dir(spec: &'static ModelSpec, dir: &Path) -> Result<LocalEmbedder, EmbedError> {
        let read = |name: &str| fs::read(dir.join(name));
        let tokenizer = TokenizerFiles {
            tokenizer_file: read("tokenizer.json")?,
            config_file: read("config.json")?,
            special_tokens_map_file: read("special_tokens_map.json")?,
            tokenizer_config_file: read("tokenizer_config.json")?,
        };
        let quant = if spec.dynamic_quant {
            QuantizationMode::Dynamic
        } else {
            QuantizationMode::None
        };
        let model = UserDefinedEmbeddingModel::new(read("model.onnx")?, tokenizer)
            .with_pooling(Pooling::Cls)
            .with_quantization(quant);
        let opts = InitOptionsUserDefined::new().with_max_length(512);
        let model = TextEmbedding::try_new_from_user_defined(model, opts)
            .map_err(|e| EmbedError::Load(e.to_string()))?;
        Ok(LocalEmbedder {
            spec,
            model: Mutex::new(model),
        })
    }

    fn run(&self, texts: &[String]) -> Vec<Vec<f32>> {
        let mut m = self.model.lock().unwrap_or_else(|p| p.into_inner());
        let out = if self.spec.dynamic_quant {
            texts
                .iter()
                .map(|t| m.embed([t], None).map(|mut v| v.remove(0)))
                .collect()
        } else {
            m.embed(texts, Some(32))
        };
        match out {
            Ok(mut vs) => {
                vs.iter_mut().for_each(|v| normalize(v));
                vs
            }
            // The trait has no error path; an all-zero vector matches nothing.
            Err(_) => vec![vec![0.0; self.spec.dim]; texts.len()],
        }
    }
}

impl Embedder for LocalEmbedder {
    fn name(&self) -> &str {
        self.spec.name
    }
    fn dim(&self) -> usize {
        self.spec.dim
    }
    fn embed(&self, text: &str) -> Vec<f32> {
        self.run(&[text.to_string()]).pop().unwrap_or_default()
    }
    fn embed_query(&self, text: &str) -> Vec<f32> {
        self.embed(&format!("{}{}", self.spec.query_prefix, text))
    }
    fn embed_batch(&self, texts: &[String]) -> Vec<Vec<f32>> {
        self.run(texts)
    }
}

/// Loads the model on first use, so commands that never embed (show,
/// recent, plain keyword search) do not pay for it.
pub struct LazyEmbedder {
    spec: &'static ModelSpec,
    home: PathBuf,
    model: OnceLock<Option<LocalEmbedder>>,
}

impl LazyEmbedder {
    fn get(&self) -> Option<&LocalEmbedder> {
        self.model
            .get_or_init(|| match LocalEmbedder::load(self.spec, &self.home) {
                Ok(m) => Some(m),
                Err(e) => {
                    eprintln!("attic: {e}; search by meaning is off");
                    None
                }
            })
            .as_ref()
    }

    fn or_zero(&self, v: Option<Vec<f32>>) -> Vec<f32> {
        v.unwrap_or_else(|| vec![0.0; self.spec.dim])
    }
}

impl Embedder for LazyEmbedder {
    fn name(&self) -> &str {
        self.spec.name
    }
    fn dim(&self) -> usize {
        self.spec.dim
    }
    fn embed(&self, text: &str) -> Vec<f32> {
        self.or_zero(self.get().map(|m| m.embed(text)))
    }
    fn embed_query(&self, text: &str) -> Vec<f32> {
        self.or_zero(self.get().map(|m| m.embed_query(text)))
    }
    fn embed_batch(&self, texts: &[String]) -> Vec<Vec<f32>> {
        match self.get() {
            Some(m) => m.embed_batch(texts),
            None => vec![vec![0.0; self.spec.dim]; texts.len()],
        }
    }
}

/// The local model if its files are installed (loaded lazily), otherwise
/// the hash stand-in. Never downloads.
pub fn best_available(home: &Path) -> Box<dyn Embedder> {
    if BGE_SMALL.is_installed(home) {
        Box::new(LazyEmbedder {
            spec: &BGE_SMALL,
            home: home.to_path_buf(),
            model: OnceLock::new(),
        })
    } else {
        Box::new(HashEmbedder::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_model_falls_back_to_hash() {
        let home = tempfile::tempdir().unwrap();
        assert!(!BGE_SMALL.is_installed(home.path()));
        assert_eq!(best_available(home.path()).name(), "hash-bow-v1");
        assert!(matches!(
            LocalEmbedder::load(&BGE_SMALL, home.path()),
            Err(EmbedError::NotInstalled(_))
        ));
    }

    #[test]
    fn spec_is_pinned() {
        assert_eq!(BGE_SMALL.revision.len(), 40);
        for f in BGE_SMALL.files {
            assert_eq!(f.sha256.len(), 64, "{}", f.local);
            assert!(BGE_SMALL.url(f).contains(BGE_SMALL.revision));
        }
    }

    /// Runs only where the model is installed (`ATTIC_MODEL_HOME`).
    #[test]
    fn real_model_ranks_by_meaning() {
        let Some(home) = std::env::var_os("ATTIC_MODEL_HOME") else {
            return;
        };
        let e = LocalEmbedder::load(&BGE_SMALL, Path::new(&home)).unwrap();
        let q = e.embed_query("my sourdough loaf came out flat");
        let a = e.embed("Bread baking: the dough did not rise and the crumb was dense.");
        let b = e.embed("Configuring nginx as a reverse proxy with TLS.");
        assert_eq!(q.len(), 384);
        assert!(attic_store::cosine(&q, &a) > attic_store::cosine(&q, &b) + 0.1);
    }
}
