//! Images for pdf.stamp: JPEG as it is (DCTDecode), PNG with its compressed data (FlateDecode
//! with the PNG predictors) or, with transparency, decoded and split into colour and alpha
//! (SMask). Limits against images that unpack to too much.

use std::io::{Read, Write};

use lopdf::{Dictionary, Object, Stream};

/// Most pixels of an image (e.g. 10,000 × 10,000).
pub const MAX_PIXELS: u64 = 25_000_000;

/// An image ready for the PDF: the image and, for transparency, its alpha channel.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub image: Stream,
    pub alpha: Option<Stream>,
}

/// Reads a PNG or JPEG file; `name` is how messages call it.
pub fn read(data: &[u8], name: &str) -> Result<Image, String> {
    let img = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(data).map_err(|e| format!("{name}: {e}"))?
    } else if data.starts_with(&[0xff, 0xd8]) {
        jpeg(data).map_err(|e| format!("{name}: {e}"))?
    } else {
        return Err(format!("{name} is not a PNG or JPEG image"));
    };
    size_ok(img.width, img.height).map_err(|e| format!("{name}: {e}"))?;
    Ok(img)
}

fn image_dict(width: u32, height: u32, space: Object, bits: u8, filter: &str) -> Dictionary {
    Dictionary::from_iter([
        ("Type", Object::Name(b"XObject".to_vec())),
        ("Subtype", Object::Name(b"Image".to_vec())),
        ("Width", Object::Integer(width.into())),
        ("Height", Object::Integer(height.into())),
        ("ColorSpace", space),
        ("BitsPerComponent", Object::Integer(bits.into())),
        ("Filter", Object::Name(filter.as_bytes().to_vec())),
    ])
}

fn jpeg(data: &[u8]) -> Result<Image, String> {
    // markers up to the start of frame (SOF0 to SOF15 without DHT, JPG and DAC)
    let mut i = 2;
    while i + 4 <= data.len() {
        if data[i] != 0xff {
            return Err("the JPEG is damaged".into());
        }
        let marker = data[i + 1];
        if marker == 0xff {
            i += 1;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([data[i + 2], data[i + 3]]));
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let f = data.get(i + 4..i + 10).ok_or("the JPEG is damaged")?;
            let height = u32::from(u16::from_be_bytes([f[1], f[2]]));
            let width = u32::from(u16::from_be_bytes([f[3], f[4]]));
            let space = match f[5] {
                1 => "DeviceGray",
                3 => "DeviceRGB",
                4 => "DeviceCMYK",
                n => return Err(format!("a JPEG with {n} colour components is not supported")),
            };
            let mut dict = image_dict(
                width,
                height,
                Object::Name(space.as_bytes().to_vec()),
                f[0],
                "DCTDecode",
            );
            if f[5] == 4 {
                // Adobe writes CMYK inverted
                dict.set(
                    "Decode",
                    Object::Array([1, 0, 1, 0, 1, 0, 1, 0].map(Object::Integer).to_vec()),
                );
            }
            return Ok(Image {
                width,
                height,
                image: Stream::new(dict, data.to_vec()),
                alpha: None,
            });
        }
        i += 2 + len;
    }
    Err("the JPEG has no size".into())
}

struct Png {
    width: u32,
    height: u32,
    depth: u8,
    color: u8,
    palette: Vec<u8>,
    transparency: Option<Vec<u8>>,
    data: Vec<u8>,
}

fn chunks(data: &[u8]) -> Result<Png, String> {
    let mut png = Png {
        width: 0,
        height: 0,
        depth: 0,
        color: 0,
        palette: Vec::new(),
        transparency: None,
        data: Vec::new(),
    };
    let mut i = 8;
    while i + 8 <= data.len() {
        let len = u32::from_be_bytes(data[i..i + 4].try_into().unwrap_or_default()) as usize;
        let kind = &data[i + 4..i + 8];
        let body = data.get(i + 8..i + 8 + len).ok_or("the PNG is damaged")?;
        match kind {
            b"IHDR" if len >= 13 => {
                png.width = u32::from_be_bytes(body[0..4].try_into().unwrap_or_default());
                png.height = u32::from_be_bytes(body[4..8].try_into().unwrap_or_default());
                (png.depth, png.color) = (body[8], body[9]);
                if body[12] != 0 {
                    return Err("interlaced PNG images are not supported".into());
                }
            }
            b"PLTE" => png.palette = body.to_vec(),
            b"tRNS" => png.transparency = Some(body.to_vec()),
            b"IDAT" => png.data.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        i += 12 + len;
    }
    if png.width == 0 || png.data.is_empty() {
        return Err("the PNG is damaged".into());
    }
    Ok(png)
}

fn png(data: &[u8]) -> Result<Image, String> {
    let p = chunks(data)?;
    let colors: u8 = match p.color {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return Err("the PNG is damaged".into()),
    };
    if !matches!(
        (p.color, p.depth),
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) | (2 | 4 | 6, 8 | 16)
    ) {
        return Err("the PNG is damaged".into());
    }
    size_ok(p.width, p.height)?;
    let space = match p.color {
        3 => {
            let n = (p.palette.len() / 3).max(1) as i64;
            Object::Array(vec![
                Object::Name(b"Indexed".to_vec()),
                Object::Name(b"DeviceRGB".to_vec()),
                Object::Integer(n - 1),
                Object::String(p.palette.clone(), lopdf::StringFormat::Hexadecimal),
            ])
        }
        0 | 4 => Object::Name(b"DeviceGray".to_vec()),
        _ => Object::Name(b"DeviceRGB".to_vec()),
    };
    let with_alpha = matches!(p.color, 4 | 6) || (p.color == 3 && p.transparency.is_some());
    if !with_alpha {
        // the compressed rows as they are, with the predictors of PNG
        let mut dict = image_dict(p.width, p.height, space, p.depth, "FlateDecode");
        dict.set(
            "DecodeParms",
            Dictionary::from_iter([
                ("Predictor", Object::Integer(15)),
                ("Colors", Object::Integer(colors.into())),
                ("BitsPerComponent", Object::Integer(p.depth.into())),
                ("Columns", Object::Integer(p.width.into())),
            ]),
        );
        return Ok(Image {
            width: p.width,
            height: p.height,
            image: Stream::new(dict, p.data),
            alpha: None,
        });
    }
    let (pixels, alpha) = split_alpha(&p, colors)?;
    let image = Stream::new(
        image_dict(p.width, p.height, space, p.depth, "FlateDecode"),
        deflate(&pixels),
    );
    let alpha_bits = if p.color == 3 { 8 } else { p.depth };
    let mask = image_dict(
        p.width,
        p.height,
        Object::Name(b"DeviceGray".to_vec()),
        alpha_bits,
        "FlateDecode",
    );
    Ok(Image {
        width: p.width,
        height: p.height,
        image,
        alpha: Some(Stream::new(mask, deflate(&alpha))),
    })
}

/// The rows without filters, split into colour (or palette index) and alpha.
fn split_alpha(p: &Png, colors: u8) -> Result<(Vec<u8>, Vec<u8>), String> {
    let bits = usize::from(colors) * usize::from(p.depth);
    let stride = (p.width as usize * bits).div_ceil(8);
    let bpp = bits.div_ceil(8).max(1);
    let expected = (stride + 1) * p.height as usize;
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(p.data.as_slice())
        .take(expected as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|_| "the PNG cannot be unpacked")?;
    if raw.len() < expected {
        return Err("the PNG is damaged".into());
    }
    let mut prev = vec![0u8; stride];
    let mut rows = Vec::with_capacity(stride * p.height as usize);
    for row in raw[..expected].chunks(stride + 1) {
        let mut cur = row[1..].to_vec();
        unfilter(row[0], &mut cur, &prev, bpp)?;
        rows.extend_from_slice(&cur);
        prev = cur;
    }
    if p.color == 3 {
        // palette with tRNS: the alpha of each index, 255 after the list
        let t = p.transparency.as_deref().unwrap_or_default();
        let per_byte = 8 / usize::from(p.depth);
        let mut alpha = Vec::with_capacity(p.width as usize * p.height as usize);
        for row in rows.chunks(stride) {
            for x in 0..p.width as usize {
                let byte = row[x / per_byte];
                let shift = 8 - usize::from(p.depth) * (x % per_byte + 1);
                let index = (byte >> shift) & ((1u16 << p.depth) - 1) as u8;
                alpha.push(t.get(usize::from(index)).copied().unwrap_or(255));
            }
        }
        return Ok((rows, alpha));
    }
    let size = usize::from(p.depth / 8);
    let (mut color, mut alpha) = (Vec::new(), Vec::new());
    for px in rows.chunks(bpp) {
        let split = px.len() - size;
        color.extend_from_slice(&px[..split]);
        alpha.extend_from_slice(&px[split..]);
    }
    Ok((color, alpha))
}

fn unfilter(kind: u8, cur: &mut [u8], prev: &[u8], bpp: usize) -> Result<(), String> {
    for i in 0..cur.len() {
        let a = if i >= bpp { cur[i - bpp] } else { 0 };
        let b = prev[i];
        let c = if i >= bpp { prev[i - bpp] } else { 0 };
        cur[i] = cur[i].wrapping_add(match kind {
            0 => 0,
            1 => a,
            2 => b,
            3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
            4 => {
                let p = i16::from(a) + i16::from(b) - i16::from(c);
                let (pa, pb, pc) = (
                    (p - i16::from(a)).abs(),
                    (p - i16::from(b)).abs(),
                    (p - i16::from(c)).abs(),
                );
                if pa <= pb && pa <= pc {
                    a
                } else if pb <= pc {
                    b
                } else {
                    c
                }
            }
            _ => return Err("the PNG is damaged".into()),
        });
    }
    Ok(())
}

fn deflate(data: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    // writing to a Vec does not fail
    let _ = e.write_all(data);
    e.finish().unwrap_or_default()
}

/// Refuses images without pixels and with more than MAX_PIXELS (they would take too much memory).
fn size_ok(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("the image has no pixels".into());
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(format!(
            "the image has too many pixels ({width} × {height}, at most 25,000,000)"
        ));
    }
    Ok(())
}
