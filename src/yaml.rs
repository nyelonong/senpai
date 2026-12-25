//! A YAML subset. Anything it does not know is an error, so no construct is
//! read as a weaker setting.

use crate::json::{Object, Value};
use crate::pystr::PyStr;

type Parsed<T> = std::result::Result<T, String>;

const MAX_DEPTH: usize = 64;

struct Line {
    number: usize,
    indent: usize,
    text: Vec<char>,
}

pub fn parse(text: &str) -> Parsed<Value> {
    // YAML breaks a line at a lone CR, and `str::lines` does not.
    if text.replace("\r\n", "\n").contains('\r') {
        return Err("a carriage return must be part of a CRLF line end".into());
    }
    let mut lines = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let content = raw.trim_start_matches(' ');
        if is_end(&content.chars().collect::<Vec<_>>()) || (content.trim_end() == "---" && lines.is_empty()) {
            continue;
        }
        if content.starts_with('\t') {
            return Err(format!("line {number}: a tab cannot indent YAML"));
        }
        lines.push(Line { number, indent: raw.len() - content.len(), text: content.trim_end().chars().collect() });
    }
    if lines.is_empty() {
        return Ok(Value::Null);
    }
    let mut blocks = Blocks { lines, next: 0, depth: 0 };
    let indent = blocks.lines[0].indent;
    let value = blocks.block(indent)?;
    match blocks.lines.get(blocks.next) {
        None => Ok(value),
        Some(line) => Err(format!("line {}: unexpected indentation or item", line.number)),
    }
}

fn is_end(text: &[char]) -> bool {
    matches!(text.iter().find(|c| !matches!(c, ' ' | '\t')), None | Some('#'))
}

fn is_item(text: &[char]) -> bool {
    matches!(text, ['-'] | ['-', ' ', ..])
}

fn blanks(text: &[char]) -> usize {
    text.iter().take_while(|c| **c == ' ').count()
}

struct Blocks {
    lines: Vec<Line>,
    next: usize,
    depth: usize,
}

fn deeper(depth: usize) -> Parsed<usize> {
    if depth < MAX_DEPTH { Ok(depth + 1) } else { Err(format!("nested more than {MAX_DEPTH} levels deep")) }
}

impl Blocks {
    fn at(&self, indent: usize) -> Option<&Line> {
        self.lines.get(self.next).filter(|line| line.indent == indent)
    }

    fn block(&mut self, indent: usize) -> Parsed<Value> {
        self.depth = deeper(self.depth)?;
        let value = if self.at(indent).is_some_and(|line| is_item(&line.text)) { self.sequence(indent) } else { self.mapping(indent) };
        self.depth -= 1;
        value
    }

    fn nested(&mut self, parent: usize) -> Parsed<Value> {
        match self.lines.get(self.next).map(|line| line.indent) {
            Some(indent) if indent > parent => self.block(indent),
            _ => Ok(Value::Null),
        }
    }

    fn sequence(&mut self, indent: usize) -> Parsed<Value> {
        let mut items = Vec::new();
        while let Some(line) = self.at(indent).filter(|line| is_item(&line.text)) {
            let number = line.number;
            let offset = 1 + blanks(&line.text[1..]);
            let rest = line.text[offset..].to_vec();
            if is_end(&rest) {
                self.next += 1;
                items.push(self.nested(indent)?);
            } else if is_item(&rest) || split_key(&rest).map_err(|e| format!("line {number}: {e}"))?.is_some() {
                self.lines[self.next] = Line { number, indent: indent + offset, text: rest };
                items.push(self.block(indent + offset)?);
            } else {
                self.next += 1;
                items.push(inline(&rest).map_err(|e| format!("line {number}: {e}"))?);
            }
        }
        Ok(Value::Array(items))
    }

    fn mapping(&mut self, indent: usize) -> Parsed<Value> {
        let mut object = Object::new();
        while let Some(line) = self.at(indent).filter(|line| !is_item(&line.text)) {
            let at = |e: String| format!("line {}: {e}", line.number);
            let (key, after) = split_key(&line.text).map_err(at)?.ok_or_else(|| at("expected `key: value`".into()))?;
            if object.contains_key(&key) {
                return Err(at(format!("the key {key:?} is given twice")));
            }
            let rest = &line.text[after..];
            let value = if is_end(rest) {
                self.next += 1;
                if self.at(indent).is_some_and(|line| is_item(&line.text)) {
                    self.sequence(indent)?
                } else {
                    self.nested(indent)?
                }
            } else {
                let value = inline(&rest[blanks(rest)..]).map_err(at)?;
                self.next += 1;
                value
            };
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

fn split_key(text: &[char]) -> Parsed<Option<(String, usize)>> {
    if matches!(text.first(), Some('"' | '\'')) {
        let mut cursor = Cursor { text, at: 0, depth: 0 };
        let key = cursor.quoted()?;
        cursor.skip_blanks();
        return Ok(cursor.is_colon().then_some((key, cursor.at + 1)));
    }
    if matches!(text.first(), Some('[' | '{')) {
        return Ok(None);
    }
    let mut cursor = Cursor { text, at: 0, depth: 0 };
    while cursor.at < text.len() && !cursor.is_colon() && !cursor.is_comment() {
        cursor.at += 1;
    }
    if !cursor.is_colon() {
        return Ok(None);
    }
    let key: String = text[..cursor.at].iter().collect();
    check_plain(key.trim())?;
    Ok(Some((key.trim().to_string(), cursor.at + 1)))
}

fn inline(text: &[char]) -> Parsed<Value> {
    let mut cursor = Cursor { text, at: 0, depth: 0 };
    let value = cursor.value(false)?;
    let rest = &text[cursor.at..];
    if !is_end(rest) || rest.first() == Some(&'#') {
        return Err(format!("unexpected text after the value: {}", rest.iter().collect::<String>().trim()));
    }
    Ok(value)
}

fn check_plain(text: &str) -> Parsed<()> {
    let first = text.chars().next().ok_or("a value or key is missing")?;
    if matches!(first, '&' | '*' | '!' | '|' | '>' | '%' | '@' | '`' | ',' | ']' | '}') || text == "?" || text == "-" || text.starts_with("? ") || text.starts_with("- ") {
        return Err(format!("unsupported YAML: {text}; quote it if it is text"));
    }
    if text.contains('\t') {
        return Err("a tab needs a quoted value".into());
    }
    Ok(())
}

fn scalar(text: &str) -> Value {
    match text {
        "null" | "Null" | "NULL" | "~" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        _ => text.parse::<i128>().map_or_else(|_| Value::Str(PyStr::from(text)), Value::Int),
    }
}

struct Cursor<'a> {
    text: &'a [char],
    at: usize,
    depth: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }

    fn skip_blanks(&mut self) {
        self.at += blanks(&self.text[self.at..]);
    }

    fn is_colon(&self) -> bool {
        self.peek() == Some(':') && matches!(self.text.get(self.at + 1), None | Some(' ' | '\t'))
    }

    fn is_comment(&self) -> bool {
        self.peek() == Some('#') && (self.at == 0 || matches!(self.text[self.at - 1], ' ' | '\t'))
    }

    fn value(&mut self, flow: bool) -> Parsed<Value> {
        self.depth = deeper(self.depth)?;
        let value = match self.peek() {
            Some('"' | '\'') => Ok(Value::from(self.quoted()?)),
            Some('[') => self.flow_sequence(),
            Some('{') => self.flow_mapping(),
            _ => {
                let text = self.plain(flow)?;
                if self.is_colon() {
                    return Err("a plain value cannot contain `: `; quote it".into());
                }
                Ok(scalar(&text))
            }
        };
        self.depth -= 1;
        value
    }

    fn plain(&mut self, flow: bool) -> Parsed<String> {
        let start = self.at;
        while let Some(c) = self.peek() {
            if self.is_colon() || self.is_comment() || (flow && matches!(c, ',' | '[' | ']' | '{' | '}')) {
                break;
            }
            self.at += 1;
        }
        let text: String = self.text[start..self.at].iter().collect();
        check_plain(text.trim())?;
        if self.is_comment() {
            self.at -= 1;
        }
        Ok(text.trim().to_string())
    }

    fn quoted(&mut self) -> Parsed<String> {
        let quote = self.text[self.at];
        let mut out = String::new();
        loop {
            self.at += 1;
            match self.peek().ok_or("a quoted text must close on its own line")? {
                c if c == quote => {
                    self.at += 1;
                    if quote == '\'' && self.peek() == Some('\'') {
                        out.push('\'');
                        continue;
                    }
                    return Ok(out);
                }
                '\\' if quote == '"' => {
                    self.at += 1;
                    out.push(match self.peek() {
                        Some(c @ ('"' | '\\' | '/')) => c,
                        Some('n') => '\n',
                        Some('t') => '\t',
                        Some('r') => '\r',
                        _ => return Err("unsupported escape in a double-quoted text".into()),
                    });
                }
                c => out.push(c),
            }
        }
    }

    fn flow_end(&mut self, close: char, first: bool) -> Parsed<bool> {
        self.skip_blanks();
        if !first && self.peek() == Some(',') {
            self.at += 1;
            self.skip_blanks();
        } else if !first && self.peek() != Some(close) {
            return Err(format!("expected `,` or `{close}`; a flow collection must fit on one line"));
        }
        let end = self.peek() == Some(close);
        if end {
            self.at += 1;
        }
        Ok(end)
    }

    fn flow_sequence(&mut self) -> Parsed<Value> {
        self.at += 1;
        let mut items = Vec::new();
        while !self.flow_end(']', items.is_empty())? {
            items.push(self.value(true)?);
        }
        Ok(Value::Array(items))
    }

    fn flow_mapping(&mut self) -> Parsed<Value> {
        self.at += 1;
        let mut object = Object::new();
        while !self.flow_end('}', object.is_empty())? {
            let key = if matches!(self.peek(), Some('"' | '\'')) { self.quoted()? } else { self.plain(true)? };
            self.skip_blanks();
            if !self.is_colon() {
                return Err(format!("expected `: ` after the key {key:?}"));
            }
            self.at += 1;
            self.skip_blanks();
            if object.contains_key(&key) {
                return Err(format!("the key {key:?} is given twice"));
            }
            let value = self.value(true)?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn check(yaml: &str, expected: &str) {
        let value = parse(yaml).unwrap_or_else(|e| panic!("{yaml:?}: {e}"));
        assert_eq!(json::dumps(&value, json::COMPACT), expected, "{yaml:?}");
    }

    #[test]
    fn reads_blocks_flows_scalars_and_comments() {
        check("", "null");
        check("# only a comment\n\n", "null");
        check("---\na: 1\n", r#"{"a":1}"#);
        check("a:\n  b:\n    - x y\n    - 'it''s' # why\nc: true\n", r#"{"a":{"b":["x y","it's"]},"c":true}"#);
        check("a:\n- one\n- two\nb:\n", r#"{"a":["one","two"],"b":null}"#);
        check("- a: 1\n  b: 2\n-\n  c: ~\n- - x\n  - y\n", r#"[{"a":1,"b":2},{"c":null},["x","y"]]"#);
        check("a: [x, 'y, z', [1], {k: v, \"q\": []}] # c\nb: {}\n", r#"{"a":["x","y, z",[1],{"k":"v","q":[]}],"b":{}}"#);
        check("a: \"q\\\"\\\\\\n # no\"\nb: it's a#b\n", r#"{"a":"q\"\\\n # no","b":"it's a#b"}"#);
        check("a: http://x:80/y\r\n\"k: 1\" : v\r\n", r#"{"a":"http://x:80/y","k: 1":"v"}"#);
    }

    #[test]
    fn refuses_what_is_nested_too_deep() {
        for bad in [format!("a: {}{}\n", "[".repeat(1_000_000), "]".repeat(1_000_000)), (0..1000).map(|depth| format!("{}a:\n", " ".repeat(depth))).collect(), format!("{}x\n", "- ".repeat(1000))] {
            assert!(parse(&bad).unwrap_err().contains("levels deep"));
        }
        check(&format!("a: {}{}\n", "[".repeat(20), "]".repeat(20)), &format!("{{\"a\":{}{}}}", "[".repeat(20), "]".repeat(20)));
    }

    #[test]
    fn refuses_what_it_does_not_support() {
        for bad in [
            "a:\n\tb: 1\n",
            "a: 1\na: 2\n",
            "a: {b: 1, b: 2}\n",
            "a: &x 1\n",
            "a: *x\n",
            "a: !!str 1\n",
            "a: |\n  text\n",
            "a: >\n  text\n",
            "a: b: c\n",
            "a: 'open\n",
            "a: \"\\x41\"\n",
            "a: [1, 2\n",
            "a: [1\n  , 2]\n",
            "a: 'x' y\n",
            "a: 'x'#y\n",
            "a: x\n  y\n",
            "a: 1\n   b: 2\n",
            "a:\n    b: 1\n  c: 2\n",
            "a:\n  - x\n  b: 1\n",
            "a: 1\n- x\n",
            "a: [x,, y]\n",
            "? a\n",
            "just text\n",
            "a: 1\n---\nb: 2\n",
            "a: x\ty\n",
            "# c\ra: 1\r",
            "- ok # x\r- fail\n",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} gave {:?}", parse(bad));
        }
    }
}
