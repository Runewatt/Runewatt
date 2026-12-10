//! Builds mark/space lists for the protocol encoders.

use crate::TRAILING_GAP;

#[derive(Default)]
pub(crate) struct Frame {
    /// (is mark, µs), merged so kinds alternate.
    items: Vec<(bool, u32)>,
    total: u32,
}

impl Frame {
    pub fn new() -> Self {
        Self::default()
    }

    fn push(&mut self, mark: bool, us: u32) {
        // Nothing is sent before the first mark, so a leading space is dropped
        // and doesn't count toward the frame's length.
        if us == 0 || (!mark && self.items.is_empty()) {
            return;
        }
        self.total += us;
        match self.items.last_mut() {
            Some((kind, t)) if *kind == mark => *t += us,
            _ => self.items.push((mark, us)),
        }
    }

    pub fn mark(&mut self, us: u32) -> &mut Self {
        self.push(true, us);
        self
    }

    pub fn space(&mut self, us: u32) -> &mut Self {
        self.push(false, us);
        self
    }

    /// Pulse-distance bits: each bit is a mark then a space, `zero` or `one`.
    pub fn bits(&mut self, value: u64, count: u32, msb_first: bool, zero: (u32, u32), one: (u32, u32)) -> &mut Self {
        for i in 0..count {
            let bit = if msb_first { count - 1 - i } else { i };
            let (m, s) = if value >> bit & 1 == 1 { one } else { zero };
            self.mark(m).space(s);
        }
        self
    }

    /// Bi-phase bits, `count` of them, most significant first. `one_first_mark`
    /// says whether a one is mark-then-space (RC6) or space-then-mark (RC5).
    pub fn biphase(&mut self, value: u64, count: u32, unit: u32, one_first_mark: bool) -> &mut Self {
        for i in (0..count).rev() {
            let one = value >> i & 1 == 1;
            if one == one_first_mark {
                self.mark(unit).space(unit);
            } else {
                self.space(unit).mark(unit);
            }
        }
        self
    }

    /// Pads with a space so the frame lasts `period` µs from its start.
    pub fn pad_to(&mut self, period: u32) -> &mut Self {
        let gap = period.saturating_sub(self.total);
        self.space(gap.max(1));
        self
    }

    /// The times, starting at the first mark and ending with a space.
    pub fn finish(&self) -> Vec<u32> {
        let mut out: Vec<u32> = self.items.iter().skip_while(|(mark, _)| !mark).map(|&(_, t)| t).collect();
        if !out.len().is_multiple_of(2) {
            out.push(TRAILING_GAP);
        }
        out
    }
}
