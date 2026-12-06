//! A pairing link as a QR code, for a phone's camera: the one place that
//! turns a text into the code's squares, for the command line (drawn in
//! the terminal, [`terminal`]) and for the windows (the squares as rows,
//! [`squares`], which a page draws itself).
//!
//! Error correction level M (a code still reads with about 15% of it
//! smudged or glared over); the smallest size the text fits in. The
//! squares carry no border: whoever draws them puts [`QUIET`] light
//! squares around them, which a scanner needs to find the code.

use qrcode::{Color, EcLevel, QrCode};

/// The light border a scanner needs around the code, in squares.
pub const QUIET: usize = 4;

/// Said when a text does not fit into a QR code.
pub const TOO_LONG: &str = "That is too long to be shown as a QR code.";

/// The squares of the code for `text`, row by row from the top, each row
/// from the left; `true` is dark. As many rows as columns (21, 25, … 177),
/// without the border.
pub fn squares(text: &str) -> Result<Vec<Vec<bool>>, String> {
    let code =
        QrCode::with_error_correction_level(text.as_bytes(), EcLevel::M).map_err(|_| TOO_LONG.to_string())?;
    let width = code.width();
    let colors = code.to_colors();
    Ok(colors.chunks(width).map(|row| row.iter().map(|color| *color == Color::Dark).collect()).collect())
}

/// How wide the code for `text` is in a terminal, in columns (the border
/// included); also how many squares it has from top to bottom.
pub fn terminal_width(squares: &[Vec<bool>]) -> usize {
    squares.len() + 2 * QUIET
}

// Both colours are set for every character, never left to the terminal:
// black (256-colour 16, #000000) and white (231, #ffffff), so that the code
// reads the same on a dark and on a light terminal.
const DARK: u8 = 16;
const LIGHT: u8 = 231;
/// The upper half of a character cell: its colour is the upper square, the
/// background the lower one.
const UPPER_HALF: char = '\u{2580}';
const RESET: &str = "\x1b[0m";

/// The code drawn for a terminal: two squares from top to bottom in each
/// character (the upper half block), one square per column, with the
/// border all round. Every line sets both colours itself and ends by
/// putting them back; no line ends with a line break.
pub fn terminal(squares: &[Vec<bool>]) -> Vec<String> {
    let size = squares.len();
    let full = size + 2 * QUIET;
    // A square of the code with its border; outside it is light.
    let dark = |row: usize, column: usize| -> bool {
        let (Some(row), Some(column)) = (row.checked_sub(QUIET), column.checked_sub(QUIET)) else {
            return false;
        };
        squares.get(row).and_then(|line| line.get(column)).copied().unwrap_or(false)
    };
    let colour = |dark: bool| if dark { DARK } else { LIGHT };
    // (An odd number of rows: the lower half of the last line is light too.)
    (0..full.div_ceil(2))
        .map(|line| {
            let mut out = String::new();
            let mut now: Option<(u8, u8)> = None;
            for column in 0..full {
                let upper = colour(dark(2 * line, column));
                let lower = colour(dark(2 * line + 1, column));
                if now != Some((upper, lower)) {
                    out.push_str(&format!("\x1b[38;5;{upper};48;5;{lower}m"));
                    now = Some((upper, lower));
                }
                out.push(UPPER_HALF);
            }
            out.push_str(RESET);
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{pairing_code, Invite, PrivateKey};

    /// The code as a picture a camera might take: `scale` pixels a square,
    /// the border around it, black on white. Read back by `rqrr`, a decoder
    /// that has nothing to do with the encoder: it finds the code in the
    /// picture by its corner marks, as a phone does.
    fn read_back(squares: &[Vec<bool>], scale: usize) -> String {
        let full = squares.len() + 2 * QUIET;
        let pixels = full * scale;
        let mut image = rqrr::PreparedImage::prepare_from_greyscale(pixels, pixels, |x, y| {
            let (row, column) = (y / scale, x / scale);
            let dark = row >= QUIET
                && column >= QUIET
                && squares
                    .get(row - QUIET)
                    .and_then(|line| line.get(column - QUIET))
                    .copied()
                    .unwrap_or(false);
            if dark {
                0
            } else {
                255
            }
        });
        let grids = image.detect_grids();
        assert_eq!(grids.len(), 1, "one code is found in the picture");
        let (meta, text) = grids[0].decode().expect("the code reads");
        assert_eq!(meta.ecc_level, 0, "level M (rqrr counts M as 0)");
        text
    }

    /// The longest pairing link there is in practice: the longest name a
    /// computer can have on a network (253 characters), the largest port,
    /// a path, and a real key and code.
    fn longest_link() -> String {
        let label = "a".repeat(63);
        let host = format!("{label}.{label}.{label}.{}", "b".repeat(61));
        assert_eq!(host.len(), 253);
        let invite = Invite {
            address: format!("wss://{host}:65535/octet-connect"),
            hub_key: PrivateKey::new().public(),
            code: pairing_code(),
        };
        let link = invite.link();
        assert!(Invite::parse(&link).is_ok(), "a link Octet takes");
        link
    }

    #[test]
    fn a_text_comes_back_from_its_code() {
        let text = "octet://join/hello";
        let squares = squares(text).unwrap();
        // 18 characters need the second size, 25 squares a side (the
        // smallest, 21, holds 14 at level M).
        assert_eq!(squares.len(), 25);
        assert_eq!(super::squares("octet").unwrap().len(), 21);
        assert!(squares.iter().all(|row| row.len() == 25));
        assert_eq!(read_back(&squares, 4), text);
        // The same text gives the same code.
        assert_eq!(super::squares(text).unwrap(), squares);
    }

    #[test]
    fn a_pairing_link_fits_and_reads_back_even_the_longest() {
        // As `octet connect setup` gives it through Tailscale.
        let invite = Invite {
            address: "wss://desktop-4f2k9q1.tail1a2b3c.ts.net".into(),
            hub_key: PrivateKey::new().public(),
            code: pairing_code(),
        };
        let usual = invite.link();
        let squares = squares(&usual).unwrap();
        assert_eq!(read_back(&squares, 3), usual);
        // Small enough for a terminal of 80 columns.
        assert!(
            terminal_width(&squares) <= 80,
            "{} columns for {} characters",
            terminal_width(&squares),
            usual.len()
        );

        let longest = longest_link();
        let squares = super::squares(&longest).unwrap();
        assert_eq!(read_back(&squares, 3), longest);
        assert!(squares.len() <= 177);

        // Far past what any link is: said, not drawn.
        assert_eq!(super::squares(&"x".repeat(3000)).unwrap_err(), TOO_LONG);
    }

    /// The colours of each character, as a terminal takes them: (upper,
    /// lower) per column; the escape sequences must set both every time.
    fn cells(line: &str) -> Vec<(u8, u8)> {
        let mut out = Vec::new();
        let mut now = None;
        let mut rest = line;
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix("\x1b[") {
                let end = after.find('m').expect("a sequence ends with m");
                let codes: Vec<&str> = after[..end].split(';').collect();
                match codes.as_slice() {
                    ["0"] => now = None,
                    ["38", "5", upper, "48", "5", lower] => {
                        now = Some((upper.parse().unwrap(), lower.parse().unwrap()))
                    }
                    other => panic!("only both colours at once, or the reset: {other:?}"),
                }
                rest = &after[end + 1..];
                continue;
            }
            let character = rest.chars().next().unwrap();
            assert_eq!(character, UPPER_HALF);
            out.push(now.expect("both colours are set before every character"));
            rest = &rest[character.len_utf8()..];
        }
        out
    }

    #[test]
    fn the_terminal_drawing_has_its_border_both_colours_and_reads_back() {
        let text = "octet://join/a-terminal";
        let squares = squares(text).unwrap();
        let size = squares.len();
        let lines = terminal(&squares);
        let full = size + 2 * QUIET;
        assert_eq!(lines.len(), full.div_ceil(2), "two squares from top to bottom in each line");
        let mut seen = vec![vec![false; full]; 2 * lines.len()];
        for (at, line) in lines.iter().enumerate() {
            assert!(line.starts_with("\x1b[38;5;"), "{line:?}");
            assert!(line.ends_with(RESET), "the terminal's own colours come back after each line");
            assert!(!line.contains('\n'));
            let cells = cells(line);
            assert_eq!(cells.len(), full, "one square per column");
            for (column, (upper, lower)) in cells.into_iter().enumerate() {
                for (half, colour) in [(0, upper), (1, lower)] {
                    assert!(colour == DARK || colour == LIGHT, "black or white only: {colour}");
                    seen[2 * at + half][column] = colour == DARK;
                }
            }
        }
        // The border: light all round, at least four squares wide.
        for (row, line) in seen.iter().enumerate() {
            for (column, dark) in line.iter().enumerate() {
                let inside = (QUIET..QUIET + size).contains(&row) && (QUIET..QUIET + size).contains(&column);
                if !inside {
                    assert!(!dark, "the border is light at {row},{column}");
                } else {
                    assert_eq!(*dark, squares[row - QUIET][column - QUIET], "at {row},{column}");
                }
            }
        }
        // And what was drawn reads back.
        let drawn: Vec<Vec<bool>> =
            seen[QUIET..QUIET + size].iter().map(|line| line[QUIET..QUIET + size].to_vec()).collect();
        assert_eq!(read_back(&drawn, 4), text);
    }
}
