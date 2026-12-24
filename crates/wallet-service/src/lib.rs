//! The wallet. TEST MONEY ONLY: nothing here can reach a bank, a card or a payment company.
//!
//! It checks freeze, balance and limits itself, inside its own lock, at the moment of paying.
//! It does not trust that the caller checked. Paying also needs a [`Permit`], which only the
//! policy engine can make.
use policy_engine::{Action, Limits, Payment, Permit, Spent, check_spend};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, MutexGuard};
use storage::Vault;

const START: i64 = 2000_00;
const MOST: i64 = 10_000_00;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Paid,
    /// A limit, the balance or the kill switch stopped it.
    Blocked(String),
    /// The user said no, or stopped the task.
    Refused,
}

impl Outcome {
    pub fn is_paid(&self) -> bool {
        *self == Outcome::Paid
    }
}

/// Every attempt gets one, paid or not.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub number: u64,
    pub time: chrono::DateTime<chrono::Local>,
    pub merchant: String,
    pub item: String,
    pub why: String,
    pub amount: i64,
    pub task: u64,
    pub approved_by: String,
    pub outcome: Outcome,
    pub balance_after: i64,
    pub test_mode: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct State {
    balance: i64,
    frozen: bool,
    receipts: Vec<Receipt>,
}

pub struct Wallet {
    vault: Vault,
    state: Mutex<State>,
}

impl Wallet {
    /// Damaged data gives a frozen, empty wallet and a warning. It never gives fresh money.
    pub fn open(vault: &Vault) -> (Wallet, Option<String>) {
        let (state, warning) = match vault.load("wallet") {
            Ok(Some(s)) => (s, None),
            Ok(None) => (State { balance: START, frozen: false, receipts: vec![] }, None),
            Err(e) => {
                let receipts = vault.load_backup::<State>("wallet").map(|s| s.receipts).unwrap_or_default();
                (State { balance: 0, frozen: true, receipts }, Some(format!("{e}. I froze the wallet.")))
            }
        };
        (Wallet { vault: vault.clone(), state: Mutex::new(state) }, warning)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Would this be blocked right now? Lets the agent say so before it bothers the user.
    pub fn check(&self, p: &Payment, limits: &Limits) -> Result<(), String> {
        let s = self.lock();
        check_spend(limits, &spent(&s, p), p.amount)
    }

    pub fn pay(&self, permit: Permit, limits: &Limits) -> Result<Receipt, String> {
        let Action::Pay(p) = permit.action() else {
            return Err("This permit is not for a payment.".into());
        };
        let mut s = self.lock();
        let outcome = match check_spend(limits, &spent(&s, p), p.amount) {
            Ok(()) => Outcome::Paid,
            Err(why) => Outcome::Blocked(why),
        };
        let by = match (outcome.is_paid(), permit.was_asked()) {
            (true, true) => "you",
            (true, false) => "your rule, without a question",
            (false, _) => "nobody",
        };
        self.write(&mut s, p, outcome, by)
    }

    /// Notes an attempt that never became a payment.
    pub fn record(&self, p: &Payment, outcome: Outcome) -> Result<Receipt, String> {
        if outcome.is_paid() {
            return Err("Only pay() can record a payment.".into());
        }
        self.write(&mut self.lock(), p, outcome, "nobody")
    }

    fn write(&self, s: &mut State, p: &Payment, outcome: Outcome, by: &str) -> Result<Receipt, String> {
        let mut next = s.clone();
        if outcome.is_paid() {
            next.balance -= p.amount;
        }
        let r = Receipt {
            number: s.receipts.last().map_or(1, |r| r.number + 1),
            time: chrono::Local::now(),
            merchant: p.merchant.clone(),
            item: p.item.clone(),
            why: p.why.clone(),
            amount: p.amount,
            task: p.task,
            approved_by: by.into(),
            outcome,
            balance_after: next.balance,
            test_mode: true,
        };
        next.receipts.push(r.clone());
        self.vault.save("wallet", &next)?; // saved first: no money moves without a receipt
        *s = next;
        Ok(r)
    }

    /// The kill switch.
    pub fn freeze(&self, on: bool) -> Result<(), String> {
        let mut s = self.lock();
        s.frozen = on; // takes effect even if saving fails
        self.vault.save("wallet", &*s)
    }

    pub fn top_up(&self, paise: i64) -> Result<i64, String> {
        let mut s = self.lock();
        if paise <= 0 || s.balance.saturating_add(paise) > MOST {
            return Err(format!("Test money can go up to {}.", policy_engine::rupees(MOST)));
        }
        let next = State { balance: s.balance + paise, ..s.clone() };
        self.vault.save("wallet", &next)?;
        *s = next;
        Ok(s.balance)
    }

    /// Balance, spent today, frozen.
    pub fn summary(&self) -> (i64, i64, bool) {
        let s = self.lock();
        (s.balance, paid(&s).filter(|r| is_today(r)).map(|r| r.amount).sum(), s.frozen)
    }

    pub fn receipts(&self) -> Vec<Receipt> {
        self.lock().receipts.clone()
    }
}

fn paid(s: &State) -> impl Iterator<Item = &Receipt> {
    s.receipts.iter().filter(|r| r.outcome.is_paid())
}

fn is_today(r: &Receipt) -> bool {
    r.time.date_naive() == chrono::Local::now().date_naive()
}

fn spent(s: &State, p: &Payment) -> Spent {
    let sum = |f: &dyn Fn(&&Receipt) -> bool| paid(s).filter(f).map(|r| r.amount).sum();
    Spent {
        balance: s.balance,
        frozen: s.frozen,
        task: sum(&|r| r.task == p.task),
        day: sum(&|r| is_today(r)),
        merchant_day: sum(&|r| is_today(r) && r.merchant.eq_ignore_ascii_case(&p.merchant)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use policy_engine::{Approval, Policy, Verdict};

    fn buy(amount: i64, task: u64) -> Payment {
        Payment { merchant: "Test Shop".into(), item: "pen".into(), why: "test".into(), amount, task }
    }
    fn permit(p: Payment) -> Permit {
        match Policy::default().check(Action::Pay(p)) {
            Verdict::Ask(q) => q.approve(Approval::from_user()),
            v => panic!("{v:?}"),
        }
    }

    #[test]
    fn an_approval_does_not_lift_limits_or_the_kill_switch() {
        let t = tempfile::tempdir().unwrap();
        let v = Vault::open(t.path()).unwrap();
        let (w, _) = Wallet::open(&v);
        let l = Limits::default();
        assert!(w.pay(permit(buy(400_00, 1)), &l).unwrap().outcome.is_paid());
        assert!(!w.pay(permit(buy(400_00, 1)), &l).unwrap().outcome.is_paid(), "over the task limit");
        assert!(w.pay(permit(buy(400_00, 2)), &l).unwrap().outcome.is_paid());
        assert!(!w.pay(permit(buy(1_00, 3)), &l).unwrap().outcome.is_paid(), "over the shop limit");
        w.freeze(true).unwrap();
        assert!(!w.pay(permit(Payment { merchant: "Other".into(), ..buy(1_00, 4) }), &l).unwrap().outcome.is_paid());

        let (w, warning) = Wallet::open(&v);
        assert_eq!((w.summary(), warning), ((START - 800_00, 800_00, true), None));
        assert_eq!(w.receipts().len(), 5, "every attempt has a receipt");
        assert!(w.record(&buy(1, 1), Outcome::Paid).is_err());
    }

    #[test]
    fn a_receipt_says_who_really_approved() {
        let t = tempfile::tempdir().unwrap();
        let (w, _) = Wallet::open(&Vault::open(t.path()).unwrap());
        let mut p = Policy::default();
        assert_eq!(w.pay(permit(buy(20_00, 1)), &p.limits).unwrap().approved_by, "you");
        p.limits.ask_above = 100_00;
        p.limits.merchants.insert("test shop".into());
        let Verdict::Allow(quiet) = p.check(Action::Pay(buy(20_00, 2))) else { panic!() };
        assert_eq!(w.pay(quiet, &p.limits).unwrap().approved_by, "your rule, without a question");
    }

    #[test]
    fn a_permit_for_something_else_does_not_pay() {
        let t = tempfile::tempdir().unwrap();
        let (w, _) = Wallet::open(&Vault::open(t.path()).unwrap());
        let Verdict::Allow(p) = Policy::default().check(Action::SystemInfo) else { panic!() };
        assert!(w.pay(p, &Limits::default()).is_err());
    }

    #[test]
    fn two_payments_at_once_cannot_beat_a_limit() {
        let t = tempfile::tempdir().unwrap();
        let (w, _) = Wallet::open(&Vault::open(t.path()).unwrap());
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| w.pay(permit(buy(300_00, 1)), &Limits::default()));
            }
        });
        assert_eq!(w.summary().0, START - 600_00);
    }

    #[test]
    fn damaged_data_freezes_the_wallet() {
        let t = tempfile::tempdir().unwrap();
        let v = Vault::open(t.path()).unwrap();
        std::fs::write(t.path().join("wallet.bin"), "junk").unwrap();
        let (w, warning) = Wallet::open(&v);
        assert_eq!(w.summary(), (0, 0, true));
        assert!(warning.is_some());
    }

    #[test]
    fn test_money_has_a_ceiling() {
        let t = tempfile::tempdir().unwrap();
        let (w, _) = Wallet::open(&Vault::open(t.path()).unwrap());
        assert!(w.top_up(i64::MAX).is_err() && w.top_up(-1).is_err());
        assert_eq!(w.top_up(100).unwrap(), START + 100);
    }
}
