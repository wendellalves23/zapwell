//! Crops, turns, and draws on a picture on its way out, so an attachment can
//! be trimmed and marked up before it is sent.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use crate::model::{PictureCrop, PictureSource, PictureStroke};

/// Quality of an opaque picture written back. The send path passes a JPEG
/// through untouched, so this is the only lossy step for one.
const QUALITY: u8 = 92;

/// A cropped picture, encoded, with the extension its format goes by.
#[derive(Debug)]
pub struct Edited {
    pub bytes: Vec<u8>,
    pub extension: &'static str,
}

/// Largest side of a staged picture's review texture.
pub(crate) const PREVIEW_SIDE: usize = 1024;

/// Resize pasted pixels on a blocking worker, premultiplying transparent colours first.
pub(crate) fn preview(width: usize, height: usize, rgba: &[u8]) -> Option<egui::ColorImage> {
    let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    // Validate before allocating; opaque pastes can keep borrowing their source.
    image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, rgba)?;
    let mut pixels = Cow::Borrowed(rgba);
    if rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 255) {
        for pixel in pixels.to_mut().as_chunks_mut::<4>().0 {
            *pixel = egui::Color32::from_rgba_unmultiplied(pixel[0], pixel[1], pixel[2], pixel[3])
                .to_array();
        }
    }
    let picture = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, &*pixels)?;
    let scale = (PREVIEW_SIDE as f32 / width.max(height) as f32).min(1.0);
    let (w, h) = (
        ((width as f32 * scale) as u32).max(1),
        ((height as f32 * scale) as u32).max(1),
    );
    let small = image::imageops::resize(&picture, w, h, image::imageops::FilterType::Triangle);
    Some(egui::ColorImage::from_rgba_premultiplied(
        [w as usize, h as usize],
        small.as_raw(),
    ))
}

/// A picture's size, read without keeping its pixels.
pub fn inspect(bytes: &[u8]) -> Result<(u32, u32), String> {
    let picture = image::load_from_memory(bytes)
        .map_err(|error| format!("This picture could not be read: {error}"))?;
    Ok((picture.width(), picture.height()))
}

/// The picture turned by whole quarter turns clockwise, drawn on, then
/// cropped. The crop and the strokes are measured in the turned picture,
/// which is what the editor showed.
pub fn edit(
    bytes: &[u8],
    crop: PictureCrop,
    turns: u8,
    strokes: &[PictureStroke],
) -> Result<Edited, String> {
    let picture = image::load_from_memory(bytes)
        .map_err(|error| format!("This picture could not be read: {error}"))?
        .to_rgba8();
    turned_and_cropped(picture, crop, turns, strokes)
}

/// The same for a pasted picture, which has no file to read back.
pub fn edit_pasted(
    rgba: &[u8],
    width: u32,
    height: u32,
    crop: PictureCrop,
    turns: u8,
    strokes: &[PictureStroke],
) -> Result<Edited, String> {
    let picture = image::RgbaImage::from_raw(width.max(1), height.max(1), rgba.to_vec())
        .ok_or_else(|| "This picture could not be read".to_owned())?;
    turned_and_cropped(picture, crop, turns, strokes)
}

/// Turns and crops a staged picture, writes the result in `dir` beside the
/// other media, and answers with the file it wrote. The name comes from the
/// picture's own bytes, so the same crop of the same picture is written once.
pub fn write(
    source: &PictureSource,
    width: u32,
    height: u32,
    crop: PictureCrop,
    turns: u8,
    strokes: &[PictureStroke],
    dir: &Path,
) -> Result<PathBuf, String> {
    let picture = match source {
        PictureSource::File(path) => std::fs::read(path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| edit(&bytes, crop, turns, strokes)),
        PictureSource::Pasted(rgba) => edit_pasted(rgba, width, height, crop, turns, strokes),
    }?;
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let name = super::sticker_store::content_hash(&picture.bytes);
    let path = dir.join(format!("{name}.{}", picture.extension));
    std::fs::write(&path, picture.bytes).map_err(|error| error.to_string())?;
    Ok(path)
}

/// Turns the picture, draws on it, keeps the region, and writes it out.
fn turned_and_cropped(
    picture: image::RgbaImage,
    crop: PictureCrop,
    turns: u8,
    strokes: &[PictureStroke],
) -> Result<Edited, String> {
    let mut picture = match turns % 4 {
        1 => image::imageops::rotate90(&picture),
        2 => image::imageops::rotate180(&picture),
        3 => image::imageops::rotate270(&picture),
        _ => picture,
    };
    stamp_strokes(&mut picture, strokes);
    let (width, height) = picture.dimensions();
    let crop = crop.clamped(width, height);
    let kept =
        image::imageops::crop_imm(&picture, crop.x, crop.y, crop.width, crop.height).to_image();
    encode(&kept)
}

/// Stamps every stroke onto the turned picture. A stroke's width is a
/// fraction of the picture's shorter side and its points are normalised to
/// the turned picture, so the stamp radius follows the picture it lands on.
/// Consecutive points are joined with stamps at most half a radius apart,
/// so a fast drag leaves no gaps; a lone point is one stamp, a dot.
fn stamp_strokes(picture: &mut image::RgbaImage, strokes: &[PictureStroke]) {
    let (width, height) = picture.dimensions();
    let short = width.min(height) as f32;
    for stroke in strokes {
        let radius = (stroke.width * short / 2.0).max(0.5);
        let at = |point: &(f32, f32)| (point.0 * width as f32, point.1 * height as f32);
        match stroke.points.split_first() {
            None => {}
            Some((first, rest)) => {
                let mut previous = at(first);
                stamp_disc(picture, previous, radius, stroke.color);
                for point in rest {
                    let next = at(point);
                    let step = radius / 2.0;
                    let distance = (next.0 - previous.0).hypot(next.1 - previous.1);
                    let steps = (distance / step).ceil() as u32;
                    for index in 1..=steps.max(1) {
                        let fraction = index as f32 / steps.max(1) as f32;
                        stamp_disc(
                            picture,
                            (
                                previous.0 + (next.0 - previous.0) * fraction,
                                previous.1 + (next.1 - previous.1) * fraction,
                            ),
                            radius,
                            stroke.color,
                        );
                    }
                    previous = next;
                }
            }
        }
    }
}

/// Composites one soft disc of `color` onto the picture at `centre`, in
/// continuous pixel coordinates. Coverage fades over the disc's rim pixel,
/// and the blend is straight alpha over, so a stroke on a see-through part
/// of a PNG does not fringe the way a premultiplied blend would.
fn stamp_disc(picture: &mut image::RgbaImage, centre: (f32, f32), radius: f32, color: [u8; 3]) {
    let (width, height) = (picture.width() as f32, picture.height() as f32);
    let left = (centre.0 - radius - 0.5).floor().max(0.0) as u32;
    let top = (centre.1 - radius - 0.5).floor().max(0.0) as u32;
    let right = (centre.0 + radius + 0.5).ceil().min(width) as u32;
    let bottom = (centre.1 + radius + 0.5).ceil().min(height) as u32;
    for y in top..bottom {
        for x in left..right {
            let distance =
                ((x as f32 + 0.5 - centre.0).powi(2) + (y as f32 + 0.5 - centre.1).powi(2)).sqrt();
            let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
            if coverage <= 0.0 {
                continue;
            }
            let pixel = picture.get_pixel_mut(x, y);
            let destination_alpha = pixel[3] as f32 / 255.0;
            let out_alpha = coverage + destination_alpha * (1.0 - coverage);
            if out_alpha <= 0.0 {
                continue;
            }
            for channel in 0..3 {
                let source = color[channel] as f32;
                let destination = pixel[channel] as f32;
                let blended = (source * coverage
                    + destination * destination_alpha * (1.0 - coverage))
                    / out_alpha;
                pixel[channel] = blended.round().clamp(0.0, 255.0) as u8;
            }
            pixel[3] = (out_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Writes the picture as a PNG when any of it is see-through, so the crop
/// keeps its transparency, and as a JPEG otherwise.
fn encode(picture: &image::RgbaImage) -> Result<Edited, String> {
    use image::ImageEncoder;
    let (width, height) = picture.dimensions();
    let mut bytes = Vec::new();
    if picture.pixels().any(|pixel| pixel[3] < u8::MAX) {
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                picture.as_raw(),
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|error| format!("Could not write the picture: {error}"))?;
        return Ok(Edited {
            bytes,
            extension: "png",
        });
    }
    let opaque = image::DynamicImage::ImageRgba8(picture.clone()).to_rgb8();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, QUALITY)
        .write_image(
            opaque.as_raw(),
            width,
            height,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(|error| format!("Could not write the picture: {error}"))?;
    Ok(Edited {
        bytes,
        extension: "jpg",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both orientations are bounded, alpha is retained, and malformed buffers are refused.
    #[test]
    fn pasted_preview_is_bounded_and_rejects_bad_pixels() {
        for (width, height, expected) in [
            (2048, 1024, [1024, 512]),
            (1024, 2048, [512, 1024]),
            (8, 4, [8, 4]),
        ] {
            let pixels = [80, 120, 180, 100].repeat(width * height);
            let result = preview(width, height, &pixels).unwrap();
            assert_eq!(result.size, expected);
            assert_eq!(
                result.pixels[0],
                egui::Color32::from_rgba_unmultiplied(80, 120, 180, 100)
            );
            assert_eq!(&pixels[..4], &[80, 120, 180, 100]);
        }
        assert!(preview(0, 1, &[]).is_none());
        assert!(preview(2, 2, &[255; 4]).is_none());
        assert!(preview(usize::MAX, 2, &[255; 4]).is_none());
    }

    /// Hidden RGB values cannot bleed through a transparent edge during downsampling.
    #[test]
    fn pasted_preview_transparent_edges_ignore_hidden_colour() {
        let pixels = |hidden: [u8; 4]| {
            [vec![255, 0, 0, 255], hidden.to_vec()]
                .concat()
                .repeat(1024)
        };
        let blue = preview(2048, 1, &pixels([0, 0, 255, 0])).unwrap();
        let black = preview(2048, 1, &pixels([0, 0, 0, 0])).unwrap();
        assert_eq!(blue.pixels, black.pixels);
        for pixel in blue.pixels {
            let [red, green, blue, alpha] = pixel.to_array();
            assert_eq!(red, alpha);
            assert_eq!((green, blue), (0, 0));
            assert!((100..=155).contains(&alpha));
        }
    }

    /// A picture whose top-left pixel is red, so a turn can be told apart
    /// from the other direction.
    fn png(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder;
        let picture = image::RgbaImage::from_fn(width, height, |x, y| {
            if x == 0 && y == 0 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            }
        });
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&picture, width, height, image::ExtendedColorType::Rgba8)
            .expect("encodes");
        bytes
    }

    fn decoded(edited: &Edited) -> image::RgbaImage {
        image::load_from_memory(&edited.bytes)
            .expect("decodes")
            .to_rgba8()
    }

    #[test]
    fn a_picture_reports_its_size() {
        assert_eq!(inspect(&png(800, 600)).expect("reads"), (800, 600));
        assert!(inspect(b"not a picture").is_err());
    }

    #[test]
    fn a_crop_keeps_only_the_region_it_names() {
        let bytes = edit(
            &png(800, 600),
            PictureCrop {
                x: 100,
                y: 50,
                width: 200,
                height: 120,
            },
            0,
            &[],
        )
        .expect("edits");
        assert_eq!(decoded(&bytes).dimensions(), (200, 120));
    }

    #[test]
    fn a_quarter_turn_clockwise_moves_the_top_left_to_the_top_right() {
        let bytes = edit(&png(4, 2), PictureCrop::full(2, 4), 1, &[]).expect("edits");
        let picture = decoded(&bytes);
        assert_eq!(picture.dimensions(), (2, 4));
        // The red corner started top-left of a wide picture, so turning
        // clockwise carries it to the top-right of a tall one. The write is
        // lossy, so the channels are compared rather than their exact values.
        let top_right = picture.get_pixel(1, 0);
        assert!(
            top_right[0] > 200 && top_right[2] < 60,
            "red at the top right, got {top_right:?}"
        );
        let top_left = picture.get_pixel(0, 0);
        assert!(
            top_left[2] > 200 && top_left[0] < 60,
            "blue at the top left, got {top_left:?}"
        );
    }

    #[test]
    fn turning_and_cropping_measure_the_crop_after_the_turn() {
        // The same region the editor showed, in the turned picture.
        let bytes = edit(
            &png(4, 2),
            PictureCrop {
                x: 1,
                y: 0,
                width: 1,
                height: 2,
            },
            1,
            &[],
        )
        .expect("edits");
        let picture = decoded(&bytes);
        assert_eq!(picture.dimensions(), (1, 2));
        let corner = picture.get_pixel(0, 0);
        assert!(
            corner[0] > 200 && corner[2] < 60,
            "the red corner, got {corner:?}"
        );
    }

    #[test]
    fn see_through_pixels_stay_see_through() {
        use image::ImageEncoder;
        let mut source = Vec::new();
        image::codecs::png::PngEncoder::new(&mut source)
            .write_image(
                image::RgbaImage::from_fn(8, 8, |x, _| {
                    image::Rgba([10, 20, 30, if x < 4 { 0 } else { 128 }])
                })
                .as_raw(),
                8,
                8,
                image::ExtendedColorType::Rgba8,
            )
            .expect("encodes");
        let edited = edit(&source, PictureCrop::full(8, 8), 0, &[]).expect("edits");
        assert_eq!(edited.extension, "png");
        let picture = decoded(&edited);
        assert_eq!(picture.get_pixel(2, 2)[3], 0);
        assert_eq!(*picture.get_pixel(6, 2), image::Rgba([10, 20, 30, 128]));
    }

    #[test]
    fn an_opaque_picture_is_written_as_a_jpeg() {
        let edited = edit(&png(8, 8), PictureCrop::full(8, 8), 0, &[]).expect("edits");
        assert_eq!(edited.extension, "jpg");
    }

    #[test]
    fn a_pasted_picture_is_turned_and_cropped_like_a_file() {
        // The same red corner as the encoded fixture, as straight RGBA.
        let (width, height) = (4u32, 2u32);
        let mut rgba = [0u8, 0, 255, 255].repeat((width * height) as usize);
        rgba[..4].copy_from_slice(&[255, 0, 0, 255]);
        let bytes =
            edit_pasted(&rgba, width, height, PictureCrop::full(2, 4), 1, &[]).expect("edits");
        let picture = decoded(&bytes);
        assert_eq!(picture.dimensions(), (2, 4));
        let top_right = picture.get_pixel(1, 0);
        assert!(
            top_right[0] > 200 && top_right[2] < 60,
            "red at the top right, got {top_right:?}"
        );
    }

    #[test]
    fn a_pasted_picture_that_is_not_rgba_is_refused() {
        assert!(edit_pasted(&[0, 0, 0], 4, 4, PictureCrop::full(4, 4), 0, &[]).is_err());
    }

    #[test]
    fn writing_a_crop_puts_it_under_its_own_bytes() {
        let root = tempfile::tempdir().expect("makes the directory");
        let dir = root.path().to_path_buf();
        let source = dir.join("source.png");
        std::fs::write(&source, png(800, 600)).expect("writes the source");
        let crop = PictureCrop {
            x: 100,
            y: 50,
            width: 200,
            height: 120,
        };
        let written = write(
            &PictureSource::File(source.clone()),
            800,
            600,
            crop,
            0,
            &[],
            &dir,
        )
        .expect("writes the crop");
        assert_eq!(
            written.extension().and_then(|kind| kind.to_str()),
            Some("jpg")
        );
        assert_eq!(read(&written).dimensions(), (200, 120));
        // The same crop of the same picture lands on the same name, so a
        // second look at it writes nothing new.
        let again = write(&PictureSource::File(source), 800, 600, crop, 0, &[], &dir)
            .expect("writes it again");
        assert_eq!(again, written);
        // A pasted picture goes the same way, from the pixels it was given.
        let pasted = std::sync::Arc::new([0u8, 0, 255, 255].repeat(800 * 600));
        let pasted = write(&PictureSource::Pasted(pasted), 800, 600, crop, 0, &[], &dir)
            .expect("writes the pasted crop");
        assert_eq!(read(&pasted).dimensions(), (200, 120));
    }

    fn read(path: &Path) -> image::RgbaImage {
        image::open(path).expect("decodes").to_rgba8()
    }

    #[test]
    fn writing_a_crop_of_a_missing_picture_says_so() {
        let root = tempfile::tempdir().expect("makes the directory");
        let dir = root.path().to_path_buf();
        let error = write(
            &PictureSource::File(dir.join("gone.png")),
            4,
            4,
            PictureCrop::full(4, 4),
            0,
            &[],
            &dir,
        )
        .expect_err("refuses");
        assert!(!error.is_empty());
    }

    /// A solid blue picture, so what a stroke paints stands out from it.
    fn blue_png(width: u32, height: u32) -> Vec<u8> {
        use image::ImageEncoder;
        let picture = image::RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 255, 255]));
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&picture, width, height, image::ExtendedColorType::Rgba8)
            .expect("encodes");
        bytes
    }

    fn stroke(color: [u8; 3], width: f32, points: Vec<(f32, f32)>) -> PictureStroke {
        PictureStroke {
            color,
            width,
            points,
        }
    }

    #[test]
    fn a_stroke_paints_where_it_was_drawn() {
        let red = crate::model::PICTURE_STROKE_COLORS[2];
        let medium = crate::model::PICTURE_STROKE_WIDTHS[1];
        let edited = edit(
            &blue_png(20, 20),
            PictureCrop::full(20, 20),
            0,
            &[stroke(red, medium, vec![(0.1, 0.5), (0.9, 0.5)])],
        )
        .expect("edits");
        let picture = decoded(&edited);
        let centre = picture.get_pixel(10, 10);
        assert!(
            centre[0] > 150 && centre[2] < 120,
            "reddish in the middle, got {centre:?}"
        );
        let corner = picture.get_pixel(1, 1);
        assert!(
            corner[2] > 200 && corner[0] < 60,
            "still blue in the corner, got {corner:?}"
        );
    }

    #[test]
    fn a_tap_leaves_a_dot() {
        let red = crate::model::PICTURE_STROKE_COLORS[2];
        let medium = crate::model::PICTURE_STROKE_WIDTHS[1];
        // Big enough that a medium stroke is wider than a pixel.
        let edited = edit(
            &blue_png(200, 200),
            PictureCrop::full(200, 200),
            0,
            &[stroke(red, medium, vec![(0.5, 0.5)])],
        )
        .expect("edits");
        let picture = decoded(&edited);
        let centre = picture.get_pixel(100, 100);
        assert!(
            centre[0] > 150 && centre[2] < 120,
            "the dot lands there, got {centre:?}"
        );
    }

    #[test]
    fn a_fast_stroke_has_no_gaps() {
        let red = crate::model::PICTURE_STROKE_COLORS[2];
        let thin = crate::model::PICTURE_STROKE_WIDTHS[0];
        // Two ends of the picture and nothing between: the stamps between
        // them have to reach the middle.
        let edited = edit(
            &blue_png(40, 40),
            PictureCrop::full(40, 40),
            0,
            &[stroke(red, thin, vec![(0.05, 0.5), (0.95, 0.5)])],
        )
        .expect("edits");
        let picture = decoded(&edited);
        let middle = picture.get_pixel(20, 20);
        assert!(
            middle[0] > 100,
            "the middle of a fast stroke is painted, got {middle:?}"
        );
    }

    #[test]
    fn undoing_the_last_stroke_matches_having_never_drawn_it() {
        let red = crate::model::PICTURE_STROKE_COLORS[2];
        let blue = crate::model::PICTURE_STROKE_COLORS[6];
        let medium = crate::model::PICTURE_STROKE_WIDTHS[1];
        // Undo drops the last stroke, so baking what is left has to match
        // baking a list that never held it, even where the last stroke
        // painted over the first.
        let mut strokes = vec![
            stroke(red, medium, vec![(0.1, 0.5), (0.9, 0.5)]),
            stroke(blue, medium, vec![(0.1, 0.5), (0.9, 0.5)]),
        ];
        strokes.pop();
        let undone =
            edit(&blue_png(20, 20), PictureCrop::full(20, 20), 0, &strokes).expect("edits");
        let never = edit(
            &blue_png(20, 20),
            PictureCrop::full(20, 20),
            0,
            &[stroke(red, medium, vec![(0.1, 0.5), (0.9, 0.5)])],
        )
        .expect("edits");
        assert_eq!(undone.bytes, never.bytes);
    }

    #[test]
    fn a_thicker_stroke_covers_more_pixels() {
        let red = crate::model::PICTURE_STROKE_COLORS[2];
        let painted = |width: f32| {
            // Big enough that the two widths are more than the minimum
            // radius apart.
            let edited = edit(
                &blue_png(200, 200),
                PictureCrop::full(200, 200),
                0,
                &[stroke(red, width, vec![(0.1, 0.5), (0.9, 0.5)])],
            )
            .expect("edits");
            decoded(&edited)
                .pixels()
                .filter(|pixel| pixel[0] > 100)
                .count()
        };
        let thin = painted(crate::model::PICTURE_STROKE_WIDTHS[0]);
        let thick = painted(crate::model::PICTURE_STROKE_WIDTHS[2]);
        assert!(thick > thin, "thick {thick} covers more than thin {thin}");
    }

    #[test]
    fn keeping_nothing_drawn_leaves_the_source_file_alone() {
        let root = tempfile::tempdir().expect("makes the directory");
        let dir = root.path().to_path_buf();
        let source = dir.join("source.png");
        std::fs::write(&source, blue_png(20, 20)).expect("writes the source");
        let before = std::fs::read(&source).expect("reads the source");
        let written = write(
            &PictureSource::File(source.clone()),
            20,
            20,
            PictureCrop::full(20, 20),
            0,
            &[],
            &dir,
        )
        .expect("writes the picture");
        assert_eq!(std::fs::read(&source).expect("reads it again"), before);
        assert_ne!(written, source);
    }

    #[test]
    fn a_stroke_outside_the_crop_is_cut_away() {
        let red = crate::model::PICTURE_STROKE_COLORS[2];
        let thick = crate::model::PICTURE_STROKE_WIDTHS[2];
        let edited = edit(
            &blue_png(20, 20),
            PictureCrop {
                x: 10,
                y: 0,
                width: 10,
                height: 20,
            },
            0,
            &[stroke(red, thick, vec![(0.1, 0.5)])],
        )
        .expect("edits");
        let picture = decoded(&edited);
        assert_eq!(picture.dimensions(), (10, 20));
        assert!(
            picture.pixels().all(|pixel| pixel[0] < 60),
            "nothing of the stroke survives the crop"
        );
    }

    #[test]
    fn strokes_survive_a_quarter_turn() {
        let red = crate::model::PICTURE_STROKE_COLORS[2];
        let medium = crate::model::PICTURE_STROKE_WIDTHS[1];
        // A horizontal stroke across the middle, drawn after the turn the
        // editor showed: it lands across the middle of the turned picture.
        let edited = edit(
            &blue_png(20, 20),
            PictureCrop::full(20, 20),
            1,
            &[stroke(red, medium, vec![(0.1, 0.5), (0.9, 0.5)])],
        )
        .expect("edits");
        let picture = decoded(&edited);
        assert_eq!(picture.dimensions(), (20, 20));
        let centre = picture.get_pixel(10, 10);
        assert!(
            centre[0] > 150 && centre[2] < 120,
            "the turned stroke is across the middle, got {centre:?}"
        );
    }

    #[test]
    fn a_stroke_on_a_see_through_picture_stays_png_with_its_alpha() {
        use image::ImageEncoder;
        let picture = image::RgbaImage::from_fn(200, 200, |_, _| image::Rgba([10, 20, 30, 128]));
        let mut source = Vec::new();
        image::codecs::png::PngEncoder::new(&mut source)
            .write_image(&picture, 200, 200, image::ExtendedColorType::Rgba8)
            .expect("encodes");
        let red = crate::model::PICTURE_STROKE_COLORS[2];
        let thick = crate::model::PICTURE_STROKE_WIDTHS[2];
        let edited = edit(
            &source,
            PictureCrop::full(200, 200),
            0,
            &[stroke(red, thick, vec![(0.5, 0.5)])],
        )
        .expect("edits");
        assert_eq!(edited.extension, "png");
        let picture = decoded(&edited);
        assert_eq!(picture.get_pixel(1, 1)[3], 128, "untouched alpha stays");
        assert_eq!(
            picture.get_pixel(100, 100)[3],
            255,
            "the stroke paints opaque"
        );
        assert!(picture.get_pixel(100, 100)[0] > 150);
    }
}
