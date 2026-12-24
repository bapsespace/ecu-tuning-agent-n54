//! Exact fractions on i128. Every operation returns `None` on overflow; nothing ever wraps.

use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rat {
    num: i128,
    den: i128, // always > 0, and the fraction is reduced
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

impl Rat {
    pub(crate) const ZERO: Rat = Rat { num: 0, den: 1 };

    pub(crate) fn new(num: i128, den: i128) -> Option<Rat> {
        if den == 0 {
            return None;
        }
        let g = gcd(num.unsigned_abs(), den.unsigned_abs());
        let g = i128::try_from(g).ok()?;
        let (mut n, mut d) = (num / g, den / g);
        if d < 0 {
            (n, d) = (n.checked_neg()?, d.checked_neg()?);
        }
        Some(Rat { num: n, den: d })
    }

    pub(crate) fn int(n: i64) -> Rat {
        Rat { num: n.into(), den: 1 }
    }

    /// A decimal as written: "0.81", "-3.5", "1e5". `None` if it is no number or does not fit.
    pub(crate) fn parse_decimal(text: &str) -> Option<Rat> {
        let t = text.trim();
        let (mantissa, exp) = match t.find(['e', 'E']) {
            Some(i) => (&t[..i], t[i + 1..].parse::<i32>().ok()?),
            None => (t, 0),
        };
        let (neg, digits) = match mantissa.as_bytes().first() {
            Some(b'-') => (true, &mantissa[1..]),
            Some(b'+') => (false, &mantissa[1..]),
            _ => (false, mantissa),
        };
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        if int.is_empty() && frac.is_empty() {
            return None;
        }
        let frac = frac.trim_end_matches('0');
        let mut n: i128 = 0;
        for c in int.chars().chain(frac.chars()) {
            n = n.checked_mul(10)?.checked_add(c.to_digit(10)?.into())?;
        }
        if n == 0 {
            return Some(Rat::ZERO);
        }
        let scale = exp.checked_sub(i32::try_from(frac.len()).ok()?)?;
        let power = 10i128.checked_pow(scale.unsigned_abs())?;
        let n = if neg { -n } else { n };
        if scale >= 0 {
            Rat::new(n.checked_mul(power)?, 1)
        } else {
            Rat::new(n, power)
        }
    }

    /// The exact value of the shortest decimal that reads back as `v` (so 0.81 is 81/100).
    pub(crate) fn from_f64(v: f64) -> Option<Rat> {
        v.is_finite().then(|| Rat::parse_decimal(&format!("{v:e}")))?
    }

    pub(crate) fn is_zero(self) -> bool {
        self.num == 0
    }

    pub(crate) fn add(self, o: Rat) -> Option<Rat> {
        let g = i128::try_from(gcd(self.den.unsigned_abs(), o.den.unsigned_abs())).ok()?;
        let left = self.num.checked_mul(o.den / g)?;
        let right = o.num.checked_mul(self.den / g)?;
        Rat::new(left.checked_add(right)?, self.den.checked_mul(o.den / g)?)
    }

    pub(crate) fn neg(self) -> Option<Rat> {
        Some(Rat {
            num: self.num.checked_neg()?,
            den: self.den,
        })
    }

    pub(crate) fn sub(self, o: Rat) -> Option<Rat> {
        self.add(o.neg()?)
    }

    pub(crate) fn mul(self, o: Rat) -> Option<Rat> {
        let a = Rat::new(self.num, o.den)?;
        let b = Rat::new(o.num, self.den)?;
        Rat::new(a.num.checked_mul(b.num)?, a.den.checked_mul(b.den)?)
    }

    pub(crate) fn div(self, o: Rat) -> Option<Rat> {
        self.mul(Rat::new(o.den, o.num)?)
    }

    pub(crate) fn abs(self) -> Option<Rat> {
        Some(Rat {
            num: self.num.checked_abs()?,
            den: self.den,
        })
    }

    pub(crate) fn cmp(self, o: Rat) -> Option<Ordering> {
        Some(self.sub(o)?.num.cmp(&0))
    }

    /// The nearest integer; an exact tie (n + 1/2) goes to the odd neighbour, as the real TunerPro does.
    pub(crate) fn round_tie_odd(self) -> Option<i128> {
        let below = self.num.div_euclid(self.den);
        let rest = self.num.rem_euclid(self.den);
        let up = below.checked_add(1)?;
        Some(match rest.cmp(&(self.den - rest)) {
            Ordering::Less => below,
            Ordering::Greater => up,
            Ordering::Equal if below % 2 != 0 => below,
            Ordering::Equal => up,
        })
    }

    pub(crate) fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// Short decimal for messages.
    pub(crate) fn show(self) -> String {
        let text = format!("{:.10}", self.to_f64());
        let text = text.trim_end_matches('0').trim_end_matches('.');
        if text.is_empty() || text == "-0" {
            "0".into()
        } else {
            text.into()
        }
    }
}
