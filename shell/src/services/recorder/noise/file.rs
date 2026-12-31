//! What a model comes in: a `.tar.gz` with three ONNX graphs. Only their
//! layers with weights are read, in the order they run; how they go together
//! is known (`net.rs`).

use std::collections::HashMap;
use std::io::Read;

/// Numbers in rows, the last side the closest together.
#[derive(Default, Clone)]
pub struct Tensor {
    pub sides: Vec<usize>,
    pub all: Vec<f32>,
}

/// The layers of one graph.
#[derive(Default)]
pub struct Graph {
    pub convs: Vec<Conv>,
    pub grus: Vec<Gru>,
    /// Linear, in groups: `[group][in][out]`.
    pub lines: Vec<Tensor>,
}

pub struct Conv {
    /// `[out][in of its group][time][frequency]`, or `[in][1][1][frequency]`
    /// when it goes `up`.
    pub w: Tensor,
    pub bias: Vec<f32>,
    pub groups: usize,
    pub stride: usize,
    pub up: bool,
}

/// Weights of its input and of its state, and what is added: `z`, `r` and
/// the new state, each one after the other.
pub struct Gru {
    pub w: Tensor,
    pub r: Tensor,
    pub b: Vec<f32>,
}

/// A file of the archive, by the end of its name.
pub fn unpack(archive: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    let mut tar = vec![];
    flate2::read::GzDecoder::new(archive).read_to_end(&mut tar).map_err(|e| e.to_string())?;
    let mut files = HashMap::new();
    let mut at = 0;
    while let Some(head) = tar.get(at..at + 512).filter(|h| h[0] != 0) {
        let text = |r: std::ops::Range<usize>| String::from_utf8_lossy(&head[r]).trim_matches(['\0', ' ']).to_owned();
        let size = usize::from_str_radix(&text(124..136), 8).map_err(|e| e.to_string())?;
        let name = text(0..100);
        let data = tar.get(at + 512..at + 512 + size).ok_or("cut short")?;
        files.insert(name.rsplit('/').next().unwrap_or_default().to_owned(), data.to_vec());
        at += 512 + size.div_ceil(512) * 512;
    }
    Ok(files)
}

// ---------------------------------------------------------------- protobuf

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

impl<'a> Field<'a> {
    fn bytes(&self) -> &'a [u8] {
        if let Field::Bytes(b) = self { b } else { &[] }
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
    /// One number, or many together.
    fn numbers(&self) -> Vec<u64> {
        match self {
            Field::Number(n) => vec![*n],
            Field::Bytes(b) => {
                let (mut b, mut all) = (*b, vec![]);
                while let Some(n) = varint(&mut b) {
                    all.push(n);
                }
                all
            }
        }
    }
}

fn varint(b: &mut &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for shift in (0..64).step_by(7) {
        let (first, rest) = b.split_first()?;
        *b = rest;
        n |= u64::from(first & 127) << shift;
        if first & 128 == 0 {
            return Some(n);
        }
    }
    None
}

fn cut<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (a, rest) = b.split_at_checked(n)?;
    *b = rest;
    Some(a)
}

fn fields(mut b: &[u8]) -> impl Iterator<Item = (u64, Field<'_>)> {
    std::iter::from_fn(move || {
        let key = varint(&mut b)?;
        let field = match key & 7 {
            0 => Field::Number(varint(&mut b)?),
            1 => Field::Bytes(cut(&mut b, 8)?),
            5 => Field::Bytes(cut(&mut b, 4)?),
            2 => {
                let n = varint(&mut b)?;
                Field::Bytes(cut(&mut b, usize::try_from(n).ok()?)?)
            }
            _ => return None,
        };
        Some((key >> 3, field))
    })
}

// -------------------------------------------------------------------- ONNX

/// Its name and its numbers, if they are 32-bit floats.
fn tensor(b: &[u8]) -> (String, Option<Tensor>) {
    let (mut t, mut name, mut kind) = (Tensor::default(), String::new(), 0);
    for (n, f) in fields(b) {
        match n {
            1 => t.sides.extend(f.numbers().iter().map(|n| *n as usize)),
            2 => kind = f.numbers().first().copied().unwrap_or(0),
            8 => name = f.text(),
            9 => t.all = f.bytes().as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect(),
            _ => {}
        }
    }
    let whole = kind == 1 && t.sides.iter().try_fold(1usize, |a, b| a.checked_mul(*b)) == Some(t.all.len());
    (name, whole.then_some(t))
}

pub fn graph(b: &[u8]) -> Result<Graph, String> {
    let graph = fields(b).find(|(n, _)| *n == 7).ok_or("no graph")?.1.bytes();
    let mut known: HashMap<String, Tensor> = HashMap::new();
    for (_, f) in fields(graph).filter(|(n, _)| *n == 5) {
        if let (name, Some(t)) = tensor(f.bytes()) {
            known.insert(name, t);
        }
    }
    let mut g = Graph::default();
    for (_, f) in fields(graph).filter(|(n, _)| *n == 1) {
        let (mut takes, mut gives, mut op) = (vec![], String::new(), String::new());
        let (mut value, mut numbers) = (None, HashMap::new());
        for (n, f) in fields(f.bytes()) {
            match n {
                1 => takes.push(f.text()),
                2 if gives.is_empty() => gives = f.text(),
                4 => op = f.text(),
                5 => {
                    let mut name = String::new();
                    for (n, f) in fields(f.bytes()) {
                        match n {
                            1 => name = f.text(),
                            5 => value = tensor(f.bytes()).1,
                            3 | 8 => numbers.entry(name.clone()).or_insert_with(Vec::new).extend(f.numbers()),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        let weight = |i: usize| takes.get(i).and_then(|n| known.get(n)).cloned();
        let need = |i: usize| weight(i).ok_or_else(|| format!("{op}: no weights"));
        let number = |name: &str| numbers.get(name).and_then(|v| v.last()).map_or(1, |n| *n as usize);
        match op.as_str() {
            "Constant" => _ = value.map(|t| known.insert(gives, t)),
            "Conv" | "ConvTranspose" => {
                let w = need(1)?;
                if w.sides.len() != 4 {
                    return Err(format!("{op}: {:?}", w.sides));
                }
                let bias = weight(2).map(|t| t.all).unwrap_or_default();
                g.convs.push(Conv { w, bias, groups: number("group"), stride: number("strides"), up: op == "ConvTranspose" });
            }
            "GRU" => g.grus.push(Gru { w: need(1)?, r: need(2)?, b: need(3)?.all }),
            "Einsum" => g.lines.push(need(1)?),
            _ => {}
        }
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A field with bytes in it.
    fn b(n: u8, inside: &[u8]) -> Vec<u8> {
        assert!(inside.len() < 128);
        [&[n << 3 | 2, inside.len() as u8], inside].concat()
    }
    fn all(parts: &[Vec<u8>]) -> Vec<u8> {
        parts.concat()
    }
    fn floats(name: &str, sides: &[u8], v: &[f32]) -> Vec<u8> {
        let data: Vec<u8> = v.iter().flat_map(|v| v.to_le_bytes()).collect();
        all(&[b(1, sides), vec![2 << 3, 1], b(8, name.as_bytes()), b(9, &data)])
    }

    #[test]
    fn the_layers_come_out_with_their_weights() {
        // A convolution whose weights are apart, and a GRU with one that is
        // the value of a constant.
        let attribute = |name: &str, n: &[u8]| b(5, &all(&[b(1, name.as_bytes()), b(8, n)]));
        let conv = all(&[b(1, b"x"), b(1, b"w"), b(1, b"b"), b(2, b"y"), b(4, b"Conv"), attribute("strides", &[1, 2]), b(5, &all(&[b(1, b"group"), vec![3 << 3, 2]]))]);
        let value = all(&[b(2, b"c"), b(4, b"Constant"), b(5, &all(&[b(1, b"value"), b(5, &floats("", &[2], &[7.0, 8.0]))]))]);
        let gru = all(&[b(1, b"y"), b(1, b"c"), b(1, b"c"), b(1, b"c"), b(4, b"GRU")]);
        let nodes = [conv, value, gru].map(|n| b(1, &n)).concat();
        let weights = [floats("w", &[2, 1, 1, 1], &[1.0, -2.0]), floats("b", &[2], &[0.5, 0.25])].map(|t| b(5, &t)).concat();
        let inside = [nodes, weights].concat();
        let file = [&[7 << 3 | 2, inside.len() as u8 & 127 | 128, (inside.len() >> 7) as u8][..], &inside].concat();
        let g = graph(&file).unwrap();
        let c = &g.convs[0];
        assert_eq!((&c.w.sides[..], &c.w.all[..], &c.bias[..]), (&[2, 1, 1, 1][..], &[1.0, -2.0][..], &[0.5, 0.25][..]));
        assert_eq!((c.groups, c.stride, c.up), (2, 2, false));
        assert_eq!((g.grus.len(), &g.grus[0].b[..], g.lines.len()), (1, &[7.0, 8.0][..], 0));
        // Cut anywhere, it says no or has less in it.
        for n in 0..file.len() {
            assert!(graph(&file[..n]).is_err(), "{n}");
        }
    }

    #[test]
    fn an_archive_gives_its_files() {
        let mut tar = vec![];
        for (name, data) in [("tmp/export/a.onnx", vec![1u8; 700]), ("tmp/export/b.onnx", vec![2; 3])] {
            let mut head = [0u8; 512];
            head[..name.len()].copy_from_slice(name.as_bytes());
            head[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
            tar.extend(head);
            tar.extend(&data);
            tar.resize(tar.len().next_multiple_of(512), 0);
        }
        tar.extend([0; 1024]);
        let gz = |tar: &[u8]| {
            let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
            z.write_all(tar).unwrap();
            z.finish().unwrap()
        };
        let files = unpack(&gz(&tar)).unwrap();
        assert_eq!((files.len(), files["a.onnx"].len(), &files["b.onnx"][..]), (2, 700, &[2, 2, 2][..]));
        assert!(unpack(&gz(&tar[..900])).is_err() && unpack(b"no").is_err());
    }
}
