/// Turns text into a vector for search by meaning. The real implementation
/// (a small local model) lives behind this trait so the rest of Attic can be
/// built and tested without downloading a model.
pub trait Embedder: Send + Sync {
    /// Stable model name, stored next to each vector so a model change
    /// triggers re-embedding.
    fn name(&self) -> &str;
    fn dim(&self) -> usize;
    fn embed(&self, text: &str) -> Vec<f32>;

    /// Embed a search query. Some models (BGE) want an instruction prefix on
    /// short queries; the default embeds the text as is.
    fn embed_query(&self, text: &str) -> Vec<f32> {
        self.embed(text)
    }

    /// Embed many documents at once. Models are much faster in batches.
    fn embed_batch(&self, texts: &[String]) -> Vec<Vec<f32>> {
        texts.iter().map(|t| self.embed(t)).collect()
    }
}

/// Deterministic, dependency-free embedder: hashed bag of word stems.
/// It captures shared vocabulary, not meaning, so it is a stand-in for tests
/// and for machines with no model. The real model bake-off replaces it.
pub struct HashEmbedder {
    dim: usize,
}

impl HashEmbedder {
    pub fn new(dim: usize) -> Self {
        HashEmbedder { dim }
    }
}

impl Default for HashEmbedder {
    fn default() -> Self {
        HashEmbedder::new(256)
    }
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

impl Embedder for HashEmbedder {
    fn name(&self) -> &str {
        "hash-bow-v1"
    }
    fn dim(&self) -> usize {
        self.dim
    }
    fn embed(&self, text: &str) -> Vec<f32> {
        let mut v = vec![0f32; self.dim];
        for w in text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2) {
            let w = w.to_lowercase();
            let stem: String = w.chars().take(5).collect();
            let h = fnv1a(&stem);
            let i = (h % self.dim as u64) as usize;
            v[i] += if (h >> 63) == 0 { 1.0 } else { -1.0 };
        }
        normalize(&mut v);
        v
    }
}

pub fn normalize(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub(crate) fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub(crate) fn from_blob(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similar_text_scores_higher() {
        let e = HashEmbedder::default();
        let a = e.embed("switch the database to sqlite with full text search");
        let b = e.embed("sqlite database migration and search");
        let c = e.embed("sourdough starter feeding schedule");
        assert!(cosine(&a, &b) > cosine(&a, &c));
    }

    #[test]
    fn blob_round_trip() {
        let v = vec![0.5f32, -1.25, 3.0];
        assert_eq!(from_blob(&to_blob(&v)), v);
    }
}
