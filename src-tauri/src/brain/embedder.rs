use thiserror::Error;

pub const EMBEDDING_DIM: usize = 384;

#[derive(Debug, Error)]
pub enum EmbedderError {
    #[error("embedding model initialization failed: {0}")]
    ModelInit(String),
    #[error("embedding inference failed: {0}")]
    Inference(String),
}

/// Local CPU embedding generator (384-dim).
/// Uses deterministic character-trigram + token feature hashing as an offline,
/// zero-network fallback when ONNX model weights are not yet loaded.
#[derive(Debug, Clone)]
pub struct LocalEmbedder {
    dimensions: usize,
}

impl LocalEmbedder {
    pub fn new() -> Result<Self, EmbedderError> {
        Ok(Self {
            dimensions: EMBEDDING_DIM,
        })
    }

    pub fn dimensions(&self) -> usize {
        self.dimensions
    }

    pub fn embed_text(&self, text: &str) -> Result<Vec<f32>, EmbedderError> {
        let normalized = text.trim().to_lowercase();
        if normalized.is_empty() {
            return Err(EmbedderError::Inference(
                "cannot embed empty memory content".to_string(),
            ));
        }

        let mut vec = vec![0.0_f32; self.dimensions];

        // 1. Word token features (higher weight for semantic anchors)
        for token in normalized
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
            .filter(|t| t.chars().count() >= 2)
        {
            project_feature(&mut vec, token.as_bytes(), 2.0);
        }

        // 2. Character 3-gram features (captures morphology & partial matches in RU/EN)
        let chars: Vec<char> = normalized.chars().collect();
        if chars.len() >= 3 {
            for window in chars.windows(3) {
                let gram: String = window.iter().collect();
                project_feature(&mut vec, gram.as_bytes(), 0.75);
            }
        } else {
            project_feature(&mut vec, normalized.as_bytes(), 1.0);
        }

        l2_normalize(&mut vec);
        Ok(vec)
    }
}

fn project_feature(vec: &mut [f32], bytes: &[u8], weight: f32) {
    let hash = fnv1a_64(bytes);
    let idx = (hash as usize) % vec.len();
    let sign = if ((hash >> 32) & 1) == 0 { 1.0 } else { -1.0 };
    if let Some(slot) = vec.get_mut(idx) {
        *slot += sign * weight;
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn l2_normalize(vec: &mut [f32]) {
    let norm_sq: f32 = vec.iter().map(|v| v * v).sum();
    let norm = norm_sq.sqrt();
    if norm > 1e-8 {
        for v in vec.iter_mut() {
            *v /= norm;
        }
    }
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0_f32;
    let mut na = 0.0_f32;
    let mut nb = 0.0_f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= 1e-8 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0)
    }
}

pub fn f32_slice_to_le_bytes(values: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * std::mem::size_of::<f32>());
    for &v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn le_bytes_to_f32_vec(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}
