//! PDF size reduction, pure Rust (no Ghostscript).
//!
//! Pictures inside the PDF are decoded, scaled down and saved again as JPEG.
//! Text, vector graphics and fonts are kept as they are; all other streams
//! are compressed and the file is written with object streams.
//!
//! "Target size" tries a ladder of settings (best quality first) and keeps the
//! best one that fits under the target.

use std::collections::HashSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageBuffer, Luma, Rgb, codecs::jpeg::JpegEncoder, imageops::FilterType};
use lopdf::{Dictionary, Document, Object, ObjectId, SaveOptions, Stream};
use rayon::prelude::*;

/// What the user picked.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    /// Reduce until the file is at most this many bytes.
    Target(u64),
    /// One fixed setting.
    Quality(Level),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    High,
    Medium,
    Low,
}

/// One compression setting: JPEG quality and longest picture side in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub quality: u8,
    pub max_side: u32,
}

/// Best quality first. Target mode looks for the first step that fits.
const LADDER: &[Step] = &[
    Step { quality: 85, max_side: 4000 },
    Step { quality: 80, max_side: 3300 },
    Step { quality: 75, max_side: 2800 },
    Step { quality: 70, max_side: 2400 },
    Step { quality: 65, max_side: 2100 },
    Step { quality: 60, max_side: 1850 },
    Step { quality: 55, max_side: 1650 },
    Step { quality: 50, max_side: 1450 },
    Step { quality: 45, max_side: 1250 },
    Step { quality: 40, max_side: 1100 },
    Step { quality: 35, max_side: 950 },
    Step { quality: 30, max_side: 820 },
    Step { quality: 25, max_side: 700 },
    Step { quality: 20, max_side: 600 },
    Step { quality: 15, max_side: 500 },
];

impl Level {
    pub fn step(self) -> Step {
        match self {
            Level::High => Step { quality: 80, max_side: 3000 },
            Level::Medium => Step { quality: 60, max_side: 1800 },
            Level::Low => Step { quality: 40, max_side: 1100 },
        }
    }
}

pub struct Outcome {
    pub output: PathBuf,
    pub old_size: u64,
    pub new_size: u64,
    /// Target mode only: false when even the strongest setting was too big.
    pub reached: bool,
    pub note: String,
}

/// A picture in the PDF that we know how to re-encode.
struct Picture {
    id: ObjectId,
    gray: bool,
    /// Soft masks are kept lossless (Flate), only scaled.
    is_mask: bool,
}

/// Output name: "name (reduced).pdf" next to the original, or in `out_dir`.
pub fn output_path(input: &Path, out_dir: Option<&Path>) -> PathBuf {
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "output".into());
    let dir = out_dir.map(Path::to_path_buf).unwrap_or_else(|| input.parent().unwrap_or(Path::new(".")).to_path_buf());
    dir.join(format!("{stem} (reduced).pdf"))
}

/// Reduces one file. `progress` gets short status texts.
pub fn reduce_file(
    input: &Path,
    out_dir: Option<&Path>,
    mode: Mode,
    progress: &dyn Fn(String),
) -> Result<Outcome, String> {
    let old_size = std::fs::metadata(input).map_err(|e| e.to_string())?.len();
    progress("Reading PDF...".into());
    let mut doc = Document::load(input).map_err(|e| format!("cannot read PDF: {e}"))?;
    if doc.trailer.has(b"Encrypt") {
        return Err("PDF is password protected".into());
    }
    // Opened without a password: write the result unencrypted.
    doc.encryption_state = None;

    doc.delete_zero_length_streams();
    doc.prune_objects();
    let pictures = find_pictures(&doc);

    let output = output_path(input, out_dir);
    let (bytes, reached, note) = match mode {
        Mode::Quality(level) => {
            progress("Compressing pictures...".into());
            let bytes = build(&doc, &pictures, Some(level.step()))?;
            (bytes, true, String::new())
        }
        Mode::Target(target) => {
            // Lossless clean-up first: maybe that already fits.
            progress("Checking lossless compression...".into());
            let lossless = build(&doc, &pictures, None)?;
            if lossless.len() as u64 <= target {
                (lossless, true, "fits without touching pictures".into())
            } else if pictures.is_empty() {
                (lossless, false, "no pictures to compress".into())
            } else {
                // Binary search for the first (best) ladder step that fits.
                let (mut lo, mut hi) = (0usize, LADDER.len() - 1);
                let mut best: Option<(usize, Vec<u8>)> = None;
                let mut smallest: Option<(usize, Vec<u8>)> = None;
                loop {
                    let mid = (lo + hi) / 2;
                    let s = LADDER[mid];
                    progress(format!("Trying quality {} / max {} px...", s.quality, s.max_side));
                    let bytes = build(&doc, &pictures, Some(s))?;
                    let fits = bytes.len() as u64 <= target;
                    if smallest.as_ref().is_none_or(|(_, b)| bytes.len() < b.len()) {
                        smallest = Some((mid, bytes.clone()));
                    }
                    if fits {
                        best = Some((mid, bytes));
                        if mid == 0 {
                            break;
                        }
                        hi = mid - 1;
                    } else {
                        lo = mid + 1;
                    }
                    if lo > hi {
                        break;
                    }
                }
                match best {
                    Some((i, b)) => (b, true, format!("quality {}, max {} px", LADDER[i].quality, LADDER[i].max_side)),
                    None => {
                        let (i, b) = smallest.unwrap();
                        (b, false, format!("smallest possible: quality {}, max {} px", LADDER[i].quality, LADDER[i].max_side))
                    }
                }
            }
        }
    };

    // Never make a file bigger.
    let (bytes, note) = if bytes.len() as u64 >= old_size {
        (std::fs::read(input).map_err(|e| e.to_string())?, "could not make it smaller; copy of original".to_string())
    } else {
        (bytes, note)
    };

    progress("Writing...".into());
    std::fs::write(&output, &bytes).map_err(|e| format!("cannot write {}: {e}", output.display()))?;
    Ok(Outcome { output, old_size, new_size: bytes.len() as u64, reached, note })
}

/// Makes a copy of `doc` with pictures re-encoded at `step` (or untouched when None)
/// and returns the saved file bytes.
fn build(doc: &Document, pictures: &[Picture], step: Option<Step>) -> Result<Vec<u8>, String> {
    let mut doc = doc.clone();
    if let Some(step) = step {
        let new_streams: Vec<(ObjectId, Stream)> = pictures
            .par_iter()
            .filter_map(|p| {
                let Ok(Object::Stream(s)) = doc.get_object(p.id) else { return None };
                reencode(s, p, step).map(|n| (p.id, n))
            })
            .collect();
        for (id, s) in new_streams {
            doc.objects.insert(id, Object::Stream(s));
        }
    }
    doc.compress();
    let mut out = Vec::new();
    let opts = SaveOptions::builder().use_object_streams(true).use_xref_streams(true).compression_level(9).build();
    doc.save_with_options(&mut out, opts).map_err(|e| format!("cannot save PDF: {e}"))?;
    Ok(out)
}

/// Lists all image streams we can safely decode and re-encode.
fn find_pictures(doc: &Document) -> Vec<Picture> {
    // Images used as soft masks.
    let mut masks = HashSet::new();
    for obj in doc.objects.values() {
        if let Object::Stream(s) = obj {
            if let Ok(Object::Reference(r)) = s.dict.get(b"SMask") {
                masks.insert(*r);
            }
        }
    }

    let mut out = Vec::new();
    for (&id, obj) in &doc.objects {
        let Object::Stream(s) = obj else { continue };
        let d = &s.dict;
        if !name_is(d.get(b"Subtype").ok(), b"Image") {
            continue;
        }
        if d.get(b"ImageMask").and_then(Object::as_bool).unwrap_or(false) {
            continue;
        }
        // Inverting Decode arrays and colour-key masks depend on exact pixel values.
        if !default_decode(d) || d.has(b"Mask") && !matches!(d.get(b"Mask"), Ok(Object::Reference(_))) {
            continue;
        }
        let w = int(d, b"Width");
        let h = int(d, b"Height");
        if w < 32 || h < 32 || s.content.len() < 8 * 1024 {
            continue; // too small to matter
        }
        let Some(filter) = single_filter(d) else { continue };
        let Some(comps) = components(doc, d.get(b"ColorSpace").ok()) else { continue };
        let bpc = int(d, b"BitsPerComponent");
        // CMYK is skipped: inverted Adobe CMYK JPEGs are easy to get wrong.
        if comps == 4 {
            continue;
        }
        match filter.as_slice() {
            b"DCTDecode" => {}
            b"FlateDecode" | b"" if bpc == 8 => {}
            _ => continue,
        }
        let is_mask = masks.contains(&id);
        out.push(Picture { id, gray: comps == 1, is_mask });
    }
    out
}

/// Re-encodes one picture; None when it can't be decoded or wouldn't get smaller.
fn reencode(s: &Stream, p: &Picture, step: Step) -> Option<Stream> {
    let d = &s.dict;
    let w = int(d, b"Width") as u32;
    let h = int(d, b"Height") as u32;
    let filter = single_filter(d)?;

    let img: DynamicImage = if filter == b"DCTDecode" {
        let img = image::load_from_memory_with_format(&s.content, image::ImageFormat::Jpeg).ok()?;
        if p.gray { DynamicImage::ImageLuma8(img.to_luma8()) } else { DynamicImage::ImageRgb8(img.to_rgb8()) }
    } else {
        let raw = s.decompressed_content_with_limit(400 * 1024 * 1024).ok()?;
        let n = if p.gray { 1 } else { 3 };
        let need = (w as usize) * (h as usize) * n;
        if raw.len() < need {
            return None;
        }
        let raw = raw[..need].to_vec();
        if p.gray {
            DynamicImage::ImageLuma8(ImageBuffer::<Luma<u8>, _>::from_raw(w, h, raw)?)
        } else {
            DynamicImage::ImageRgb8(ImageBuffer::<Rgb<u8>, _>::from_raw(w, h, raw)?)
        }
    };

    let longest = w.max(h);
    let img = if longest > step.max_side {
        let scale = step.max_side as f64 / longest as f64;
        let nw = ((w as f64 * scale).round() as u32).max(1);
        let nh = ((h as f64 * scale).round() as u32).max(1);
        img.resize_exact(nw, nh, FilterType::Triangle)
    } else {
        img
    };
    let (nw, nh) = (img.width(), img.height());

    let mut dict = Dictionary::new();
    for (k, v) in d.iter() {
        if !matches!(k.as_slice(), b"Filter" | b"DecodeParms" | b"Length" | b"Width" | b"Height" | b"ColorSpace" | b"BitsPerComponent") {
            dict.set(k.clone(), v.clone());
        }
    }
    dict.set("Width", nw as i64);
    dict.set("Height", nh as i64);
    dict.set("BitsPerComponent", 8);

    let new_stream = if p.is_mask {
        // Keep soft masks lossless; only scale.
        if nw == w && nh == h {
            return None;
        }
        dict.set("ColorSpace", "DeviceGray");
        let mut st = Stream::new(dict, img.to_luma8().into_raw());
        st.compress().ok()?;
        st
    } else {
        let mut jpg = Vec::new();
        let enc = JpegEncoder::new_with_quality(Cursor::new(&mut jpg), step.quality);
        if p.gray {
            img.to_luma8().write_with_encoder(enc).ok()?;
        } else {
            img.to_rgb8().write_with_encoder(enc).ok()?;
        }
        // Same channel count as before, so the original colour space (and ICC profile) stays valid.
        dict.set("ColorSpace", d.get(b"ColorSpace").ok()?.clone());
        dict.set("Filter", "DCTDecode");
        Stream::new(dict, jpg).with_compression(false)
    };

    (new_stream.content.len() < s.content.len()).then_some(new_stream)
}

fn name_is(o: Option<&Object>, name: &[u8]) -> bool {
    matches!(o, Some(Object::Name(n)) if n == name)
}

fn int(d: &Dictionary, key: &[u8]) -> i64 {
    d.get(key).and_then(Object::as_i64).unwrap_or(0)
}

/// The stream's only filter (empty for none); None for filter chains.
fn single_filter(d: &Dictionary) -> Option<Vec<u8>> {
    match d.get(b"Filter") {
        Err(_) => Some(Vec::new()),
        Ok(Object::Name(n)) => Some(n.clone()),
        Ok(Object::Array(a)) if a.len() == 1 => a[0].as_name().ok().map(<[u8]>::to_vec),
        Ok(Object::Array(a)) if a.is_empty() => Some(Vec::new()),
        _ => None,
    }
}

/// Number of colour components for colour spaces we support (1, 3, or 4 = CMYK).
fn components(doc: &Document, cs: Option<&Object>) -> Option<usize> {
    let cs = match cs? {
        Object::Reference(r) => doc.get_object(*r).ok()?,
        o => o,
    };
    match cs {
        Object::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"CalGray" | b"G" => Some(1),
            b"DeviceRGB" | b"CalRGB" | b"RGB" => Some(3),
            b"DeviceCMYK" | b"CMYK" => Some(4),
            _ => None,
        },
        Object::Array(a) if name_is(a.first(), b"ICCBased") => {
            let r = a.get(1)?.as_reference().ok()?;
            let Object::Stream(s) = doc.get_object(r).ok()? else { return None };
            match s.dict.get(b"N").and_then(Object::as_i64).ok()? {
                1 => Some(1),
                3 => Some(3),
                _ => None,
            }
        }
        Object::Array(a) if name_is(a.first(), b"CalRGB") => Some(3),
        Object::Array(a) if name_is(a.first(), b"CalGray") => Some(1),
        _ => None,
    }
}

pub fn fmt_size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 { format!("{mb:.2} MB") } else { format!("{:.0} KB", bytes as f64 / 1024.0) }
}

/// True when there is no Decode array or it is the identity [0 1 0 1 ...].
fn default_decode(d: &Dictionary) -> bool {
    match d.get(b"Decode") {
        Err(_) => true,
        Ok(Object::Array(a)) => a.iter().enumerate().all(|(i, v)| {
            let x = v.as_float().ok().or_else(|| v.as_i64().ok().map(|n| n as f32));
            x == Some((i % 2) as f32)
        }),
        Ok(_) => false,
    }
}
