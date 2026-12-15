//! Versions and dependency requirements.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Comparable key parsed from a version string such as `5.2.37` or `1.0.0-rc1`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct VersionKey {
    pub parts: Vec<u64>,
    /// Pre-release tag; `None` sorts after any pre-release (1.0 > 1.0-rc1).
    pub pre: Option<String>,
}

impl VersionKey {
    pub fn parse(version: &str) -> Self {
        let version = version.trim().trim_start_matches('v');
        let (core, pre) = match version.find(['-', '+', '~']) {
            Some(i) => (&version[..i], Some(version[i + 1..].to_string())),
            None => (version, None),
        };
        let parts = core
            .split('.')
            .map(|p| {
                let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse::<u64>().unwrap_or(0)
            })
            .collect();
        Self { parts, pre: pre.filter(|p| !p.is_empty()) }
    }
}

impl fmt::Display for VersionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<String> = self.parts.iter().map(|p| p.to_string()).collect();
        write!(f, "{}", parts.join("."))?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

impl Ord for VersionKey {
    fn cmp(&self, other: &Self) -> Ordering {
        let len = self.parts.len().max(other.parts.len());
        for i in 0..len {
            let a = self.parts.get(i).copied().unwrap_or(0);
            let b = other.parts.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                Ordering::Equal => {}
                ord => return ord,
            }
        }
        match (&self.pre, &other.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for VersionKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepOp {
    Any,
    Exact,
    Greater,
    GreaterEq,
    Less,
    LessEq,
    Caret,
    Tilde,
}

impl DepOp {
    fn symbol(self) -> &'static str {
        match self {
            DepOp::Any => "",
            DepOp::Exact => "=",
            DepOp::Greater => ">",
            DepOp::GreaterEq => ">=",
            DepOp::Less => "<",
            DepOp::LessEq => "<=",
            DepOp::Caret => "^",
            DepOp::Tilde => "~",
        }
    }
}

/// A dependency requirement such as `bash>=5.2` or `libreadline`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DepReq {
    pub name: String,
    pub op: DepOp,
    pub version: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("неверное требование зависимости {0:?}")]
pub struct DepReqError(pub String);

impl DepReq {
    pub fn any(name: impl Into<String>) -> Self {
        Self { name: name.into(), op: DepOp::Any, version: None }
    }

    pub fn parse(input: &str) -> Result<Self, DepReqError> {
        let mut s = input.trim();
        if s.is_empty() {
            return Err(DepReqError(input.into()));
        }
        // Strip optional surrounding parentheses: "foo (>= 1.0)".
        let stripped = s.trim_start_matches('(').trim_end_matches(')').trim();
        // Parentheses may only wrap the version spec after the name.
        let candidate = if let Some(pos) = stripped.find('(') {
            let name = stripped[..pos].trim();
            let rest = stripped[pos + 1..].trim_end_matches(')').trim();
            format!("{name}{rest}")
        } else {
            stripped.to_string()
        };
        s = candidate.trim();
        let op_pos = s.find(['>', '<', '=', '^', '~']);
        let (name, op_part, ver_part) = match op_pos {
            Some(i) => {
                let rest = &s[i..];
                let (op_len, op) = if rest.starts_with(">=") {
                    (2, DepOp::GreaterEq)
                } else if rest.starts_with("<=") {
                    (2, DepOp::LessEq)
                } else if rest.starts_with("==") {
                    (2, DepOp::Exact)
                } else if rest.starts_with('>') {
                    (1, DepOp::Greater)
                } else if rest.starts_with('<') {
                    (1, DepOp::Less)
                } else if rest.starts_with('=') {
                    (1, DepOp::Exact)
                } else if rest.starts_with('^') {
                    (1, DepOp::Caret)
                } else if rest.starts_with('~') {
                    (1, DepOp::Tilde)
                } else {
                    return Err(DepReqError(input.into()));
                };
                (s[..i].trim(), &rest[..op_len], rest[op_len..].trim())
            }
            None => (s, "", ""),
        };
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
        {
            return Err(DepReqError(input.into()));
        }
        if op_part.is_empty() {
            return Ok(Self::any(name));
        }
        if ver_part.is_empty() || ver_part.contains(char::is_whitespace) {
            return Err(DepReqError(input.into()));
        }
        let op = match op_part {
            ">=" => DepOp::GreaterEq,
            "<=" => DepOp::LessEq,
            ">" => DepOp::Greater,
            "<" => DepOp::Less,
            "=" | "==" => DepOp::Exact,
            "^" => DepOp::Caret,
            "~" => DepOp::Tilde,
            _ => return Err(DepReqError(input.into())),
        };
        Ok(Self { name: name.to_string(), op, version: Some(ver_part.to_string()) })
    }

    pub fn matches(&self, version: &str) -> bool {
        let Some(req) = &self.version else { return true };
        if self.op == DepOp::Exact {
            if version.trim() == req.trim() {
                return true;
            }
        }
        let v = VersionKey::parse(version);
        let r = VersionKey::parse(req);
        match self.op {
            DepOp::Any => true,
            DepOp::Exact => v == r,
            DepOp::Greater => v > r,
            DepOp::GreaterEq => v >= r,
            DepOp::Less => v < r,
            DepOp::LessEq => v <= r,
            DepOp::Caret => {
                let lower_ok = v >= r;
                let upper = match r.parts.as_slice() {
                    [0, 0, _] | [0, 0] => bump_at(&r, 2),
                    [0, minor, _] | [0, minor] => bump_at(&r, 1),
                    _ => bump_at(&r, 0),
                };
                lower_ok && v < upper
            }
            DepOp::Tilde => {
                let upper = match r.parts.len() {
                    0 | 1 => bump_at(&r, 0),
                    _ => bump_at(&r, 1),
                };
                v >= r && v < upper
            }
        }
    }
}

fn bump_at(key: &VersionKey, idx: usize) -> VersionKey {
    let mut parts = key.parts.clone();
    while parts.len() <= idx {
        parts.push(0);
    }
    // Increment at idx and truncate everything below it (but keep enough zeros
    // so 1.2 -> 1.3 and 1.2.3 -> 1.3.0 both compare correctly).
    parts[idx] += 1;
    for p in parts.iter_mut().skip(idx + 1) {
        *p = 0;
    }
    VersionKey { parts, pre: None }
}

impl fmt::Display for DepReq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.name, self.op.symbol())?;
        if let Some(v) = &self.version {
            write!(f, "{v}")?;
        }
        Ok(())
    }
}

impl FromStr for DepReq {
    type Err = DepReqError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for DepReq {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for DepReq {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(serde::de::Error::custom)
    }
}

/// A conjunction of constraints matched against a package version.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ReqSet {
    pub constraints: Vec<DepReq>,
    pub negated: bool,
}

impl ReqSet {
    pub fn any() -> Self {
        Self { constraints: vec![], negated: false }
    }

    pub fn single(req: DepReq) -> Self {
        Self { constraints: vec![req], negated: false }
    }

    pub fn exact(name: &str, version: &str) -> Self {
        Self::single(DepReq {
            name: name.to_string(),
            op: DepOp::Exact,
            version: Some(version.to_string()),
        })
    }

    pub fn complement(mut self) -> Self {
        self.negated = !self.negated;
        self
    }

    pub fn matches(&self, version: &str) -> bool {
        let all = self.constraints.iter().all(|c| c.matches(version));
        if self.negated { !all } else { all }
    }
}

impl fmt::Display for ReqSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negated {
            write!(f, "not (")?;
        }
        if self.constraints.is_empty() {
            write!(f, "*any*")?;
        } else {
            for (i, c) in self.constraints.iter().enumerate() {
                if i > 0 {
                    write!(f, ", ")?;
                }
                write!(f, "{c}")?;
            }
        }
        if self.negated {
            write!(f, ")")?;
        }
        Ok(())
    }
}

/// Solvable record stored in resolvo's pool.
#[derive(Clone, Debug)]
pub struct SolvableData {
    pub meta_idx: usize,
    pub raw_version: String,
    pub display: String,
}

impl fmt::Display for SolvableData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display)
    }
}

impl resolvo::utils::VersionSet for ReqSet {
    type V = SolvableData;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_ordering() {
        assert!(VersionKey::parse("1.10") > VersionKey::parse("1.9"));
        assert!(VersionKey::parse("1.0") > VersionKey::parse("1.0-rc1"));
        assert_eq!(VersionKey::parse("1.0").cmp(&VersionKey::parse("1.0.0")), Ordering::Equal);
        assert!(VersionKey::parse("2.0") > VersionKey::parse("1.99.99"));
        assert!(VersionKey::parse("0.1.0") < VersionKey::parse("0.2.0"));
    }

    #[test]
    fn parses_requirements() {
        let r = DepReq::parse("bash>=5.2").unwrap();
        assert_eq!(r.name, "bash");
        assert_eq!(r.op, DepOp::GreaterEq);
        assert_eq!(r.version.as_deref(), Some("5.2"));
        assert_eq!(r.to_string(), "bash>=5.2");
        let r = DepReq::parse("libreadline (>= 8.2)").unwrap();
        assert_eq!(r.name, "libreadline");
        assert_eq!(r.op, DepOp::GreaterEq);
        assert_eq!(r.version.as_deref(), Some("8.2"));
        let r = DepReq::parse("zlib").unwrap();
        assert_eq!(r.op, DepOp::Any);
        assert_eq!(r.to_string(), "zlib");
        assert!(DepReq::parse("foo>=").is_err());
        assert!(DepReq::parse(">=1.0").is_err());
        assert!(DepReq::parse("bad name>=1").is_err());
    }

    #[test]
    fn matches_operators() {
        assert!(DepReq::parse("bash>=5.2").unwrap().matches("5.2.37"));
        assert!(!DepReq::parse("bash>=5.3").unwrap().matches("5.2.37"));
        assert!(DepReq::parse("bash=5.2.37").unwrap().matches("5.2.37"));
        assert!(!DepReq::parse("bash=5.2").unwrap().matches("5.2.0"));
        assert!(DepReq::parse("bash^5.2").unwrap().matches("5.9.0"));
        assert!(!DepReq::parse("bash^5.2").unwrap().matches("6.0.0"));
        assert!(DepReq::parse("pkg^0.2.3").unwrap().matches("0.2.9"));
        assert!(!DepReq::parse("pkg^0.2.3").unwrap().matches("0.3.0"));
        assert!(DepReq::parse("pkg~1.2.3").unwrap().matches("1.2.9"));
        assert!(!DepReq::parse("pkg~1.2.3").unwrap().matches("1.3.0"));
        assert!(ReqSet::complement(ReqSet::exact("a", "1.0")).matches("1.1"));
        assert!(!ReqSet::complement(ReqSet::exact("a", "1.0")).matches("1.0"));
    }
}
