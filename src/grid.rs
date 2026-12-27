//! The keypad's buttons and the way between them.

use std::fmt;

const COLUMNS: u8 = 3;
const ROWS: u8 = 4;
const LABELS: [char; 12] = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '*', '0', '#'];

/// A button by its place in reading order: 1 to 9, `*`, 0, `#`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Button(u8);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    Horizontal,
    Vertical,
}

impl Button {
    pub const HASH: Button = Button(11);

    pub fn digit(d: u8) -> Option<Button> {
        match d {
            0 => Some(Button(10)),
            1..=9 => Some(Button(d - 1)),
            _ => None,
        }
    }

    /// The button whose joint the game highlights. A model's joints run 0, 1 to 9, `*`, `#` from `zero`,
    /// the joint of its "0", which differs between models.
    pub fn from_joint(joint: u32, zero: u32) -> Option<Button> {
        match joint.checked_sub(zero)? {
            d @ 0..=9 => Button::digit(d as u8),
            10 => Some(Button(9)),
            11 => Some(Button::HASH),
            _ => None,
        }
    }

    /// The neighbour in direction `dir`: +1 is right or down, -1 is left or up. Wraps at the edges.
    pub fn step(self, axis: Axis, dir: i8) -> Button {
        let (column, row) = self.place();
        let shift = |at: i8, count: u8| (at + dir).rem_euclid(count as i8);
        let (column, row) = match axis {
            Axis::Horizontal => (shift(column, COLUMNS), row),
            Axis::Vertical => (column, shift(row, ROWS)),
        };
        Button(row as u8 * COLUMNS + column as u8)
    }

    fn place(self) -> (i8, i8) {
        ((self.0 % COLUMNS) as i8, (self.0 / COLUMNS) as i8)
    }
}

impl fmt::Display for Button {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", LABELS[self.0 as usize])
    }
}

/// The next move on the way, or `None` on arrival. Never crosses an edge, as it isn't known what the game does there.
pub fn next_move(from: Button, to: Button) -> Option<(Axis, i8)> {
    let ((column, row), (to_column, to_row)) = (from.place(), to.place());
    if column != to_column {
        Some((Axis::Horizontal, (to_column - column).signum()))
    } else if row != to_row {
        Some((Axis::Vertical, (to_row - row).signum()))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joints_and_digits_lead_to_the_labelled_button() {
        let labels = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "#"];
        // A door's "0" is joint 4, a safe's is joint 8.
        for zero in [4, 8] {
            let label = |joint| Button::from_joint(joint, zero).map(|b| b.to_string());
            for (joint, expected) in (zero..).zip(labels) {
                assert_eq!(label(joint).as_deref(), Some(expected), "joint {joint}");
            }
            for joint in [0, zero - 1, zero + 12, u32::MAX] {
                assert_eq!(label(joint), None, "joint {joint}, zero {zero}");
            }
        }

        for d in 0..=9 {
            assert_eq!(Button::digit(d).unwrap().to_string(), d.to_string());
        }
        assert_eq!(Button::digit(10), None);
        assert_eq!(Button::HASH.to_string(), "#");
    }

    #[test]
    fn steps_wrap_at_the_edges() {
        let from = |d, axis, dir| Button::digit(d).unwrap().step(axis, dir).to_string();
        assert_eq!(from(5, Axis::Horizontal, 1), "6");
        assert_eq!(from(5, Axis::Vertical, 1), "8");
        assert_eq!(from(3, Axis::Horizontal, 1), "1");
        assert_eq!(from(4, Axis::Horizontal, -1), "6");
        assert_eq!(from(0, Axis::Vertical, 1), "2");
        assert_eq!(from(1, Axis::Vertical, -1), "*");
    }

    #[test]
    fn every_route_arrives_without_crossing_an_edge() {
        for (from, to) in (0..144).map(|i| (Button(i / 12), Button(i % 12))) {
            let mut at = from;
            let mut steps = 0;
            while let Some((axis, dir)) = next_move(at, to) {
                let (column, row) = at.place();
                at = at.step(axis, dir);
                let expected = match axis {
                    Axis::Horizontal => (column + dir, row),
                    Axis::Vertical => (column, row + dir),
                };
                assert_eq!(at.place(), expected, "{from} to {to} crossed an edge");
                steps += 1;
                assert!(steps <= 5, "{from} to {to} takes too long");
            }
            assert_eq!(at, to);
        }
    }
}
