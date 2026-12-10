//! A question's points (plan, Phase 7c): what an agent asks the user to decide, each with
//! the options to pick from, and the user's picks. The user's picks are checked against
//! the points and written out as the words of the answer, so that whoever reads the
//! answer as text, an agent first of all, reads what was picked and what was said on it.

use serde::{Deserialize, Serialize};

/// The most points a question carries, and the most options a point.
pub const MAX_POINTS: usize = 12;
pub const MAX_OPTIONS: usize = 8;
/// The longest a point's question or one of its options is, in characters, and the
/// longest the reason for an option or the user's note on a point.
const MAX_LINE: usize = 600;
pub const MAX_NOTE: usize = 2000;

/// One thing an agent asks the user to decide.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Point {
    /// What is asked.
    pub ask: String,
    pub options: Vec<Choice>,
    /// The options the agent would pick, by their place in `options`, from 0.
    #[serde(default)]
    pub recommended: Vec<u32>,
    /// The user may pick any number of the options. Otherwise one.
    #[serde(default)]
    pub many: bool,
}

/// An option of a point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Choice {
    pub text: String,
    /// What speaks for it, or what follows from it.
    #[serde(default)]
    pub why: Option<String>,
}

/// What the user decided on one point: the options picked, by their place from 0, and
/// what the user says on it. A note without a pick says "none of these".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Pick {
    /// The point, by its place in the question, from 0.
    pub point: u32,
    #[serde(default)]
    pub options: Vec<u32>,
    #[serde(default)]
    pub note: String,
}

/// The letter an option goes by: a, b, c.
pub fn letter(option: usize) -> char {
    char::from(b'a' + (option % 26) as u8)
}

/// Tells why a question's points cannot be taken, when they cannot.
pub fn check(points: &[Point]) -> Result<(), String> {
    if points.len() > MAX_POINTS {
        return Err(format!("a question has at most {MAX_POINTS} points"));
    }
    for (at, point) in points.iter().enumerate() {
        let number = at + 1;
        let lines = point.options.iter().map(|option| &option.text);
        // One line each: the answer and the briefs are written a line a point and option.
        let fits = |line: &&String| {
            let line = line.trim();
            !line.is_empty() && !line.contains('\n') && line.chars().count() <= MAX_LINE
        };
        if !std::iter::once(&point.ask)
            .chain(lines)
            .all(|line| fits(&line))
        {
            return Err(format!(
                "point {number}: what is asked and every option need words, on one line \
                 of at most {MAX_LINE} characters each"
            ));
        }
        if !(2..=MAX_OPTIONS).contains(&point.options.len()) {
            return Err(format!(
                "point {number}: a point has 2 to {MAX_OPTIONS} options"
            ));
        }
        let reasons = point
            .options
            .iter()
            .filter_map(|option| option.why.as_ref());
        if reasons
            .into_iter()
            .any(|why| why.chars().count() > MAX_NOTE)
        {
            return Err(format!(
                "point {number}: a reason has at most {MAX_NOTE} characters"
            ));
        }
        if let Some(why) = wrong(&point.recommended, point) {
            return Err(format!("point {number}: the recommended options {why}"));
        }
    }
    Ok(())
}

/// Why these options of a point cannot be picked or recommended together.
fn wrong(options: &[u32], point: &Point) -> Option<&'static str> {
    let mut seen = Vec::new();
    for option in options {
        if *option as usize >= point.options.len() {
            return Some("name one the point does not have");
        }
        if seen.contains(option) {
            return Some("name one twice");
        }
        seen.push(*option);
    }
    (options.len() > 1 && !point.many).then_some("are more than the one this point takes")
}

/// A question's words with its points under them, for whoever reads it as text.
pub fn with_points(body: &str, points: &[Point]) -> String {
    let body = body.trim_end();
    if points.is_empty() {
        return body.to_owned();
    }
    format!("{body}\n{}", question_text(points))
}

/// The points as words: each with its options by their letters, the recommended ones
/// marked.
pub fn question_text(points: &[Point]) -> String {
    let mut text = String::new();
    for (at, point) in points.iter().enumerate() {
        let any = if point.many { " (any number)" } else { "" };
        text.push_str(&format!("{}. {}{any}\n", at + 1, point.ask.trim()));
        for (option, choice) in point.options.iter().enumerate() {
            let mark = if point.recommended.contains(&(option as u32)) {
                " (recommended)"
            } else {
                ""
            };
            text.push_str(&format!(
                "   {}) {}{mark}\n",
                letter(option),
                choice.text.trim()
            ));
            if let Some(why) = choice.why.as_deref().map(str::trim)
                && !why.is_empty()
            {
                text.push_str(&format!("      {why}\n"));
            }
        }
    }
    text.trim_end().to_owned()
}

/// The user's picks as the words of the answer, a point each with what was picked and
/// what was said on it; a point with neither is left out. An error tells why the picks
/// do not fit the points.
pub fn answer_text(points: &[Point], picks: &[Pick]) -> Result<String, String> {
    let mut lines = Vec::new();
    for (at, point) in points.iter().enumerate() {
        let mut mine = picks.iter().filter(|pick| pick.point as usize == at);
        let Some(pick) = mine.next() else { continue };
        let number = at + 1;
        if mine.next().is_some() {
            return Err(format!("point {number} is answered twice"));
        }
        if let Some(why) = wrong(&pick.options, point) {
            return Err(format!("point {number}: the picked options {why}"));
        }
        let note = pick.note.trim();
        if note.chars().count() > MAX_NOTE {
            return Err(format!(
                "point {number}: a note has at most {MAX_NOTE} characters"
            ));
        }
        if pick.options.is_empty() && note.is_empty() {
            continue;
        }
        lines.push(format!("{number}. {}", point.ask.trim()));
        let mut picked = pick.options.clone();
        picked.sort_unstable();
        for option in picked {
            let text = point.options[option as usize].text.trim();
            lines.push(format!("   {}) {text}", letter(option as usize)));
        }
        if pick.options.is_empty() {
            lines.push("   None of the options.".to_owned());
        }
        if !note.is_empty() {
            lines.push(format!("   Note: {note}"));
        }
    }
    if let Some(pick) = picks
        .iter()
        .find(|pick| pick.point as usize >= points.len())
    {
        return Err(format!(
            "the question has no point {}",
            u64::from(pick.point) + 1
        ));
    }
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points() -> Vec<Point> {
        let choice = |text: &str, why: Option<&str>| Choice {
            text: text.into(),
            why: why.map(Into::into),
        };
        vec![
            Point {
                ask: "Where the chosen config is stored".into(),
                options: vec![
                    choice("By its id", Some("An id survives a rename.")),
                    choice("By its name", None),
                ],
                recommended: vec![0],
                many: false,
            },
            Point {
                ask: "Which lists show it".into(),
                options: vec![
                    choice("Trips", None),
                    choice("Stops", None),
                    choice("Vehicles", None),
                ],
                recommended: vec![0, 2],
                many: true,
            },
        ]
    }

    #[test]
    fn a_question_reads_as_its_points_and_lettered_options() {
        assert_eq!(
            question_text(&points()),
            "1. Where the chosen config is stored\n   \
             a) By its id (recommended)\n      An id survives a rename.\n   \
             b) By its name\n\
             2. Which lists show it (any number)\n   \
             a) Trips (recommended)\n   b) Stops\n   c) Vehicles (recommended)"
        );
    }

    #[test]
    fn an_answer_reads_as_what_was_picked_and_said() {
        let pick = |point, options: &[u32], note: &str| Pick {
            point,
            options: options.to_vec(),
            note: note.into(),
        };
        let picks = [pick(1, &[2, 0], ""), pick(0, &[], "Neither: by its uuid.")];
        assert_eq!(
            answer_text(&points(), &picks).unwrap(),
            "1. Where the chosen config is stored\n   None of the options.\n   \
             Note: Neither: by its uuid.\n\
             2. Which lists show it\n   a) Trips\n   c) Vehicles"
        );
        // A point left alone is left out.
        let one = [
            pick(0, &[1], "Only if a rename is tested."),
            pick(1, &[], " "),
        ];
        assert_eq!(
            answer_text(&points(), &one).unwrap(),
            "1. Where the chosen config is stored\n   b) By its name\n   \
             Note: Only if a rename is tested."
        );
        for (picks, why) in [
            (
                vec![pick(0, &[0, 1], "")],
                "point 1: the picked options are more than",
            ),
            (
                vec![pick(1, &[3], "")],
                "point 2: the picked options name one the point",
            ),
            (
                vec![pick(1, &[1, 1], "")],
                "point 2: the picked options name one twice",
            ),
            (
                vec![pick(0, &[0], ""), pick(0, &[1], "")],
                "point 1 is answered twice",
            ),
            (vec![pick(2, &[0], "")], "the question has no point 3"),
        ] {
            let refused = answer_text(&points(), &picks).unwrap_err();
            assert!(refused.starts_with(why), "{refused}");
        }
    }

    #[test]
    fn points_that_cannot_be_answered_are_refused() {
        assert_eq!(check(&points()), Ok(()));
        let mut one_option = points();
        one_option[0].options.truncate(1);
        let mut two_recommended = points();
        two_recommended[0].recommended = vec![0, 1];
        let mut no_words = points();
        no_words[1].options[1].text = "  ".into();
        let mut two_lines = points();
        two_lines[1].ask = "Which lists\n3. show it".into();
        for (points, why) in [
            (
                two_lines,
                "point 2: what is asked and every option need words",
            ),
            (one_option, "point 1: a point has 2 to 8 options"),
            (
                two_recommended,
                "point 1: the recommended options are more than",
            ),
            (
                no_words,
                "point 2: what is asked and every option need words",
            ),
            (
                vec![points()[0].clone(); 13],
                "a question has at most 12 points",
            ),
        ] {
            let refused = check(&points).unwrap_err();
            assert!(refused.starts_with(why), "{refused}");
        }
    }
}
