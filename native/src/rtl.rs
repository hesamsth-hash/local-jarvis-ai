// Persian and Arabic text for egui.
//
// egui has no Arabic shaping and lays text out left to right. This turns
// Persian words into the joined presentation forms (Unicode FE8x..FEFx and
// FB5x..FBFF) and puts an RTL run in visual order, so Persian reads right to
// left on screen. The font side is in main.rs (install_fonts): a Windows font
// with Arabic glyphs is added as a fallback, so letters are never squares.

/// Is this a right-to-left letter (Persian/Arabic, not Persian digits)?
fn is_rtl(c: char) -> bool {
    matches!(
        c,
        '\u{0600}'..='\u{06FF}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}' | '\u{200C}'
    ) && !matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}')
}

/// A vowel mark or other combining sign: it stays with its letter.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06ED}')
}

/// The four shapes of one letter: isolated, final, initial, medial.
/// `\0` means the letter has no such shape.
fn forms(c: char) -> Option<(char, char, char, char)> {
    Some(match c {
        '\u{0621}' => ('\u{FE80}', '\0', '\0', '\0'), // ء
        '\u{0622}' => ('\u{FE81}', '\u{FE82}', '\0', '\0'), // آ
        '\u{0623}' => ('\u{FE83}', '\u{FE84}', '\0', '\0'), // أ
        '\u{0624}' => ('\u{FE85}', '\u{FE86}', '\0', '\0'), // ؤ
        '\u{0625}' => ('\u{FE87}', '\u{FE88}', '\0', '\0'), // إ
        '\u{0626}' => ('\u{FE89}', '\u{FE8A}', '\u{FE8B}', '\u{FE8C}'), // ئ
        '\u{0627}' => ('\u{FE8D}', '\u{FE8E}', '\0', '\0'), // ا
        '\u{0628}' => ('\u{FE8F}', '\u{FE90}', '\u{FE91}', '\u{FE92}'), // ب
        '\u{0629}' => ('\u{FE93}', '\u{FE94}', '\0', '\0'), // ة
        '\u{062A}' => ('\u{FE95}', '\u{FE96}', '\u{FE97}', '\u{FE98}'), // ت
        '\u{062B}' => ('\u{FE99}', '\u{FE9A}', '\u{FE9B}', '\u{FE9C}'), // ث
        '\u{062C}' => ('\u{FE9D}', '\u{FE9E}', '\u{FE9F}', '\u{FEA0}'), // ج
        '\u{062D}' => ('\u{FEA1}', '\u{FEA2}', '\u{FEA3}', '\u{FEA4}'), // ح
        '\u{062E}' => ('\u{FEA5}', '\u{FEA6}', '\u{FEA7}', '\u{FEA8}'), // خ
        '\u{062F}' => ('\u{FEA9}', '\u{FEAA}', '\0', '\0'), // د
        '\u{0630}' => ('\u{FEAB}', '\u{FEAC}', '\0', '\0'), // ذ
        '\u{0631}' => ('\u{FEAD}', '\u{FEAE}', '\0', '\0'), // ر
        '\u{0632}' => ('\u{FEAF}', '\u{FEB0}', '\0', '\0'), // ز
        '\u{0633}' => ('\u{FEB1}', '\u{FEB2}', '\u{FEB3}', '\u{FEB4}'), // س
        '\u{0634}' => ('\u{FEB5}', '\u{FEB6}', '\u{FEB7}', '\u{FEB8}'), // ش
        '\u{0635}' => ('\u{FEB9}', '\u{FEBA}', '\u{FEBB}', '\u{FEBC}'), // ص
        '\u{0636}' => ('\u{FEBD}', '\u{FEBE}', '\u{FEBF}', '\u{FEC0}'), // ض
        '\u{0637}' => ('\u{FEC1}', '\u{FEC2}', '\u{FEC3}', '\u{FEC4}'), // ط
        '\u{0638}' => ('\u{FEC5}', '\u{FEC6}', '\u{FEC7}', '\u{FEC8}'), // ظ
        '\u{0639}' => ('\u{FEC9}', '\u{FECA}', '\u{FECB}', '\u{FECC}'), // ع
        '\u{063A}' => ('\u{FECD}', '\u{FECE}', '\u{FECF}', '\u{FED0}'), // غ
        '\u{0640}' => ('\u{0640}', '\u{0640}', '\u{0640}', '\u{0640}'), // ـ
        '\u{0641}' => ('\u{FED1}', '\u{FED2}', '\u{FED3}', '\u{FED4}'), // ف
        '\u{0642}' => ('\u{FED5}', '\u{FED6}', '\u{FED7}', '\u{FED8}'), // ق
        '\u{0643}' => ('\u{FED9}', '\u{FEDA}', '\u{FEDB}', '\u{FEDC}'), // ك
        '\u{0644}' => ('\u{FEDD}', '\u{FEDE}', '\u{FEDF}', '\u{FEE0}'), // ل
        '\u{0645}' => ('\u{FEE1}', '\u{FEE2}', '\u{FEE3}', '\u{FEE4}'), // م
        '\u{0646}' => ('\u{FEE5}', '\u{FEE6}', '\u{FEE7}', '\u{FEE8}'), // ن
        '\u{0647}' => ('\u{FEE9}', '\u{FEEA}', '\u{FEEB}', '\u{FEEC}'), // ه
        '\u{0648}' => ('\u{FEED}', '\u{FEEE}', '\0', '\0'), // و
        '\u{0649}' => ('\u{FEEF}', '\u{FEF0}', '\0', '\0'), // ى
        '\u{064A}' => ('\u{FEF1}', '\u{FEF2}', '\u{FEF3}', '\u{FEF4}'), // ي
        '\u{067E}' => ('\u{FB56}', '\u{FB57}', '\u{FB58}', '\u{FB59}'), // پ
        '\u{0686}' => ('\u{FB7A}', '\u{FB7B}', '\u{FB7C}', '\u{FB7D}'), // چ
        '\u{0698}' => ('\u{FB8A}', '\u{FB8B}', '\0', '\0'), // ژ
        '\u{06A9}' => ('\u{FB8E}', '\u{FB8F}', '\u{FB90}', '\u{FB91}'), // ک
        '\u{06AF}' => ('\u{FB92}', '\u{FB93}', '\u{FB94}', '\u{FB95}'), // گ
        '\u{06C0}' => ('\u{FBA4}', '\u{FBA5}', '\0', '\0'), // ۀ
        '\u{06CC}' => ('\u{FBFC}', '\u{FBFD}', '\u{FBFE}', '\u{FBFF}'), // ی
        _ => return None,
    })
}

/// A letter that can join the letter after it.
fn dual(c: char) -> bool {
    forms(c).map(|f| f.2 != '\0').unwrap_or(false)
}

/// A letter that can join the letter before it (everything except hamza).
fn joins_prev(c: char) -> bool {
    forms(c).is_some() && c != '\u{0621}'
}

/// Shape one RTL run and turn it into visual (left-to-right) order.
fn shape_run(chars: &[char]) -> String {
    let n = chars.len();
    let prev_joins = |i: usize| -> bool {
        let mut j = i;
        while j > 0 {
            j -= 1;
            let c = chars[j];
            if c == '\u{200C}' {
                return false;
            }
            if is_mark(c) {
                continue;
            }
            return dual(c);
        }
        false
    };
    let next_letter = |i: usize| -> Option<char> {
        let mut j = i + 1;
        while j < n {
            let c = chars[j];
            if c == '\u{200C}' {
                return None;
            }
            if is_mark(c) {
                j += 1;
                continue;
            }
            return Some(c);
        }
        None
    };

    let mut out: Vec<char> = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if is_mark(c) {
            out.push(c);
            i += 1;
            continue;
        }
        if c == '\u{200C}' {
            // Zero-width non-joiner: breaks the join, draws nothing.
            i += 1;
            continue;
        }
        let p = prev_joins(i);
        if c == '\u{0644}' {
            if let Some(nx) = next_letter(i) {
                let lig = match nx {
                    '\u{0627}' => Some(if p { '\u{FEFC}' } else { '\u{FEFB}' }),
                    '\u{0622}' => Some(if p { '\u{FEF6}' } else { '\u{FEF5}' }),
                    '\u{0623}' => Some(if p { '\u{FEF8}' } else { '\u{FEF7}' }),
                    '\u{0625}' => Some(if p { '\u{FEFA}' } else { '\u{FEF9}' }),
                    _ => None,
                };
                if let Some(glyph) = lig {
                    out.push(glyph);
                    let mut j = i + 1;
                    while j < n && is_mark(chars[j]) {
                        out.push(chars[j]);
                        j += 1;
                    }
                    if j < n {
                        j += 1; // the alef is now part of the ligature
                    }
                    i = j;
                    continue;
                }
            }
        }
        let nx = next_letter(i);
        let next_join = nx.map(joins_prev).unwrap_or(false);
        let glyph = match forms(c) {
            Some((iso, fin, ini, med)) => {
                if med != '\0' {
                    match (p, next_join) {
                        (true, true) => med,
                        (true, false) => fin,
                        (false, true) => ini,
                        (false, false) => iso,
                    }
                } else if p && fin != '\0' {
                    fin
                } else {
                    iso
                }
            }
            None => c,
        };
        out.push(glyph);
        i += 1;
    }
    out.reverse();
    out.into_iter().collect()
}

/// Turn logical text into the order egui should draw it. Plain text (no
/// Persian) is returned unchanged. Mixed lines keep Latin words read normally
/// and Persian words read right to left.
pub fn visual(s: &str) -> String {
    if !s.chars().any(is_rtl) {
        return s.to_string();
    }
    // Direction of the whole line: the first letter decides.
    let mut base_rtl = false;
    for c in s.chars() {
        if is_rtl(c) && forms(c).is_some() {
            base_rtl = true;
            break;
        }
        if c.is_ascii_alphabetic() {
            break;
        }
    }

    let mut runs: Vec<(bool, Vec<char>)> = Vec::new();
    for c in s.chars() {
        let rtl = is_rtl(c);
        match runs.last_mut() {
            Some((last, chars)) if *last == rtl => chars.push(c),
            _ => runs.push((rtl, vec![c])),
        }
    }
    let mut parts: Vec<String> = Vec::with_capacity(runs.len());
    for (rtl, chars) in runs {
        if rtl {
            parts.push(shape_run(&chars));
        } else {
            parts.push(chars.into_iter().collect());
        }
    }
    if base_rtl {
        parts.reverse();
    }
    parts.concat()
}

#[cfg(test)]
mod tests {
    use super::visual;

    #[test]
    fn plain_english_is_unchanged() {
        assert_eq!(visual("Hello, sir."), "Hello, sir.");
    }

    #[test]
    fn persian_word_is_joined_and_reversed() {
        // "سلام" = seen + lam-alef ligature + meem, left to right on screen.
        assert_eq!(visual("سلام"), "\u{FEE1}\u{FEFC}\u{FEB3}");
    }

    #[test]
    fn mixed_line_puts_persian_on_the_right() {
        let shown = visual("سلام JARVIS");
        assert!(shown.starts_with(" JARVIS"), "got {shown:?}");
    }
}
