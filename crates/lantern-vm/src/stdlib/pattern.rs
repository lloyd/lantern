//! The Lua pattern matcher: a backtracking matcher over bytes with captures,
//! `%b`, `%f` and back-references. Every step is counted so the caller can
//! charge fuel, and recursion is bounded, so no pattern can stall the host.

pub const MAX_CAPTURES: usize = 32;
const MAX_DEPTH: u32 = 200;
const CAP_UNFINISHED: isize = -1;
const CAP_POSITION: isize = -2;
pub const SPECIALS: &[u8] = b"^$*+?.([%-";

#[derive(Debug)]
pub enum PatErr {
    Msg(String),
    /// The step budget ran out.
    Fuel,
}

type R<T> = Result<T, PatErr>;

fn err<T>(m: &str) -> R<T> {
    Err(PatErr::Msg(m.to_string()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    /// Byte range of the subject.
    Str(usize, usize),
    /// A position capture `()`: 1-based.
    Pos(usize),
}

pub struct Matcher<'a> {
    src: &'a [u8],
    pat: &'a [u8],
    level: usize,
    capture: [(usize, isize); MAX_CAPTURES],
    depth: u32,
    pub steps: u64,
    budget: u64,
}

impl<'a> Matcher<'a> {
    pub fn new(src: &'a [u8], pat: &'a [u8], budget: u64) -> Self {
        Matcher { src, pat, level: 0, capture: [(0, 0); MAX_CAPTURES], depth: MAX_DEPTH, steps: 0, budget }
    }

    /// Tries the pattern (starting at pattern offset `p`) at subject offset `s`.
    pub fn try_at(&mut self, s: usize, p: usize) -> R<Option<usize>> {
        self.level = 0;
        self.depth = MAX_DEPTH;
        self.do_match(s, p)
    }

    #[inline]
    fn step(&mut self, n: u64) -> R<()> {
        self.steps += n;
        if self.steps > self.budget {
            return Err(PatErr::Fuel);
        }
        Ok(())
    }

    fn class_end(&self, mut p: usize) -> R<usize> {
        let pat = self.pat;
        let c = pat[p];
        p += 1;
        if c == b'%' {
            if p >= pat.len() {
                return err("malformed pattern (ends with '%')");
            }
            return Ok(p + 1);
        }
        if c == b'[' {
            if pat.get(p) == Some(&b'^') {
                p += 1;
            }
            loop {
                if p >= pat.len() {
                    return err("malformed pattern (missing ']')");
                }
                let c = pat[p];
                p += 1;
                if c == b'%' && p < pat.len() {
                    p += 1;
                }
                if pat.get(p) == Some(&b']') {
                    break;
                }
            }
            return Ok(p + 1);
        }
        Ok(p)
    }

    fn bracket(&self, c: u8, mut p: usize, ec: usize) -> bool {
        let pat = self.pat;
        let mut sig = true;
        if pat[p + 1] == b'^' {
            sig = false;
            p += 1;
        }
        loop {
            p += 1;
            if p >= ec {
                break;
            }
            if pat[p] == b'%' {
                p += 1;
                if match_class(c, pat[p]) {
                    return sig;
                }
            } else if pat[p + 1] == b'-' && p + 2 < ec {
                p += 2;
                if pat[p - 2] <= c && c <= pat[p] {
                    return sig;
                }
            } else if pat[p] == c {
                return sig;
            }
        }
        !sig
    }

    #[inline]
    fn single(&self, s: usize, p: usize, ep: usize) -> bool {
        if s >= self.src.len() {
            return false;
        }
        let c = self.src[s];
        match self.pat[p] {
            b'.' => true,
            b'%' => match_class(c, self.pat[p + 1]),
            b'[' => self.bracket(c, p, ep - 1),
            pc => pc == c,
        }
    }

    fn do_match(&mut self, s: usize, p: usize) -> R<Option<usize>> {
        if self.depth == 0 {
            return err("pattern too complex");
        }
        self.depth -= 1;
        let r = self.match_body(s, p);
        self.depth += 1;
        r
    }

    fn match_body(&mut self, mut s: usize, mut p: usize) -> R<Option<usize>> {
        let plen = self.pat.len();
        loop {
            self.step(1)?;
            if p == plen {
                return Ok(Some(s));
            }
            match self.pat[p] {
                b'(' => {
                    return if self.pat.get(p + 1) == Some(&b')') {
                        self.start_capture(s, p + 2, CAP_POSITION)
                    } else {
                        self.start_capture(s, p + 1, CAP_UNFINISHED)
                    };
                }
                b')' => return self.end_capture(s, p + 1),
                b'$' if p + 1 == plen => return Ok((s == self.src.len()).then_some(s)),
                b'%' if self.pat.get(p + 1) == Some(&b'b') => match self.match_balance(s, p + 2)? {
                    Some(ns) => {
                        s = ns;
                        p += 4;
                        continue;
                    }
                    None => return Ok(None),
                },
                b'%' if self.pat.get(p + 1) == Some(&b'f') => {
                    p += 2;
                    if self.pat.get(p) != Some(&b'[') {
                        return err("missing '[' after '%f' in pattern");
                    }
                    let ep = self.class_end(p)?;
                    let prev = if s == 0 { 0 } else { self.src[s - 1] };
                    let cur = self.src.get(s).copied().unwrap_or(0);
                    if !self.bracket(prev, p, ep - 1) && self.bracket(cur, p, ep - 1) {
                        p = ep;
                        continue;
                    }
                    return Ok(None);
                }
                b'%' if self.pat.get(p + 1).is_some_and(u8::is_ascii_digit) => match self.match_capture(s, self.pat[p + 1])? {
                    Some(ns) => {
                        s = ns;
                        p += 2;
                        continue;
                    }
                    None => return Ok(None),
                },
                _ => {}
            }
            let ep = self.class_end(p)?;
            let q = self.pat.get(ep).copied();
            if !self.single(s, p, ep) {
                if matches!(q, Some(b'*' | b'?' | b'-')) {
                    p = ep + 1;
                    continue;
                }
                return Ok(None);
            }
            match q {
                Some(b'?') => {
                    if let Some(r) = self.do_match(s + 1, ep + 1)? {
                        return Ok(Some(r));
                    }
                    p = ep + 1;
                }
                Some(b'+') => return self.max_expand(s + 1, p, ep),
                Some(b'*') => return self.max_expand(s, p, ep),
                Some(b'-') => return self.min_expand(s, p, ep),
                _ => {
                    s += 1;
                    p = ep;
                }
            }
        }
    }

    fn max_expand(&mut self, s: usize, p: usize, ep: usize) -> R<Option<usize>> {
        let mut i = 0;
        while self.single(s + i, p, ep) {
            i += 1;
        }
        self.step(i as u64)?;
        loop {
            if let Some(r) = self.do_match(s + i, ep + 1)? {
                return Ok(Some(r));
            }
            if i == 0 {
                return Ok(None);
            }
            i -= 1;
        }
    }

    fn min_expand(&mut self, mut s: usize, p: usize, ep: usize) -> R<Option<usize>> {
        loop {
            if let Some(r) = self.do_match(s, ep + 1)? {
                return Ok(Some(r));
            }
            if self.single(s, p, ep) {
                s += 1;
            } else {
                return Ok(None);
            }
        }
    }

    fn start_capture(&mut self, s: usize, p: usize, what: isize) -> R<Option<usize>> {
        if self.level >= MAX_CAPTURES {
            return err("too many captures");
        }
        self.capture[self.level] = (s, what);
        self.level += 1;
        let r = self.do_match(s, p)?;
        if r.is_none() {
            self.level -= 1;
        }
        Ok(r)
    }

    fn end_capture(&mut self, s: usize, p: usize) -> R<Option<usize>> {
        let Some(l) = (0..self.level).rev().find(|&l| self.capture[l].1 == CAP_UNFINISHED) else {
            return err("invalid pattern capture");
        };
        self.capture[l].1 = (s - self.capture[l].0) as isize;
        let r = self.do_match(s, p)?;
        if r.is_none() {
            self.capture[l].1 = CAP_UNFINISHED;
        }
        Ok(r)
    }

    fn match_balance(&mut self, s: usize, p: usize) -> R<Option<usize>> {
        if p + 1 >= self.pat.len() {
            return err("malformed pattern (missing arguments to '%b')");
        }
        if s >= self.src.len() || self.src[s] != self.pat[p] {
            return Ok(None);
        }
        let (b, e) = (self.pat[p], self.pat[p + 1]);
        let mut cont = 1;
        let mut i = s + 1;
        while i < self.src.len() {
            let c = self.src[i];
            if c == e {
                cont -= 1;
                if cont == 0 {
                    self.step((i - s) as u64)?;
                    return Ok(Some(i + 1));
                }
            } else if c == b {
                cont += 1;
            }
            i += 1;
        }
        self.step((i - s) as u64)?;
        Ok(None)
    }

    fn match_capture(&mut self, s: usize, d: u8) -> R<Option<usize>> {
        let l = (d as usize).wrapping_sub(b'1' as usize);
        if l >= self.level || self.capture[l].1 == CAP_UNFINISHED {
            return err(&format!("invalid capture index %{}", l.wrapping_add(1)));
        }
        let (init, len) = self.capture[l];
        let len = len.max(0) as usize;
        if self.src.len() - s >= len && self.src[init..init + len] == self.src[s..s + len] {
            self.step(len as u64)?;
            Ok(Some(s + len))
        } else {
            Ok(None)
        }
    }

    /// Number of captures the last successful match recorded.
    pub fn level(&self) -> usize {
        self.level
    }

    /// Capture `i` of the last match `s..e` (the whole match when there are none).
    pub fn capture(&self, i: usize, s: usize, e: usize) -> R<Cap> {
        if i >= self.level {
            if i != 0 {
                return err(&format!("invalid capture index %{}", i + 1));
            }
            return Ok(Cap::Str(s, e));
        }
        let (init, len) = self.capture[i];
        match len {
            CAP_UNFINISHED => err("unfinished capture"),
            CAP_POSITION => Ok(Cap::Pos(init + 1)),
            l => Ok(Cap::Str(init, init + l as usize)),
        }
    }

    /// All captures of the last match, or the whole match when there are none
    /// and `whole` is set.
    pub fn captures(&self, s: usize, e: usize, whole: bool) -> R<Vec<Cap>> {
        let n = if self.level == 0 && whole { 1 } else { self.level };
        (0..n).map(|i| self.capture(i, s, e)).collect()
    }
}

pub fn match_class(c: u8, cl: u8) -> bool {
    let r = match cl.to_ascii_lowercase() {
        b'a' => c.is_ascii_alphabetic(),
        b'c' => c < 32 || c == 127,
        b'd' => c.is_ascii_digit(),
        b'g' => c.is_ascii_graphic(),
        b'l' => c.is_ascii_lowercase(),
        b'p' => c.is_ascii_punctuation(),
        b's' => matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c),
        b'u' => c.is_ascii_uppercase(),
        b'w' => c.is_ascii_alphanumeric(),
        b'x' => c.is_ascii_hexdigit(),
        _ => return cl == c,
    };
    if cl.is_ascii_uppercase() {
        !r
    } else {
        r
    }
}

/// Plain substring search from `init`.
pub fn find_plain(hay: &[u8], needle: &[u8], init: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(init);
    }
    if needle.len() > hay.len().saturating_sub(init) {
        return None;
    }
    let first = needle[0];
    let last_start = hay.len() - needle.len();
    let mut i = init;
    while i <= last_start {
        match hay[i..=last_start].iter().position(|&c| c == first) {
            None => return None,
            Some(off) => {
                i += off;
                if &hay[i..i + needle.len()] == needle {
                    return Some(i);
                }
                i += 1;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(s: &str, p: &str) -> Option<(usize, usize, Vec<Cap>)> {
        let (s, p) = (s.as_bytes(), p.as_bytes());
        let (anchor, p0) = if p.first() == Some(&b'^') { (true, 1) } else { (false, 0) };
        let mut m = Matcher::new(s, p, u64::MAX);
        let mut i = 0;
        loop {
            if let Some(e) = m.try_at(i, p0).unwrap() {
                return Some((i, e, m.captures(i, e, false).unwrap()));
            }
            i += 1;
            if anchor || i > s.len() {
                return None;
            }
        }
    }

    #[test]
    fn basics() {
        assert_eq!(find("hello world", "o w").map(|r| (r.0, r.1)), Some((4, 7)));
        assert_eq!(find("hello", "l+").map(|r| (r.0, r.1)), Some((2, 4)));
        assert_eq!(find("hello", "^h.-o$").map(|r| (r.0, r.1)), Some((0, 5)));
        assert_eq!(find("key = val", "(%w+)%s*=%s*(%w+)").unwrap().2, vec![Cap::Str(0, 3), Cap::Str(6, 9)]);
        assert_eq!(find("x(a(b)c)y", "%b()").map(|r| (r.0, r.1)), Some((1, 8)));
        assert_eq!(find("THE (quick) fox", "%f[%a]%a+").map(|r| (r.0, r.1)), Some((0, 3)));
        assert_eq!(find("abcabc", "(abc)%1").map(|r| (r.0, r.1)), Some((0, 6)));
        assert_eq!(find("abc", "()b()").unwrap().2, vec![Cap::Pos(2), Cap::Pos(3)]);
        assert_eq!(find("a]b", "[]]").map(|r| r.0), Some(1));
        assert_eq!(find("a-b", "[a%-]+").map(|r| r.1), Some(2));
        assert!(find("abc", "[z-a]").is_none());
    }

    #[test]
    fn errors_and_budget() {
        let mut m = Matcher::new(b"abc", b"%", u64::MAX);
        assert!(matches!(m.try_at(0, 0), Err(PatErr::Msg(s)) if s.contains("ends with '%'")));
        let mut m = Matcher::new(b"abc", b"[a", u64::MAX);
        assert!(matches!(m.try_at(0, 0), Err(PatErr::Msg(s)) if s.contains("missing ']'")));
        let subject = "a".repeat(30);
        let pat = "a?".repeat(30) + &"a".repeat(30);
        let mut m = Matcher::new(subject.as_bytes(), pat.as_bytes(), 100_000);
        assert!(matches!(m.try_at(0, 0), Err(PatErr::Fuel)));
        assert_eq!(find_plain(b"hello", b"ll", 0), Some(2));
        assert_eq!(find_plain(b"hello", b"", 9), Some(9));
    }
}
