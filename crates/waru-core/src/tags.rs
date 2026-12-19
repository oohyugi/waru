//! Tag expressions, as in Cucumber: `@smoke and not @wip`, `(@a or @b) and @c`.
//!
//! `not` binds tightest, then `and`, then `or`; parentheses group. Operators
//! may be written in any case; tags are compared as written.
use crate::{InspectError, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagExpr {
    Tag(String),
    Not(Box<TagExpr>),
    And(Box<TagExpr>, Box<TagExpr>),
    Or(Box<TagExpr>, Box<TagExpr>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Tag(String),
    Not,
    And,
    Or,
    Open,
    Close,
}

fn error(message: impl Into<String>) -> InspectError {
    InspectError::new("tags", message.into())
}

fn tokens(text: &str) -> Result<Vec<Token>> {
    let mut out = vec![];
    let spaced = text.replace('(', " ( ").replace(')', " ) ");
    for word in spaced.split_whitespace() {
        out.push(match word.to_ascii_lowercase().as_str() {
            "not" => Token::Not,
            "and" => Token::And,
            "or" => Token::Or,
            "(" => Token::Open,
            ")" => Token::Close,
            _ if word.starts_with('@') && word.len() > 1 => Token::Tag(word.to_string()),
            _ => {
                return Err(error(format!(
                    "“{word}” is not a tag: tags start with @ (and, or, not and parentheses combine them)"
                )));
            }
        });
    }
    Ok(out)
}

impl TagExpr {
    /// Parses `@smoke and not (@wip or @slow)`.
    pub fn parse(text: &str) -> Result<Self> {
        let tokens = tokens(text)?;
        if tokens.is_empty() {
            return Err(error("Empty tag expression"));
        }
        let mut parser = Parser { tokens, at: 0 };
        let expr = parser.or()?;
        match parser.tokens.get(parser.at) {
            None => Ok(expr),
            Some(Token::Close) => Err(error("A “)” has no “(” before it")),
            Some(_) => Err(error("Tags must be joined with and / or")),
        }
    }
    /// Whether a scenario with `tags` matches.
    pub fn matches<S: AsRef<str>>(&self, tags: &[S]) -> bool {
        match self {
            Self::Tag(tag) => tags.iter().any(|t| t.as_ref() == tag),
            Self::Not(e) => !e.matches(tags),
            Self::And(a, b) => a.matches(tags) && b.matches(tags),
            Self::Or(a, b) => a.matches(tags) || b.matches(tags),
        }
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}
impl Parser {
    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }
    fn or(&mut self) -> Result<TagExpr> {
        let mut left = self.and()?;
        while self.peek() == Some(&Token::Or) {
            self.at += 1;
            left = TagExpr::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }
    fn and(&mut self) -> Result<TagExpr> {
        let mut left = self.not()?;
        while self.peek() == Some(&Token::And) {
            self.at += 1;
            left = TagExpr::And(Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }
    fn not(&mut self) -> Result<TagExpr> {
        if self.peek() == Some(&Token::Not) {
            self.at += 1;
            return Ok(TagExpr::Not(Box::new(self.not()?)));
        }
        match self.next() {
            Some(Token::Tag(tag)) => Ok(TagExpr::Tag(tag)),
            Some(Token::Open) => {
                let inner = self.or()?;
                match self.next() {
                    Some(Token::Close) => Ok(inner),
                    _ => Err(error("A “(” is not closed")),
                }
            }
            Some(_) => Err(error("A tag is missing before and / or / )")),
            None => Err(error("The expression ends without a tag")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence_and_grouping() {
        let e = TagExpr::parse("@a or @b and not @c").unwrap();
        assert!(e.matches(&["@a"]));
        assert!(e.matches(&["@b"]));
        assert!(!e.matches(&["@b", "@c"]));
        let e = TagExpr::parse("(@a or @b) AND NOT @wip").unwrap();
        assert!(e.matches(&["@b"]));
        assert!(!e.matches(&["@a", "@wip"]));
        assert!(!e.matches::<&str>(&[]));
        assert!(TagExpr::parse("not not @x").unwrap().matches(&["@x"]));
    }

    #[test]
    fn mistakes_are_explained() {
        for (text, says) in [
            ("", "Empty"),
            ("smoke", "start with @"),
            ("@a @b", "joined"),
            ("@a and", "ends"),
            ("(@a", "not closed"),
            ("@a)", "no “(”"),
            ("and @a", "missing"),
        ] {
            let e = TagExpr::parse(text).unwrap_err().to_string();
            assert!(e.contains(says), "{text}: {e}");
        }
    }
}
