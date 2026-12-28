//! Formulas, written the way Notion writes them: `if(prop("Done"), "Yes", round(prop("Price") * 1.16))`.
//! A property can also be named without `prop` if its name is one word. Functions can stand after a
//! dot: `prop("Tags").length()`.

use super::clock;

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    /// `YYYYMMDD`, and the minute of the day if there is a time.
    Date(i32, Option<i32>),
    List(Vec<Val>),
}

use Val::{Bool, Date, Empty, List, Number, Text};

impl Val {
    pub fn show(&self) -> String {
        match self {
            Empty => String::new(),
            Number(n) => super::show_number((n * 1e9).round() / 1e9),
            Text(text) => text.clone(),
            Bool(yes) => if *yes { "Yes" } else { "No" }.to_string(),
            Date(day, None) => super::format_date(*day),
            Date(day, Some(m)) => format!("{} {:02}:{:02}", super::format_date(*day), m / 60, m % 60),
            List(items) => items.iter().map(Val::show).collect::<Vec<_>>().join(", "),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Empty => true,
            Text(text) => text.is_empty(),
            List(items) => items.is_empty(),
            Number(n) => *n == 0.0,
            Bool(yes) => !yes,
            Date(..) => false,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Number(n) => Some(*n),
            Bool(yes) => Some(f64::from(u8::from(*yes))),
            Text(text) => super::parse_number(text),
            Date(..) => minutes(self).map(|m| m as f64),
            Empty => Some(0.0),
            List(_) => minutes(self).map(|m| m as f64),
        }
    }

    /// Lists in lists become one list.
    pub fn flat(self) -> Vec<Val> {
        match self {
            List(items) => items.into_iter().flat_map(Val::flat).collect(),
            Empty => Vec::new(),
            one => vec![one],
        }
    }
}

/// Of a date with an end, which is a list of two, the start.
fn start(value: &Val) -> &Val {
    match value {
        List(items) if matches!(items.first(), Some(Date(..))) => &items[0],
        other => other,
    }
}

/// Minutes since 1970 on the user's clock.
fn minutes(value: &Val) -> Option<i64> {
    let Date(day, minute) = start(value) else { return None };
    Some(clock::days_between(1970_01_01, *day) * 1440 + i64::from(minute.unwrap_or(0)))
}

fn from_minutes(total: i64, timed: bool) -> Result<Val, String> {
    let days = i32::try_from(total.div_euclid(1440)).ok().filter(|d| (-700_000..2_900_000).contains(d));
    let day = clock::add_days(1970_01_01, days.ok_or("This date is too far away")?);
    Ok(Date(day, timed.then_some(total.rem_euclid(1440) as i32)))
}

// ---- reading ----

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Name(String),
    Sign(&'static str),
}

const SIGNS: [&str; 24] = [
    "==", "!=", ">=", "<=", "&&", "||", "+", "-", "*", "/", "%", "^", "(", ")", ",", "?", ":", ">",
    "<", "!", ".", "[", "]", "=",
];

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        if first == '"' || first == '\'' || first == '“' || first == '”' {
            let ends = |c: char| if matches!(first, '“' | '”') { c == '”' || c == '“' } else { c == first };
            let mut word = String::new();
            let mut letters = rest.char_indices().skip(1);
            let mut end = None;
            while let Some((at, c)) = letters.next() {
                match c {
                    '\\' => match letters.next() {
                        Some((_, 'n')) => word.push('\n'),
                        Some((_, 't')) => word.push('\t'),
                        Some((_, other)) => word.push(other),
                        None => {}
                    },
                    c if ends(c) => {
                        end = Some(at + c.len_utf8());
                        break;
                    }
                    c => word.push(c),
                }
            }
            rest = &rest[end.ok_or("A quote is not closed")?..];
            out.push(Token::Text(word));
        } else if first.is_ascii_digit() {
            let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
            // The dot in `1.round()` belongs to the function.
            let end = if rest[..end].ends_with('.') { end - 1 } else { end };
            out.push(Token::Number(rest[..end].parse().map_err(|_| "This is not a number")?));
            rest = &rest[end..];
        } else if first.is_alphabetic() || first == '_' {
            let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len());
            out.push(match &rest[..end] {
                "and" => Token::Sign("&&"),
                "or" => Token::Sign("||"),
                "not" if !rest[end..].starts_with('(') => Token::Sign("!"),
                word => Token::Name(word.to_string()),
            });
            rest = &rest[end..];
        } else {
            let sign = SIGNS.iter().find(|sign| rest.starts_with(**sign));
            let sign = sign.ok_or_else(|| format!("I cannot read \"{first}\""))?;
            out.push(Token::Sign(if *sign == "=" { "==" } else { sign }));
            rest = &rest[sign.len()..];
        }
        rest = rest.trim_start();
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Value(Val),
    Name(String),
    Prop(String),
    List(Vec<Node>),
    Not(Box<Node>),
    Minus(Box<Node>),
    Pair(&'static str, Box<Node>, Box<Node>),
    Call(String, Vec<Node>),
}

struct Reader {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

impl Reader {
    fn next_is(&mut self, sign: &str) -> bool {
        let is = matches!(self.tokens.get(self.at), Some(Token::Sign(s)) if *s == sign);
        self.at += usize::from(is);
        is
    }

    fn want(&mut self, sign: &str) -> Result<(), String> {
        if self.next_is(sign) { Ok(()) } else { Err(format!("\"{sign}\" is missing")) }
    }

    fn whole(&mut self) -> Result<Node, String> {
        self.depth += 1;
        if self.depth > 60 {
            return Err("This formula is nested too deeply".into());
        }
        let test = self.pairs(0)?;
        let node = if self.next_is("?") {
            let yes = self.whole()?;
            self.want(":")?;
            Node::Call("if".into(), vec![test, yes, self.whole()?])
        } else {
            test
        };
        self.depth -= 1;
        Ok(node)
    }

    fn pairs(&mut self, least: u8) -> Result<Node, String> {
        let mut left = self.single()?;
        while let Some(Token::Sign(sign)) = self.tokens.get(self.at) {
            let sign = *sign;
            let power = match sign {
                "||" => 1,
                "&&" => 2,
                "==" | "!=" => 3,
                ">" | "<" | ">=" | "<=" => 4,
                "+" | "-" => 5,
                "*" | "/" | "%" => 6,
                "^" => 7,
                _ => break,
            };
            if power < least {
                break;
            }
            self.at += 1;
            // 2^3^2 counts from the right, everything else from the left.
            let right = self.pairs(if sign == "^" { power } else { power + 1 })?;
            left = Node::Pair(sign, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn single(&mut self) -> Result<Node, String> {
        self.depth += 1;
        if self.depth > 60 {
            return Err("This formula is nested too deeply".into());
        }
        let node = self.single_inside();
        self.depth -= 1;
        node
    }

    fn single_inside(&mut self) -> Result<Node, String> {
        if self.next_is("!") {
            return Ok(Node::Not(Box::new(self.single()?)));
        }
        if self.next_is("-") {
            return Ok(Node::Minus(Box::new(self.pairs(7)?)));
        }
        let token = self.tokens.get(self.at).cloned().ok_or("The formula is not finished")?;
        self.at += 1;
        let mut node = match token {
            Token::Number(n) => Node::Value(Number(n)),
            Token::Text(text) => Node::Value(Text(text)),
            Token::Sign("(") => {
                let inside = self.whole()?;
                self.want(")")?;
                inside
            }
            Token::Sign("[") => Node::List(self.items("]")?),
            Token::Name(name) if self.next_is("(") => {
                let given = self.items(")")?;
                match (name.as_str(), given.as_slice()) {
                    ("prop", [Node::Value(Text(name))]) => Node::Prop(name.clone()),
                    ("prop", _) => return Err("Write prop(\"Name of the property\")".into()),
                    _ => Node::Call(name, given),
                }
            }
            Token::Name(name) => match name.as_str() {
                "true" => Node::Value(Bool(true)),
                "false" => Node::Value(Bool(false)),
                _ => Node::Name(name),
            },
            Token::Sign(sign) => return Err(format!("\"{sign}\" is in a place where a value belongs")),
        };
        while self.next_is(".") {
            let Some(Token::Name(name)) = self.tokens.get(self.at).cloned() else {
                return Err("A function belongs after the dot".into());
            };
            self.at += 1;
            let mut given = vec![node];
            if self.next_is("(") {
                given.extend(self.items(")")?);
            }
            node = Node::Call(name, given);
        }
        Ok(node)
    }

    fn items(&mut self, end: &str) -> Result<Vec<Node>, String> {
        let mut items = Vec::new();
        if self.next_is(end) {
            return Ok(items);
        }
        loop {
            items.push(self.whole()?);
            if self.next_is(end) {
                return Ok(items);
            }
            self.want(",")?;
        }
    }
}

/// A formula that was read and can be worked out for any number of rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula(Node);

impl Formula {
    pub fn read(text: &str) -> Result<Formula, String> {
        let mut reader = Reader { tokens: tokens(text)?, at: 0, depth: 0 };
        if reader.tokens.is_empty() {
            return Err("The formula is empty".into());
        }
        let node = reader.whole()?;
        if reader.at < reader.tokens.len() {
            return Err("There is something left over at the end".into());
        }
        Ok(Formula(node))
    }

    /// `prop` gives the value of a property by its name, `None` if there is none.
    pub fn value(&self, prop: &dyn Fn(&str) -> Option<Val>) -> Result<Val, String> {
        Work { prop, names: Vec::new(), steps: 0 }.value(&self.0)
    }
}

// ---- working out ----

struct Work<'a> {
    prop: &'a dyn Fn(&str) -> Option<Val>,
    names: Vec<(String, Val)>,
    steps: usize,
}

type Answer = Result<Val, String>;

fn same(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Number(_) | Bool(_), Number(_) | Bool(_)) => a.number() == b.number(),
        (Empty, other) | (other, Empty) => other.is_empty(),
        (List(items), one) | (one, List(items)) if !matches!(one, List(_)) => {
            items.len() == 1 && same(&items[0], one)
        }
        (Date(..), Date(..)) => minutes(a) == minutes(b),
        (Text(_), Text(_)) | (List(_), List(_)) => a == b,
        _ => a.show() == b.show(),
    }
}

fn compare(a: &Val, b: &Val) -> std::cmp::Ordering {
    match (a, b) {
        (Text(a), Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
        _ => a.number().unwrap_or(0.0).total_cmp(&b.number().unwrap_or(0.0)),
    }
}

fn need(value: &Val) -> Result<f64, String> {
    value.number().ok_or_else(|| format!("\"{}\" is not a number", value.show()))
}

impl Work<'_> {
    fn value(&mut self, node: &Node) -> Answer {
        self.steps += 1;
        if self.steps > 200_000 {
            return Err("This formula takes too long".into());
        }
        match node {
            Node::Value(value) => Ok(value.clone()),
            Node::Prop(name) => {
                (self.prop)(name).ok_or_else(|| format!("There is no property \"{name}\""))
            }
            Node::Name(name) => {
                if let Some((_, value)) = self.names.iter().rev().find(|(known, _)| known == name) {
                    return Ok(value.clone());
                }
                (self.prop)(name).ok_or_else(|| format!("I do not know \"{name}\""))
            }
            Node::List(items) => {
                items.iter().map(|item| self.value(item)).collect::<Result<_, _>>().map(List)
            }
            Node::Not(inside) => Ok(Bool(self.value(inside)?.is_empty())),
            Node::Minus(inside) => Ok(Number(-need(&self.value(inside)?)?)),
            Node::Pair(sign, a, b) => {
                let a = self.value(a)?;
                match *sign {
                    // The other side may not make sense then.
                    "&&" if a.is_empty() => return Ok(Bool(false)),
                    "||" if !a.is_empty() => return Ok(Bool(true)),
                    _ => {}
                }
                let b = self.value(b)?;
                Ok(match *sign {
                    "&&" | "||" => Bool(!b.is_empty()),
                    "==" => Bool(same(&a, &b)),
                    "!=" => Bool(!same(&a, &b)),
                    ">" => Bool(compare(&a, &b).is_gt()),
                    "<" => Bool(compare(&a, &b).is_lt()),
                    ">=" => Bool(compare(&a, &b).is_ge()),
                    "<=" => Bool(compare(&a, &b).is_le()),
                    "+" if matches!((&a, &b), (Text(_), _) | (_, Text(_)) | (List(_), _) | (_, List(_))) => {
                        Text(a.show() + &b.show())
                    }
                    "+" => Number(need(&a)? + need(&b)?),
                    "-" => Number(need(&a)? - need(&b)?),
                    "*" => Number(need(&a)? * need(&b)?),
                    "/" | "%" if need(&b)? == 0.0 => Empty,
                    "/" => Number(need(&a)? / need(&b)?),
                    "%" => Number(need(&a)? % need(&b)?),
                    _ => Number(need(&a)?.powf(need(&b)?)),
                })
            }
            Node::Call(name, given) => self.call(name, given),
        }
    }

    /// For each item of a list, with `current` and `index` set.
    fn each(&mut self, given: &[Node]) -> Result<Vec<(Val, Val)>, String> {
        let [list, inside] = given else { return Err("This function wants a list and a formula".into()) };
        let items = self.value(list)?.flat();
        let mut out = Vec::new();
        for (i, item) in items.into_iter().enumerate() {
            self.names.push(("current".into(), item.clone()));
            self.names.push(("index".into(), Number(i as f64)));
            let value = self.value(inside);
            self.names.truncate(self.names.len() - 2);
            out.push((item, value?));
        }
        Ok(out)
    }

    fn call(&mut self, name: &str, given: &[Node]) -> Answer {
        // These do not work out everything they are given.
        match (name, given) {
            ("if", [test, yes, rest @ ..]) if rest.len() < 2 => {
                return if !self.value(test)?.is_empty() {
                    self.value(yes)
                } else {
                    rest.first().map_or(Ok(Empty), |no| self.value(no))
                };
            }
            ("ifs", _) => {
                for pair in given.chunks(2) {
                    match pair {
                        [test, value] if !self.value(test)?.is_empty() => return self.value(value),
                        [other] => return self.value(other),
                        _ => {}
                    }
                }
                return Ok(Empty);
            }
            ("let" | "lets", [pairs @ .., last]) if pairs.len() % 2 == 0 => {
                let before = self.names.len();
                for pair in pairs.chunks(2) {
                    let Node::Name(name) = &pair[0] else { return Err("let wants a name first".into()) };
                    let value = self.value(&pair[1])?;
                    self.names.push((name.clone(), value));
                }
                let value = self.value(last);
                self.names.truncate(before);
                return value;
            }
            ("map", _) => return Ok(List(self.each(given)?.into_iter().map(|(_, value)| value).collect())),
            ("filter" | "find" | "some" | "every" | "findIndex", _) => {
                let all = self.each(given)?;
                let fits = |pair: &&(Val, Val)| !pair.1.is_empty();
                return Ok(match name {
                    "filter" => List(all.iter().filter(fits).map(|pair| pair.0.clone()).collect()),
                    "find" => all.iter().find(fits).map_or(Empty, |pair| pair.0.clone()),
                    "some" => Bool(all.iter().any(|pair| !pair.1.is_empty())),
                    "every" => Bool(all.iter().all(|pair| !pair.1.is_empty())),
                    _ => Number(all.iter().position(|pair| !pair.1.is_empty()).map_or(-1.0, |i| i as f64)),
                });
            }
            _ => {}
        }
        let given: Vec<Val> = given.iter().map(|node| self.value(node)).collect::<Result<_, _>>()?;
        plain_call(name, &given)
    }
}

fn numbers(given: &[Val]) -> Result<Vec<f64>, String> {
    let all = given.iter().cloned().flat_map(Val::flat);
    all.map(|value| need(&value)).collect()
}

/// A length of time in minutes, or in months.
fn unit(name: &str) -> Result<(i64, bool), String> {
    Ok(match name.trim_end_matches('s') {
        "minute" => (1, false),
        "hour" => (60, false),
        "day" => (1440, false),
        "week" => (10_080, false),
        "month" => (1, true),
        "quarter" => (3, true),
        "year" => (12, true),
        _ => return Err(format!("\"{name}\" is not a unit: use days, weeks, months, years, hours or minutes")),
    })
}

fn add_time(date: &Val, count: f64, name: &str) -> Answer {
    let Date(day, minute) = start(date) else {
        return if date.is_empty() { Ok(Empty) } else { Err("This is not a date".into()) };
    };
    let (size, months) = unit(name)?;
    let count = count.trunc() as i64;
    if !months {
        let total = count.checked_mul(size).ok_or("This date is too far away")?;
        return from_minutes(minutes(date).unwrap_or(0).saturating_add(total), minute.is_some() || size < 1440);
    }
    let at = i64::from(day / 10_000) * 12 + i64::from(day / 100 % 100) - 1;
    let at = at.saturating_add(count.saturating_mul(size));
    let year = i32::try_from(at.div_euclid(12)).ok().filter(|year| (1..=9999).contains(year));
    let (year, month) = (year.ok_or("This date is too far away")?, at.rem_euclid(12) as i32 + 1);
    let last = (day % 100).min(clock::days_in_month(year, month));
    Ok(Date(year * 10_000 + month * 100 + last, *minute))
}

fn between(a: &Val, b: &Val, name: &str) -> Answer {
    let (Date(day_a, minute_a), Date(day_b, minute_b)) = (start(a), start(b)) else { return Ok(Empty) };
    let (size, months) = unit(name)?;
    if !months {
        let apart = minutes(a).unwrap_or(0) - minutes(b).unwrap_or(0);
        return Ok(Number((apart / size) as f64));
    }
    let count = |day: &i32| i64::from(day / 10_000) * 12 + i64::from(day / 100 % 100);
    let mut apart = count(day_a) - count(day_b);
    let rest = (day_a % 100, minute_a.unwrap_or(0)).cmp(&(day_b % 100, minute_b.unwrap_or(0)));
    // A month that is not full does not count.
    if apart > 0 && rest.is_lt() {
        apart -= 1;
    } else if apart < 0 && rest.is_gt() {
        apart += 1;
    }
    Ok(Number((apart / size) as f64))
}

/// The letters that Notion uses: `formatDate(now(), "MMMM D, YYYY")`.
pub fn format_when(value: &Val, form: &str) -> String {
    let Date(day, minute) = value else { return String::new() };
    let (year, month, date) = (day / 10_000, day / 100 % 100, day % 100);
    let minute = minute.unwrap_or(0);
    let (hour, minute) = (minute / 60, minute % 60);
    let month_name = clock::MONTHS[(month - 1).clamp(0, 11) as usize];
    let week_day = DAYS[clock::weekday(*day) as usize];
    let twelve = if hour % 12 == 0 { 12 } else { hour % 12 };
    let mut out = String::new();
    let mut rest = form;
    while let Some(first) = rest.chars().next() {
        if first == '[' && let Some(end) = rest.find(']') {
            out.push_str(&rest[1..end]);
            rest = &rest[end + 1..];
            continue;
        }
        let count = rest.chars().take_while(|c| *c == first).count();
        let known = match (first, count) {
            ('Y', 4) | ('y', 4) => format!("{year:04}"),
            ('Y', 2) | ('y', 2) => format!("{:02}", year % 100),
            ('M', 4) => month_name.to_string(),
            ('M', 3) => month_name[..3].to_string(),
            ('M', 2) => format!("{month:02}"),
            ('M', 1) => month.to_string(),
            ('D', 2) => format!("{date:02}"),
            ('D', 1) => date.to_string(),
            ('d', 4) => week_day.to_string(),
            ('d', 3) => week_day[..3].to_string(),
            ('H', 2) => format!("{hour:02}"),
            ('H', 1) => hour.to_string(),
            ('h', 2) => format!("{twelve:02}"),
            ('h', 1) => twelve.to_string(),
            ('m', 2) => format!("{minute:02}"),
            ('m', 1) => minute.to_string(),
            ('A', 1) => if hour < 12 { "AM" } else { "PM" }.to_string(),
            ('a', 1) => if hour < 12 { "am" } else { "pm" }.to_string(),
            _ => rest[..count * first.len_utf8()].to_string(),
        };
        out.push_str(&known);
        rest = &rest[count * first.len_utf8()..];
    }
    out
}

pub const DAYS: [&str; 7] =
    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

fn plain_call(name: &str, given: &[Val]) -> Answer {
    let first = given.first().cloned().unwrap_or(Empty);
    let text = |i: usize| given.get(i).map(Val::show).unwrap_or_default();
    let number = |i: usize| given.get(i).map_or(Ok(0.0), need);
    let has = |least: usize| {
        if given.len() < least { Err(format!("{name} needs {least} value{}", if least == 1 { "" } else { "s" })) } else { Ok(()) }
    };
    Ok(match name {
        "now" => {
            let (day, minute) = clock::day_and_minute(clock::now());
            Date(day, Some(minute))
        }
        "today" => Date(clock::today(), None),
        "empty" => Bool(first.is_empty()),
        "not" => Bool(first.is_empty()),
        "and" => Bool(given.iter().all(|value| !value.is_empty())),
        "or" => Bool(given.iter().any(|value| !value.is_empty())),
        "equal" => Bool(same(&first, given.get(1).unwrap_or(&Empty))),
        "unequal" => Bool(!same(&first, given.get(1).unwrap_or(&Empty))),
        "format" | "toString" => Text(first.show()),
        "toNumber" => first.number().map_or(Empty, Number),
        // ---- numbers ----
        "add" => Number(number(0)? + number(1)?),
        "subtract" => Number(number(0)? - number(1)?),
        "multiply" => Number(number(0)? * number(1)?),
        "divide" if number(1)? == 0.0 => Empty,
        "divide" => Number(number(0)? / number(1)?),
        "mod" if number(1)? == 0.0 => Empty,
        "mod" => Number(number(0)? % number(1)?),
        "pow" => Number(number(0)?.powf(number(1)?)),
        "abs" => Number(number(0)?.abs()),
        "round" => {
            let by = 10f64.powi(number(1)?.clamp(-15.0, 15.0) as i32);
            Number((number(0)? * by).round() / by)
        }
        "floor" => Number(number(0)?.floor()),
        "ceil" => Number(number(0)?.ceil()),
        "sqrt" if number(0)? < 0.0 => Empty,
        "sqrt" => Number(number(0)?.sqrt()),
        "cbrt" => Number(number(0)?.cbrt()),
        "exp" => Number(number(0)?.exp()),
        "ln" | "log10" | "log2" if number(0)? <= 0.0 => Empty,
        "ln" => Number(number(0)?.ln()),
        "log10" => Number(number(0)?.log10()),
        "log2" => Number(number(0)?.log2()),
        "sign" => Number(if number(0)? == 0.0 { 0.0 } else { number(0)?.signum() }),
        "pi" => Number(std::f64::consts::PI),
        "e" => Number(std::f64::consts::E),
        "sum" | "min" | "max" | "mean" | "median" => {
            let mut all = numbers(given)?;
            if all.is_empty() {
                return Ok(if name == "sum" { Number(0.0) } else { Empty });
            }
            all.sort_by(f64::total_cmp);
            let count = all.len();
            Number(match name {
                "min" => all[0],
                "max" => all[count - 1],
                "sum" => all.iter().sum(),
                "mean" => all.iter().sum::<f64>() / count as f64,
                _ => f64::midpoint(all[(count - 1) / 2], all[count / 2]),
            })
        }
        // ---- text ----
        "concat" if given.iter().any(|value| matches!(value, List(_))) => {
            List(given.iter().cloned().flat_map(Val::flat).collect())
        }
        "concat" => Text(given.iter().map(Val::show).collect()),
        "length" => Number(match &first {
            List(items) => items.len(),
            Empty => 0,
            other => other.show().chars().count(),
        } as f64),
        "lower" => Text(text(0).to_lowercase()),
        "upper" => Text(text(0).to_uppercase()),
        "trim" => Text(text(0).trim().to_string()),
        "contains" | "includes" | "test" => Bool(match &first {
            List(items) => items.iter().any(|item| same(item, given.get(1).unwrap_or(&Empty))),
            other => other.show().contains(&text(1)),
        }),
        "startsWith" => Bool(text(0).starts_with(&text(1))),
        "endsWith" => Bool(text(0).ends_with(&text(1))),
        "replace" => Text(text(0).replacen(&text(1), &text(2), 1)),
        "replaceAll" => Text(text(0).replace(&text(1), &text(2))),
        "repeat" => {
            let count = number(1)?.clamp(0.0, 1000.0) as usize;
            Text(text(0).chars().take(10_000).collect::<String>().repeat(count.min(1000)).chars().take(10_000).collect())
        }
        "padStart" | "padEnd" => {
            let (word, fill) = (text(0), text(2));
            let missing = (number(1)?.clamp(0.0, 1000.0) as usize).saturating_sub(word.chars().count());
            let fill: String = if fill.is_empty() { " " } else { &fill }.chars().cycle().take(missing).collect();
            Text(if name == "padStart" { fill + &word } else { word + &fill })
        }
        "substring" | "slice" => {
            let end = if given.len() > 2 { number(2)? } else { f64::MAX };
            let start = number(1)?;
            let part = |count: usize| {
                let place = |n: f64| (if n < 0.0 { n + count as f64 } else { n }).clamp(0.0, count as f64) as usize;
                place(start)..place(end).max(place(start))
            };
            match first {
                List(items) => List(items[part(items.len())].to_vec()),
                other => {
                    let letters: Vec<char> = other.show().chars().collect();
                    Text(letters[part(letters.len())].iter().collect())
                }
            }
        }
        "split" => {
            let (word, by) = (text(0), text(1));
            let by = if by.is_empty() { "," } else { &by };
            List(word.split(by).map(|part| Text(part.to_string())).collect())
        }
        "link" => Text(text(0)),
        "style" | "unstyle" => first,
        // ---- lists ----
        "join" => {
            let all: Vec<String> = first.flat().iter().map(Val::show).collect();
            Text(all.join(&if given.len() > 1 { text(1) } else { ", ".into() }))
        }
        "at" => {
            let all = first.flat();
            let at = number(1)?;
            let at = if at < 0.0 { at + all.len() as f64 } else { at };
            if at < 0.0 { Empty } else { all.get(at as usize).cloned().unwrap_or(Empty) }
        }
        "first" => first.flat().into_iter().next().unwrap_or(Empty),
        "last" => first.flat().pop().unwrap_or(Empty),
        "reverse" => List(first.flat().into_iter().rev().collect()),
        "flat" => List(first.flat()),
        "sort" => {
            let mut all = first.flat();
            all.sort_by(|a, b| {
                let rank = |v: &Val| u8::from(matches!(v, Text(_)));
                rank(a).cmp(&rank(b)).then_with(|| compare(a, b))
            });
            List(all)
        }
        "unique" => {
            let mut all: Vec<Val> = Vec::new();
            for item in first.flat() {
                if !all.contains(&item) {
                    all.push(item);
                }
            }
            List(all)
        }
        // ---- dates ----
        "dateAdd" => {
            has(3)?;
            add_time(&first, number(1)?, &text(2))?
        }
        "dateSubtract" => {
            has(3)?;
            add_time(&first, -number(1)?, &text(2))?
        }
        "dateBetween" => {
            has(3)?;
            between(&first, &given[1], &text(2))?
        }
        "formatDate" => Text(format_when(start(&first), &if given.len() > 1 { text(1) } else { "MMMM D, YYYY".into() })),
        "parseDate" => read_when(&text(0)).unwrap_or(Empty),
        "timestamp" => minutes(&first).map_or(Empty, |m| Number(m as f64 * 60_000.0)),
        "dateStart" | "dateEnd" => {
            let all = first.flat();
            let one = if name == "dateStart" { all.first() } else { all.last() };
            one.cloned().unwrap_or(Empty)
        }
        "year" | "month" | "date" | "day" | "week" | "hour" | "minute" => {
            let day = first.flat().into_iter().next();
            let Some(Date(day, minute)) = day else { return Ok(Empty) };
            Number(f64::from(match name {
                "year" => day / 10_000,
                "month" => day / 100 % 100,
                "date" => day % 100,
                // 1 is Monday and 7 Sunday, as in Notion.
                "day" => clock::weekday(day) + 1,
                "week" => clock::week_number(day),
                "hour" => minute.unwrap_or(0) / 60,
                _ => minute.unwrap_or(0) % 60,
            }))
        }
        _ => return Err(format!("There is no function \"{name}\"")),
    })
}

/// `2026-12-26`, also with a time after a space or a T.
pub fn read_when(text: &str) -> Option<Val> {
    let text = text.trim();
    let (day, time) = text.split_once([' ', 'T']).unwrap_or((text, ""));
    let day = super::parse_date(day)?;
    if time.is_empty() { Some(Date(day, None)) } else { Some(Date(day, Some(super::parse_time(time)?))) }
}
