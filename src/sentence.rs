//! How far the sentence that starts on a line goes on: the lines a theorem, a definition or a sentence of the text takes up.
use crate::smart::{names_statement, opens_with_label};
use crate::whole::{Piece, first_word_width, is_prose, median, stacked, union};

/// Everything side by side on a page within one column: a line of text, or a part of an equation.
struct Row {
    text: String,
    rect: [f32; 4],
    size: f32,
    /// How wide its first word is.
    opening: f32,
}

impl Row {
    fn of(mut level: Vec<&Piece>) -> Option<Self> {
        level.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        let rect = level.iter().map(|p| p.rect).reduce(union)?;
        let longest = level.iter().max_by_key(|p| p.text.chars().count())?;
        let text = level.iter().map(|p| p.text.trim()).collect::<Vec<_>>().join(" ");
        Some(Self { text, rect, size: longest.size, opening: first_word_width(level.first()?) })
    }

    fn is_prose(&self) -> bool {
        is_prose(&self.text)
    }

    fn starts_with_number(&self) -> bool {
        self.text.starts_with(|c: char| c.is_ascii_digit())
    }
}

/// The left and right of the column of text `first` is in.
fn column(pieces: &[Piece], first: &Piece) -> (f32, f32) {
    let text = || pieces.iter().filter(|p| is_prose(&p.text) && stacked(&p.rect, &first.rect));
    let edge = |side: usize| median(text().map(|p| p.rect[side]).collect()).unwrap_or(first.rect[side]);
    (edge(0).min(first.rect[0]), edge(2).max(first.rect[2]))
}

/// The row of `first` and those under it in its column, from the top down.
fn rows_from(pieces: &[Piece], first: &Piece, (left, right): (f32, f32)) -> Vec<Row> {
    let middle = |p: &Piece, side: usize| (p.rect[side] + p.rect[side + 2]) / 2.0;
    let within = |p: &&Piece| (left..=right).contains(&middle(p, 0)) && !p.text.trim().is_empty();
    let level = |p: &Piece, with: &Piece| (with.rect[1]..=with.rect[3]).contains(&middle(p, 1));
    let (mut beside, mut rest): (Vec<&Piece>, Vec<&Piece>) = pieces.iter().filter(within).partition(|p| level(p, first));
    // What is further along than the parts of one line are, such as the page number beside a header, is not in it.
    beside.retain(|p| p.rect[0] >= first.rect[0]);
    beside.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
    let mut end = first.rect[2];
    beside.retain(|p| {
        let near = p.rect[0] - end <= 3.0 * first.size;
        end = if near { end.max(p.rect[2]) } else { end };
        near
    });
    rest.retain(|p| middle(p, 1) > first.rect[3]);
    rest.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    let mut rows = vec![beside];
    while let Some(top) = rest.first().copied() {
        let (row, others) = rest.into_iter().partition(|p| *p == top || level(p, top) || level(top, p));
        rows.push(row);
        rest = others;
    }
    rows.into_iter().filter_map(Row::of).collect()
}

/// The box of the lines from `first` to the one where its sentence ends: past the label of a theorem, and through the
/// equations in it. Just `first` when it reads like a heading or the entry of a list, and as far as the text goes on
/// closely when no end is found.
pub fn sentence_block(pieces: &[Piece], first: &Piece) -> [f32; 4] {
    /// The most a sentence takes up, in times the size of its type. More is a list or a table.
    const TALLEST: f32 = 20.0;
    if is_listed(&first.text) || !(is_prose(&first.text) || opens_with_label(&first.text) || label_rest(&first.text).is_some()) {
        return first.rect;
    }
    let column = column(pieces, first);
    let rows = rows_from(pieces, first, column);
    let Some(start) = rows.first() else { return first.rect };
    let (mut all, mut text) = (union(first.rect, start.rect), start.text.clone());
    // The widest space that can be between two lines of text, then little more than they have.
    let mut room = 0.5 * first.size;
    for (i, pair) in rows.windows(2).enumerate() {
        let [last, next] = pair else { break };
        // The limits under an equation, such as "n→∞", are no words that go on with the sentence.
        if ends_sentence(&text, next.is_prose().then_some(&next.text)) {
            return with_equation(all, rows.get(i..).unwrap_or(&[]));
        }
        if !goes_on(start, last, next, room, column.1) {
            return all;
        }
        if last.is_prose() && next.is_prose() {
            room = room.min((next.rect[1] - last.rect[3]).max(0.0) + 0.25 * first.size);
        }
        all = union(all, next.rect);
        if all[3] - all[1] > TALLEST * first.size {
            return first.rect;
        }
        text = format!("{text} {}", next.text);
    }
    all
}

/// Whether a line reads like the entry of a contents list or the header of a page: dots that lead to a page number, or a number,
/// a title and a page number, as in "2.4 Points of Finite Order 51". Three dots are also in "X1, . . . , Xn".
fn is_listed(text: &str) -> bool {
    let close: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let before_page = close.trim_end_matches(|c: char| c.is_ascii_digit());
    let short = before_page.len() < close.len() && before_page.strip_suffix("...").is_some_and(|title| !title.ends_with(','));
    if short || close.contains(".....") {
        return true;
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let [number, title @ .., last, page] = &words[..] else { return false };
    let titled = last.chars().filter(|c| c.is_alphabetic()).count() >= 2 && !title.iter().chain([last]).any(|w| w.ends_with(['.', ',', ';', ':']));
    titled && number.starts_with(|c: char| c.is_ascii_digit()) && page.chars().all(|c| c.is_ascii_digit())
}

/// What follows the label a line starts with, such as "Theorem 1.2" or "2.16 Lemma.", if it starts with one.
fn label_rest(text: &str) -> Option<&str> {
    let text = text.trim();
    let (one, rest) = text.split_once(char::is_whitespace)?;
    let other = rest.split_whitespace().next()?;
    names_statement(&format!("{one} {other}")).then(|| rest.trim_start().strip_prefix(other).unwrap_or_default().trim())
}

/// Whether a line is only the label of a theorem, with its name if it has one, as in "Theorem 4.1 (Master theorem)".
fn is_label(text: &str) -> bool {
    label_rest(text).is_some_and(|rest| rest.is_empty() || rest.starts_with('(') && rest.trim_end_matches('.').ends_with(')'))
}

/// Whether the sentence in `last`, which has not ended, is carried on by the row under it. `right` is the edge of the column.
fn goes_on(start: &Row, last: &Row, next: &Row, room: f32, right: f32) -> bool {
    let space = next.rect[1] - last.rect[3];
    if next.size > 1.15 * start.size || (next.is_prose() && next.size < 0.85 * start.size) {
        return false;
    }
    if !last.is_prose() || !next.is_prose() {
        // An equation has more space around it. Text with a number after it is what comes next.
        return space <= 2.0 * start.size && !(next.is_prose() && next.starts_with_number());
    }
    // After an equation that has no text in the document, as in a scanned one.
    if next.text.starts_with(char::is_lowercase) {
        return space <= 2.0 * start.size;
    }
    // A line wraps when the next word does not fit on it. The label of a theorem can be on a line of its own.
    let wraps = last.rect[2] + next.opening >= right - start.size || is_label(&last.text);
    // The entries of a contents list.
    let listed = start.starts_with_number() && next.starts_with_number() && (start.rect[0] - next.rect[0]).abs() <= 3.0;
    space <= room && wraps && !listed
}

/// `all` with the rest of the equation its last row is in, as the lower half of a fraction is a row of its own.
fn with_equation(mut all: [f32; 4], rows: &[Row]) -> [f32; 4] {
    for pair in rows.windows(2) {
        let [last, next] = pair else { break };
        if last.is_prose() || next.is_prose() || next.rect[1] - all[3] > 0.3 * last.size {
            break;
        }
        all = union(all, next.rect);
    }
    all
}

/// Whether the first sentence of `text` ends in it, after the label of a theorem and its name, as in "Theorem 1 (Gauss).".
/// `next` is the text that follows.
fn ends_sentence(text: &str, next: Option<&str>) -> bool {
    /// A bracket not closed in this many words is not one around a name.
    const NAME_WORDS: usize = 12;
    let words: Vec<&str> = text.split_whitespace().collect();
    let (mut begun, mut depth) = (false, 0_i32);
    for (i, word) in words.iter().enumerate() {
        let worded = word.chars().take_while(|c| c.is_alphabetic()).count() >= 2 && word.starts_with(char::is_lowercase);
        begun |= worded && (depth <= 0 || i > NAME_WORDS);
        // An interval can open with one kind and close with the other.
        depth += word.chars().map(|c| i32::from("([".contains(c)) - i32::from(")]".contains(c))).sum::<i32>();
        let before = i.checked_sub(1).and_then(|before| words.get(before)).copied();
        let after = words.get(i + 1).copied().or_else(|| next?.split_whitespace().next());
        if begun && is_last_word(word, before, after) {
            return true;
        }
    }
    false
}

/// Whether `word` ends a sentence, and not in the point of an abbreviation or an initial.
fn is_last_word(word: &str, before: Option<&str>, after: Option<&str>) -> bool {
    const SHORT: [&str; 23] = [
        "al", "app", "cf", "ch", "chap", "cor", "def", "dr", "eq", "eqs", "ex", "fig", "figs", "lem", "mr", "mrs", "prop", "ref", "resp", "sec",
        "st", "thm", "vs",
    ];
    // These are short for something only before a number: "p" is also a prime.
    const BEFORE_NUMBER: [&str; 3] = ["no", "p", "pp"];
    let word = word.trim_end_matches([')', ']', '"', '”', '’', '\'']);
    if let Some(asked) = word.strip_suffix('?') {
        return !asked.is_empty();
    }
    let Some(stem) = word.strip_suffix('.').map(|stem| stem.trim_start_matches(['(', '[', '“', '"'])) else { return false };
    let dotted = stem.ends_with('.') || (stem.contains('.') && stem.chars().all(|c| c.is_alphabetic() || c == '.'));
    // One letter can be the next part of a list, as in "b)", or the limit of a sum.
    let carried = after.is_some_and(|after| after.chars().take_while(|c| c.is_lowercase()).count() >= 2);
    let short = stem.to_lowercase();
    let numbered = BEFORE_NUMBER.contains(&short.as_str()) && after.is_some_and(|after| after.starts_with(|c: char| c.is_ascii_digit()));
    let is_initial = |word: &str| word.strip_suffix('.').is_some_and(|w| w.chars().count() == 1 && w.chars().all(char::is_uppercase));
    let initial = is_initial(word) && [before, after].into_iter().flatten().any(is_initial);
    !(stem.is_empty() || dotted || carried || initial || numbered || SHORT.contains(&short.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: [f32; 2], y: f32) -> Piece {
        Piece { text: text.to_owned(), rect: [x[0], y, x[1], y + 10.0], size: 10.0, raised: false, unnumbered: None }
    }

    /// How many of `pieces`, which are in reading order, the block that starts at the first takes in. The others are clear of it.
    fn taken(pieces: &[Piece]) -> usize {
        let all = sentence_block(pieces, &pieces[0]);
        let inside = pieces.iter().take_while(|p| union(all, p.rect) == all).count();
        assert!(pieces[inside..].iter().all(|p| p.rect[1] >= all[3] || !stacked(&p.rect, &all)), "{all:?}");
        inside
    }

    #[test]
    fn a_statement_goes_on_to_the_end_of_its_sentence() {
        let page = [
            line("2.16 Lemma. For each n, let the process be as in Fig. 3 and", [50.0, 390.0], 100.0),
            line("suppose, with J. H. Made, that it is bounded by some number", [50.0, 390.0], 112.0),
            line("in E. Then it converges, and its limit is the one that was", [50.0, 390.0], 124.0),
            line("named above in the text.", [50.0, 170.0], 136.0),
        ];
        assert_eq!(taken(&page), 3);
        // The name of a theorem is not its sentence, and its label can be on a line of its own.
        for label in ["Theorem 1.2 (Made by some).", "Theorem 1.2 (Made by some)", "1.2 Theorem"] {
            let mut named = page.clone();
            named[0] = line(label, [50.0, 180.0], 100.0);
            named[1].text = "The process is bounded, for each of them, by some number".to_owned();
            assert_eq!(taken(&named), 3, "{label}");
        }
        // Three dots are not those of a contents list, and symbols in the first line are no equation.
        for first in [
            "5.6 Proposition. The variables X1, . . . , Xn are all so if",
            "6.8 Theorem. Let h: (a, x) → (a, m(x)) be R+ × E → E ×",
            "3.1 Theorem. Let the variables be X1, X2, . . .",
        ] {
            let mut dotted = page.clone();
            dotted[0].text = first.to_owned();
            assert_eq!(taken(&dotted), 3, "{first}");
        }
    }

    #[test]
    fn the_end_of_a_sentence_is_told_from_a_short_word() {
        assert!(ends_sentence("the order of the group is p.", Some("(Such groups are known.)")));
        assert!(ends_sentence("a) It converges in probability as well.", Some("b) If it is bounded")));
        assert!(!ends_sentence("this is shown on p.", Some("12 of the book")));
        assert!(!ends_sentence("this is shown by Made et al.", Some("in the book")));
    }

    #[test]
    fn a_sentence_with_no_end_in_sight_has_its_first_line_marked() {
        let lines: Vec<Piece> =
            (0_u8..40).map(|i| line("words that go on and on with no end to them at all and", [50.0, 390.0], 100.0 + 12.0 * f32::from(i))).collect();
        assert_eq!(taken(&lines), 1);
        assert!(taken(&lines[..5]) > 1);
    }

    #[test]
    fn a_sentence_goes_on_through_its_equations() {
        let page = [
            line("2.5 Theorem. Suppose that it is as above. ", [50.0, 250.0], 100.0),
            line("2.6 Theorem. Suppose that every one of them has the limit", [50.0, 390.0], 130.0),
            line("Q(H)", [200.0, 220.0], 150.0),
            line("4.35 X = 1, n ∈ N,", [50.0, 290.0], 157.0),
            line("P(H)", [200.0, 220.0], 168.0),
            line("where the sum is over all of the sets in the partition.", [50.0, 380.0], 190.0),
            line("The next sentence is about something else, as it should be", [50.0, 390.0], 202.0),
        ];
        assert_eq!(taken(&page[1..]), 5);
        assert_eq!(taken(&page), 1);
        // One that ends in the equation takes in all of it.
        let mut ended = page[1..].to_vec();
        ended[2].text = "4.35 X = 1, n ∈ N.".to_owned();
        assert_eq!(taken(&ended), 4);
        // What is under it does not carry the sentence on.
        ended[3].text = "n→∞".to_owned();
        assert_eq!(taken(&ended), 4);
    }

    #[test]
    fn a_heading_or_an_entry_of_a_list_is_one_line() {
        let text = line("The text of the section, which is as wide as the column of", [50.0, 390.0], 112.0);
        assert_eq!(taken(&[line("4.1 Rational points", [50.0, 150.0], 100.0), text.clone()]), 1);
        let entries = [line("1.1 A first section 3", [50.0, 390.0], 100.0), line("1.2 A second section 9", [50.0, 390.0], 112.0)];
        assert_eq!(taken(&entries), 1);
        let dots = line("2 Made Up Things . . . . . . . . . . . . . . 181", [50.0, 390.0], 100.0);
        assert_eq!(taken(&[dots, text.clone()]), 1);
        let running = line("2.4. Points That Are Made Up 51", [50.0, 390.0], 94.0);
        assert_eq!(taken(&[running, line("which is the one made by some of the others that are here", [50.0, 390.0], 112.0)]), 1);
        // The page number beside a header is not in it.
        let header = [line("3 Made Up Things", [50.0, 150.0], 40.0), line("107", [370.0, 390.0], 40.0), line(&text.text, [50.0, 390.0], 100.0)];
        assert_eq!(sentence_block(&header, &header[0]), header[0].rect);
        // The next paragraph is further down, and the next column is beside it.
        let apart =
            [line("a line with no end at all that is as wide as the column is", [50.0, 390.0], 100.0), line(&text.text, [50.0, 390.0], 125.0)];
        assert_eq!(taken(&apart), 1);
        let beside = [
            line("a line of the first column that", [50.0, 200.0], 100.0),
            line("ends here.", [50.0, 100.0], 112.0),
            line("The other column", [220.0, 370.0], 100.0),
        ];
        assert_eq!(taken(&beside), 2);
    }
}
