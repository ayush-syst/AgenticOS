use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// All money is whole paise. 100 paise = ₹1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Payment {
    pub merchant: String,
    pub item: String,
    pub why: String,
    pub amount: i64,
    pub task: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub per_payment: i64,
    pub per_task: i64,
    pub per_day: i64,
    pub per_merchant_day: i64,
    /// At or below this, a known shop is paid without asking. 0 means always ask.
    pub ask_above: i64,
    /// Lower-case shop names.
    pub merchants: BTreeSet<String>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            per_payment: 500_00,
            per_task: 600_00,
            per_day: 1000_00,
            per_merchant_day: 800_00,
            ask_above: 0,
            merchants: BTreeSet::new(),
        }
    }
}

/// What was already spent, and what is left.
#[derive(Debug, Clone, Default)]
pub struct Spent {
    pub balance: i64,
    pub frozen: bool,
    pub task: i64,
    pub day: i64,
    pub merchant_day: i64,
}

/// Hard limits. A "yes" from the user does not lift them.
pub fn check_spend(l: &Limits, s: &Spent, amount: i64) -> Result<(), String> {
    let over = |name: &str, used: i64, max: i64| {
        if used.saturating_add(amount) > max {
            Err(format!("{} is over your limit of {} {name}.", rupees(used.saturating_add(amount)), rupees(max)))
        } else {
            Ok(())
        }
    };
    if s.frozen {
        return Err("The wallet is frozen. No payment can go out until you unfreeze it.".into());
    }
    if amount <= 0 {
        return Err("The amount must be more than zero.".into());
    }
    over("for one payment", 0, l.per_payment)?;
    over("for one task", s.task, l.per_task)?;
    over("for one day", s.day, l.per_day)?;
    over("for one shop in a day", s.merchant_day, l.per_merchant_day)?;
    if amount > s.balance {
        return Err(format!("The wallet has only {}.", rupees(s.balance)));
    }
    Ok(())
}

/// 123450 -> "₹1,234.50"
pub fn rupees(paise: i64) -> String {
    let (whole, part) = (paise.unsigned_abs() / 100, paise.unsigned_abs() % 100);
    let digits = whole.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    let sign = if paise < 0 { "-" } else { "" };
    if part == 0 { format!("{sign}₹{out}") } else { format!("{sign}₹{out}.{part:02}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_limit_holds_at_its_edge() {
        let l = Limits::default();
        let rich = Spent { balance: i64::MAX, ..Default::default() };
        assert!(check_spend(&l, &rich, l.per_payment).is_ok());
        assert!(check_spend(&l, &rich, l.per_payment + 1).is_err());
        assert!(check_spend(&l, &rich, 0).is_err());
        assert!(check_spend(&l, &rich, -5).is_err());
        assert!(check_spend(&l, &rich, i64::MAX).is_err());
        let used = |f: fn(&mut Spent, i64), max: i64| {
            let mut s = rich.clone();
            f(&mut s, max - 100);
            assert!(check_spend(&l, &s, 100).is_ok());
            assert!(check_spend(&l, &s, 101).is_err());
        };
        used(|s, v| s.task = v, l.per_task);
        used(|s, v| s.day = v, l.per_day);
        used(|s, v| s.merchant_day = v, l.per_merchant_day);
        assert!(check_spend(&l, &Spent { balance: 99, ..Default::default() }, 100).is_err());
        assert!(check_spend(&l, &Spent { frozen: true, ..rich }, 1).unwrap_err().contains("frozen"));
    }

    #[test]
    fn money_text() {
        assert_eq!(rupees(4900), "₹49");
        assert_eq!(rupees(123450), "₹1,234.50");
        assert_eq!(rupees(100_000_000), "₹1,000,000");
        assert_eq!(rupees(-5), "-₹0.05");
    }
}
