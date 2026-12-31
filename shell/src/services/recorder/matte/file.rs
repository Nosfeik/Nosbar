//! A `.tflite` file: the layers of a network, in order, and its weights. It
//! is only read, and nothing it says is believed without looking.

use std::collections::HashMap;

/// A tensor of the file.
#[derive(Default)]
pub struct Tensor {
    pub shape: Vec<usize>,
    /// What it always is, if it comes in the file.
    pub fixed: Option<Vec<f32>>,
    pub ints: Vec<i32>,
}

/// A layer: what it does (`BuiltinOperator`), with what.
pub struct Layer {
    pub what: u32,
    /// The name of one that is not in the standard.
    pub own: String,
    /// -1: not given.
    pub from: Vec<i32>,
    pub to: usize,
    /// Its options by their place in the table: a byte or the start of a
    /// whole number, as each one is.
    bytes: HashMap<usize, [u8; 4]>,
    /// The options of one that is not in the standard, as whole numbers.
    pub more: Vec<i32>,
}

impl Layer {
    pub fn byte(&self, i: usize) -> u8 {
        self.bytes.get(&i).map_or(0, |b| b[0])
    }

    pub fn int(&self, i: usize, or: i32) -> i32 {
        self.bytes.get(&i).map_or(or, |b| i32::from_le_bytes(*b))
    }
}

pub struct File {
    pub tensors: Vec<Tensor>,
    pub layers: Vec<Layer>,
    pub input: usize,
    pub output: usize,
}

/// More of anything than this is not one of ours.
const MANY: usize = 4096;

#[derive(Clone, Copy)]
struct Bytes<'a>(&'a [u8]);

/// A table of the file, by where it starts.
#[derive(Clone, Copy)]
struct Table<'a>(Bytes<'a>, usize);

impl<'a> Bytes<'a> {
    fn four(self, at: usize) -> Option<[u8; 4]> {
        self.0.get(at..at.checked_add(4)?)?.try_into().ok()
    }

    fn int(self, at: usize) -> Option<i32> {
        self.four(at).map(i32::from_le_bytes)
    }

    fn far(self, at: usize) -> Option<usize> {
        at.checked_add(u32::from_le_bytes(self.four(at)?) as usize)
    }

    fn short(self, at: usize) -> Option<usize> {
        let b = self.0.get(at..at.checked_add(2)?)?;
        Some(u16::from_le_bytes([b[0], b[1]]) as usize)
    }
}

impl<'a> Table<'a> {
    fn field(self, i: usize) -> Option<usize> {
        let (b, at) = (self.0, self.1);
        let v = usize::try_from(at as i64 - i64::from(b.int(at)?)).ok()?;
        let slot = 4 + 2 * i;
        if slot + 2 > b.short(v)? {
            return None;
        }
        b.short(v + slot).filter(|o| *o > 0).map(|o| at + o)
    }

    fn table(self, i: usize) -> Option<Table<'a>> {
        Some(Table(self.0, self.0.far(self.field(i)?)?))
    }

    /// Where a list starts and how many it has.
    fn list(self, i: usize) -> Option<(usize, usize)> {
        let at = self.0.far(self.field(i)?)?;
        Some((at + 4, self.0.int(at)?.try_into().ok()?))
    }

    fn bytes(self, i: usize) -> &'a [u8] {
        self.list(i).and_then(|(at, n)| self.0 .0.get(at..at.checked_add(n)?)).unwrap_or(&[])
    }

    fn ints(self, i: usize) -> Vec<i32> {
        let Some((at, n)) = self.list(i) else { return vec![] };
        (0..n.min(MANY)).map_while(|k| self.0.int(at + k * 4)).collect()
    }

    fn tables(self, i: usize) -> Vec<Table<'a>> {
        let Some((at, n)) = self.list(i) else { return vec![] };
        (0..n.min(MANY)).map_while(|k| Some(Table(self.0, self.0.far(at + k * 4)?))).collect()
    }

    fn byte(self, i: usize) -> u8 {
        self.field(i).and_then(|at| self.0 .0.get(at)).copied().unwrap_or(0)
    }

    fn int(self, i: usize) -> i32 {
        self.field(i).and_then(|at| self.0.int(at)).unwrap_or(0)
    }
}

/// A number of 16 bits as one of 32.
fn half(h: u16) -> f32 {
    let (sign, exp, part) = ((h as u32 >> 15) << 31, (h >> 10) & 31, (h & 1023) as u32);
    match exp {
        0 => f32::from_bits(sign | (part as f32 / 16_777_216.0).to_bits()),
        31 => f32::from_bits(sign | 0x7f80_0000 | part << 13),
        _ => f32::from_bits(sign | (exp as u32 + 112) << 23 | part << 13),
    }
}

const DEQUANTIZE: u32 = 6;

pub fn read(bytes: &[u8]) -> Option<File> {
    let b = Bytes(bytes);
    if bytes.get(4..8)? != b"TFL3" {
        return None;
    }
    let model = Table(b, b.far(0)?);
    let codes: Vec<(u32, &str)> = model
        .tables(1)
        .iter()
        .map(|c| (i32::from(c.byte(0)).max(c.int(3)) as u32, std::str::from_utf8(c.bytes(1)).unwrap_or("")))
        .collect();
    let graph = *model.tables(2).first()?;
    let buffers = model.tables(4);
    let mut tensors = vec![];
    for t in graph.tables(0) {
        let shape: Vec<usize> = t.ints(0).iter().map(|n| usize::try_from(*n).ok()).collect::<Option<_>>()?;
        let raw = buffers.get(usize::try_from(t.int(2)).ok()?)?.bytes(0);
        let mut made = Tensor { shape, ..Tensor::default() };
        if !raw.is_empty() {
            match t.byte(1) {
                0 => made.fixed = Some(raw.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()),
                1 => made.fixed = Some(raw.as_chunks::<2>().0.iter().map(|b| half(u16::from_le_bytes(*b))).collect()),
                2 => made.ints = raw.as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b)).collect(),
                _ => return None,
            }
            if made.fixed.as_ref().is_some_and(|f| f.len() != made.shape.iter().product::<usize>()) {
                return None;
            }
        }
        tensors.push(made);
    }
    let many = tensors.len();
    let known = |i: i32| usize::try_from(i).ok().filter(|i| *i < many);
    let mut layers = vec![];
    let mut moved = vec![];
    for o in graph.tables(3) {
        let (what, own) = *codes.get(o.int(0) as usize)?;
        let from = o.ints(1);
        if from.iter().any(|i| *i >= many as i32) {
            return None;
        }
        let to = known(*o.ints(2).first()?)?;
        if what == DEQUANTIZE {
            // Weights kept small in the file: they are whole already.
            moved.push((known(*from.first()?)?, to));
            continue;
        }
        let options = o.table(4);
        let bytes = (0..12).filter_map(|i| {
            let at = options?.field(i)?;
            let mut four = [0; 4];
            four.iter_mut().zip(bytes.get(at..)?).for_each(|(o, b)| *o = *b);
            Some((i, four))
        });
        let more = o.bytes(5).as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b)).collect();
        layers.push(Layer { what, own: own.into(), from, to, bytes: bytes.collect(), more });
    }
    for (from, to) in moved {
        tensors[to].fixed = tensors[from].fixed.take();
    }
    let one = |i: usize| known(*graph.ints(i).first()?);
    let (input, output) = (one(1)?, one(2)?);
    Some(File { tensors, layers, input, output })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves() {
        for (h, f) in [(0x3c00, 1.0), (0xc000, -2.0), (0x3555, 0.333_251_95), (0, 0.0), (1, 5.960_464_5e-8), (0x7bff, 65504.0)] {
            assert_eq!(half(h), f, "{h:x}");
        }
        assert!(half(0x7e00).is_nan());
    }

    #[test]
    fn what_is_no_model_is_not_read() {
        assert!(read(b"").is_none() && read(&[0; 64]).is_none());
        let mut bad = vec![0xff; 256];
        bad[4..8].copy_from_slice(b"TFL3");
        assert!(read(&bad).is_none());
        bad[..4].copy_from_slice(&16u32.to_le_bytes());
        assert!(read(&bad).is_none());
    }
}
