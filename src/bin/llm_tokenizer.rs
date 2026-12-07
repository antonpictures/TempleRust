//! Llama SentencePiece-BPE tokenizer for tinyllm13m (host bridge, Rust only).
//! Embeds `tokenizer.json`; implements `▁` prepend + space→▁, BPE merge ranks,
//! byte-fallback `<0xXX>`, detokenizer. MIT tokenizer from arnir0/Tiny-LLM.

use std::collections::HashMap;

pub struct Tokenizer {
    vocab: HashMap<String, u32>,
    id_to_piece: Vec<String>,
    merges: HashMap<(String, String), u32>,
}

static EMBEDDED_JSON: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/models/tinyllm13m-tokenizer.json"));

static mut TOK: Option<Tokenizer> = None;

pub fn get() -> &'static Tokenizer {
    unsafe {
        let p = &raw mut TOK;
        if (*p).is_none() { *p = Some(Tokenizer::load_embedded()); }
        (*p).as_ref().unwrap()
    }
}

impl Tokenizer {
    /// id -> piece table (for the kernel table generator).
    pub fn pieces(&self) -> &[String] { &self.id_to_piece }

    /// (left, right) piece pairs with BPE rank (for the kernel generator).
    pub fn merges_by_rank(&self) -> Vec<((String, String), u32)> {
        self.merges.iter().map(|(k, v)| (k.clone(), *v)).collect()
    }

    pub fn load_embedded() -> Tokenizer {
        let json: serde_json::Value = serde_json::from_slice(EMBEDDED_JSON).expect("tokenizer.json");
        let model = &json["model"];
        let mut vocab = HashMap::new();
        let mut id_to_piece = Vec::new();
        if let Some(v) = model["vocab"].as_object() {
            for (piece, id) in v {
                let id = id.as_u64().unwrap() as u32;
                if id as usize >= id_to_piece.len() { id_to_piece.resize(id as usize + 1, String::new()); }
                id_to_piece[id as usize] = piece.clone();
                vocab.insert(piece.clone(), id);
            }
        }
        let mut merges = HashMap::new();
        if let Some(m) = model["merges"].as_array() {
            for (rank, mstr) in m.iter().enumerate() {
                let s = mstr.as_str().unwrap_or("");
                // Llama merges are "a b" space-separated; split on the FIRST space.
                if let Some(sp) = s.find(' ') {
                    let a = s[..sp].to_string();
                    let b = s[sp + 1..].to_string();
                    merges.insert((a, b), rank as u32);
                } else if let Some(arr) = mstr.as_array() {
                    if arr.len() == 2 {
                        let a = arr[0].as_str().unwrap_or("").to_string();
                        let b = arr[1].as_str().unwrap_or("").to_string();
                        merges.insert((a, b), rank as u32);
                    }
                }
            }
        }
        Tokenizer { vocab, id_to_piece, merges }
    }

    /// SentencePiece-BPE encode. add_bos prepends `<s>` (id 1).
    pub fn encode(&self, text: &str, add_bos: bool) -> Vec<u32> {
        // Normalizer: Prepend(▁); Replace(space -> ▁)
        let mut norm = String::with_capacity(text.len() + 4);
        norm.push('\u{2581}');
        for ch in text.chars() { norm.push(if ch == ' ' { '\u{2581}' } else { ch }); }

        let mut syms: Vec<String> = norm.chars().map(|c| c.to_string()).collect();

        loop {
            // find best (lowest rank) adjacent pair
            let mut best_rank = u32::MAX;
            let mut best_pair: Option<(String, String)> = None;
            for w in syms.windows(2) {
                if let Some(&rank) = self.merges.get(&(w[0].clone(), w[1].clone())) {
                    if rank < best_rank { best_rank = rank; best_pair = Some((w[0].clone(), w[1].clone())); }
                }
            }
            let Some((a, b)) = best_pair else { break; };
            let mut merged: Vec<String> = Vec::with_capacity(syms.len());
            let mut i = 0usize;
            while i < syms.len() {
                if i + 1 < syms.len() && syms[i] == a && syms[i + 1] == b {
                    merged.push(format!("{}{}", a, b));
                    i += 2;
                } else { merged.push(syms[i].clone()); i += 1; }
            }
            syms = merged;
        }

        let mut ids = Vec::new();
        if add_bos { ids.push(1); }
        for sym in syms {
            if let Some(&id) = self.vocab.get(&sym) { ids.push(id); continue; }
            // byte fallback: emit <0xXX> per UTF-8 byte
            let mut any = false;
            for &byte in sym.as_bytes() {
                let key = format!("<0x{:02X}>", byte);
                if let Some(&id) = self.vocab.get(&key) { ids.push(id); any = true; }
            }
            if !any { ids.push(0); }  // <unk>
        }
        ids
    }

    /// Detokenize ids back to text (▁→space, byte-fallback, strip 1 leading space).
    pub fn decode(&self, ids: &[u32]) -> String {
        let mut bytes: Vec<u8> = Vec::new();
        let mut pieces = String::new();
        let flush = |bytes: &mut Vec<u8>, pieces: &mut String| {
            if !bytes.is_empty() { pieces.push_str(&String::from_utf8_lossy(bytes)); bytes.clear(); }
        };
        for &id in ids {
            let piece = match self.id_to_piece.get(id as usize) { Some(p) => p.as_str(), None => continue };
            match piece {
                "<s>" | "</s>" | "<unk>" | "" => { flush(&mut bytes, &mut pieces); }
                p if p.starts_with("<0x") && p.ends_with('>') && p.len() == 6 => {
                    if let Ok(b) = u8::from_str_radix(&p[3..5], 16) { bytes.push(b); } else { flush(&mut bytes, &mut pieces); pieces.push_str(p); }
                }
                p => { flush(&mut bytes, &mut pieces); pieces.push_str(p); }
            }
        }
        flush(&mut bytes, &mut pieces);
        let text = pieces.replace('\u{2581}', " ");
        if let Some(stripped) = text.strip_prefix(' ') { stripped.to_string() } else { text }
    }
}
