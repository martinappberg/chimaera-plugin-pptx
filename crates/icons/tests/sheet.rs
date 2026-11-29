//! The contact sheet decodes, has the grid's size, shows icons where they
//! belong, numbers each cell, and draws a placeholder for a broken SVG.

use deck_icons::sheet::{CELL, THUMB};
use deck_icons::{contact_sheet, Cell};

const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#000"/></svg>"##;

fn decode(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png_bytes.to_vec()));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb);
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

fn px(img: &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 3] {
    let k = ((y * img.0 + x) * 3) as usize;
    [img.2[k], img.2[k + 1], img.2[k + 2]]
}

fn cells(n: u32, svg: &str) -> Vec<Cell> {
    (1..=n)
        .map(|number| Cell {
            number,
            svg: svg.to_string(),
        })
        .collect()
}

#[test]
fn a_grid_of_numbered_icons() {
    let mut list = cells(7, SQUARE);
    list[1].svg = "<svg this is not".into();
    let img = decode(&contact_sheet(&list).unwrap());
    assert_eq!((img.0, img.1), (6 * CELL, 2 * CELL));

    let off = (CELL - THUMB) / 2;
    let centre = CELL / 2;
    // the black square fills its thumbnail: dark in the middle of cell 1 and cell 7 (second row)
    assert_eq!(px(&img, centre, centre), [0, 0, 0]);
    assert_eq!(px(&img, off + 2, off + 2), [0, 0, 0]);
    assert_eq!(px(&img, centre, CELL + centre), [0, 0, 0]);
    // outside the thumbnail the sheet is white
    assert_eq!(px(&img, off - 3, centre), [255, 255, 255]);
    // the broken SVG is a light grey box with a cross, not a failure
    let box_px = px(&img, CELL + off + 20, off + 40);
    assert!(box_px[0] > 200 && box_px[0] < 250, "{box_px:?}");
    let cross = px(&img, CELL + off + 48, off + 48);
    assert!(cross[0] < 200 && cross[0] > 100, "{cross:?}");
    // cells 8 to 12 are empty: white in the middle
    assert_eq!(px(&img, 3 * CELL + centre, CELL + centre), [255, 255, 255]);

    // each cell's number is drawn in dark grey in its top-left corner
    let dark_in = |x0: u32, y0: u32, w: u32, h: u32| {
        (y0..y0 + h)
            .flat_map(|y| (x0..x0 + w).map(move |x| (x, y)))
            .filter(|&(x, y)| px(&img, x, y) == [68, 68, 68])
            .count()
    };
    for k in 0..7u32 {
        let (x0, y0) = ((k % 6) * CELL, (k / 6) * CELL);
        assert!(dark_in(x0 + 2, y0 + 2, 30, 13) > 8, "cell {}", k + 1);
    }
    // "1" and "7" differ in shape: the digit pixels are not a fixed blob
    assert_ne!(dark_in(2, 2, 30, 13), dark_in(2, CELL + 2, 30, 13));
}

#[test]
fn two_digit_numbers_and_size_limits() {
    let mut list = cells(3, SQUARE);
    list[2].number = 24;
    let img = decode(&contact_sheet(&list).unwrap());
    assert_eq!((img.0, img.1), (3 * CELL, CELL));
    // the second digit of 24 sits right of the first
    let second = (2 * CELL + 13..2 * CELL + 20)
        .flat_map(|x| (5..15).map(move |y| (x, y)))
        .filter(|&(x, y)| px(&img, x, y) == [68, 68, 68])
        .count();
    assert!(second > 4);

    assert!(contact_sheet(&[]).unwrap_err().contains("at least one"));
    assert!(contact_sheet(&cells(25, SQUARE))
        .unwrap_err()
        .contains("at most 24"));
    let full = decode(&contact_sheet(&cells(24, SQUARE)).unwrap());
    assert_eq!((full.0, full.1), (6 * CELL, 4 * CELL));
}

#[test]
fn a_thumbnail_whose_size_does_not_fit_its_pixels_is_a_placeholder() {
    use deck_icons::sheet::compose;
    use deck_svgshape::raster::Pixels;
    // w × h × 4 is 2^32: in 32-bit arithmetic it wraps to 0 and would match
    // the empty buffer.
    let wraps = Pixels {
        w: 1 << 16,
        h: 1 << 14,
        rgba: Vec::new(),
    };
    let short = Pixels {
        w: 96,
        h: 96,
        rgba: vec![0; 16],
    };
    let (w, h, rgb) = compose(&[(1, Some(wraps)), (2, Some(short))]).unwrap();
    assert_eq!((w, h), (2 * CELL, CELL));
    let off = (CELL - THUMB) / 2;
    for cell in 0..2 {
        let k = (((off + 20) * w + cell * CELL + off + 40) * 3) as usize;
        let grey = rgb[k];
        assert!(grey > 200 && grey < 250, "cell {cell}: {grey}");
    }
}
