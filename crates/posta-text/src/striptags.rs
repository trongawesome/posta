//! The `striptags` npm package (3.2.0), which Postiz uses to drop tags.
//!
//! A small state machine, not an HTML parser: a tag runs from `<` to the
//! matching `>` outside quotes, `<!--` starts a comment that ends at `-->`, and
//! a `<` followed by a space or newline is kept as text. A tag left open at the
//! end of the input is dropped. A tag is kept when its lower-cased name is in
//! `allowed`.

#[derive(PartialEq)]
enum State {
    Plaintext,
    Html,
    Comment,
}

/// Lower-cased name of a buffered tag (`/<\/?([^\s\/>]+)/`), if any.
fn normalize_tag(tag: &str) -> Option<String> {
    let start = tag.find('<')?;
    let rest = &tag[start + 1..];
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let end = rest
        .find(|c: char| crate::js::is_js_space(c) || c == '/' || c == '>')
        .unwrap_or(rest.len());
    if end == 0 {
        // the JS pattern needs one name character right after `<` or `</`
        return None;
    }
    Some(rest[..end].to_lowercase())
}

/// `striptags(html, allowed)`: removes every tag whose name is not in `allowed`.
pub fn striptags(html: &str, allowed: &[&str]) -> String {
    let mut state = State::Plaintext;
    let mut tag = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut out = String::with_capacity(html.len());

    for c in html.chars() {
        match state {
            State::Plaintext => {
                if c == '<' {
                    state = State::Html;
                    tag.push(c);
                } else {
                    out.push(c);
                }
            }
            State::Html => match c {
                '<' => {
                    if quote.is_none() {
                        depth += 1;
                    }
                }
                '>' => {
                    if quote.is_some() {
                        continue;
                    }
                    if depth > 0 {
                        depth -= 1;
                        continue;
                    }
                    quote = None;
                    state = State::Plaintext;
                    tag.push('>');
                    if normalize_tag(&tag).is_some_and(|name| allowed.contains(&name.as_str())) {
                        out.push_str(&tag);
                    }
                    tag.clear();
                }
                '"' | '\'' => {
                    if quote == Some(c) {
                        quote = None;
                    } else if quote.is_none() {
                        quote = Some(c);
                    }
                    tag.push(c);
                }
                '-' => {
                    if tag == "<!-" {
                        state = State::Comment;
                    }
                    tag.push(c);
                }
                ' ' | '\n' => {
                    if tag == "<" {
                        state = State::Plaintext;
                        out.push_str("< ");
                        tag.clear();
                    } else {
                        tag.push(c);
                    }
                }
                _ => tag.push(c),
            },
            State::Comment => {
                if c == '>' {
                    if tag.ends_with("--") {
                        state = State::Plaintext;
                    }
                    tag.clear();
                } else {
                    tag.push(c);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::striptags;

    #[test]
    fn keeps_allowed_tags_and_text() {
        assert_eq!(striptags("<p>a <b>b</b></p>", &["p"]), "<p>a b</p>");
        assert_eq!(striptags("a < b", &[]), "a < b");
        assert_eq!(striptags("<!-- x -->y", &[]), "y");
        assert_eq!(striptags("x <a title=\"1 > 2\">y", &[]), "x y");
        assert_eq!(striptags("open <p", &["p"]), "open ");
    }
}
