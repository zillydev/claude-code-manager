//! Ids in OpenCode's own form: 12 hex digits of time and count, so that they sort as they were made, and 14 letters.

const LETTERS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

pub struct Mint {
    random: Box<dyn FnMut() -> u128 + Send>,
    /// The time and count of the newest id: milliseconds times 4096, plus how many since.
    last: i64,
}

impl Mint {
    pub fn new(random: impl FnMut() -> u128 + Send + 'static) -> Mint {
        Mint { random: Box::new(random), last: 0 }
    }

    pub(super) fn message(&mut self, now_ms: i64) -> String {
        let time = self.next(now_ms);
        format!("msg_{}", self.id(time))
    }

    /// The newest session sorts first.
    pub(super) fn session(&mut self, now_ms: i64) -> String {
        let time = !self.next(now_ms);
        format!("ses_{}", self.id(time))
    }

    fn next(&mut self, now_ms: i64) -> i64 {
        self.last = (self.last + 1).max(now_ms.saturating_mul(4096).saturating_add(1));
        self.last
    }

    fn id(&mut self, time: i64) -> String {
        let mut bits = (self.random)();
        let letters = std::iter::repeat_with(|| {
            let letter = usize::try_from(bits % 62).unwrap_or(0);
            bits /= 62;
            char::from(LETTERS[letter])
        });
        format!("{:012x}{}", time & 0xffff_ffff_ffff, letters.take(14).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `msg_2bc4343cc001SVvTTXG5WIARQe` was made at 1798454854604 as the first of its millisecond.
    #[test]
    fn an_id_is_made_as_opencode_makes_its_own() {
        let mut mint = Mint::new(|| 61);
        assert_eq!(mint.message(1_798_454_854_604), "msg_2bc4343cc001z0000000000000");
        assert_eq!(mint.message(1_798_454_854_604), "msg_2bc4343cc002z0000000000000", "the second in one millisecond");
        assert!(mint.message(1_798_454_854_000).as_str() > "msg_2bc4343cc002", "a clock set back");
        assert_eq!(Mint::new(|| 0).session(1_798_454_854_604), "ses_d43bcbc33ffe00000000000000");
    }
}
