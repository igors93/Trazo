//! Numbers written the Brazilian way, with a decimal comma (2,50 m).
//!
//! Messages used to be formatted and then passed whole through
//! `replace('.', ",")`, which also turned the sentence's full stop and
//! abbreviations such as "mín." or "un./m²" into commas. Only a point between
//! two digits is a decimal point, so only that one changes here.

/// `text` with each decimal point between two digits written as a comma
/// ("2.50 m." → "2,50 m."), leaving full stops and abbreviations alone.
pub fn decimal_commas(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let decimal_point = c == '.'
                && i > 0
                && chars[i - 1].is_ascii_digit()
                && chars.get(i + 1).is_some_and(char::is_ascii_digit);
            if decimal_point { ',' } else { c }
        })
        .collect()
}

/// `.decimal_commas()` on any formatted text, in place of
/// `.replace('.', ",")`.
pub trait DecimalCommas {
    fn decimal_commas(&self) -> String;
}

impl DecimalCommas for str {
    fn decimal_commas(&self) -> String {
        decimal_commas(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_points_between_digits_become_commas() {
        assert_eq!(
            "Comprimento alterado para 2.50 m.".decimal_commas(),
            "Comprimento alterado para 2,50 m."
        );
        assert_eq!(
            format!("{:.1}% [mín. {:.1}%]", 12.34, 8.0).decimal_commas(),
            "12,3% [mín. 8,0%]"
        );
        assert_eq!(
            "12.5 un./m² · Lat. -23.55°".decimal_commas(),
            "12,5 un./m² · Lat. -23,55°"
        );
        assert_eq!("planta.pdf…".decimal_commas(), "planta.pdf…");
        assert_eq!("".decimal_commas(), "");
    }
}
