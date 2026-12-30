//! The keypad's own queue of presses, a script object that works like .NET's `Queue<T>`.

/// Every enqueue, dequeue, clear and growth of the array adds 1 to `version`. The capacity is 0 at first, then a
/// multiple of 4.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct PressQueue {
    pub head: u32,
    pub tail: u32,
    pub size: u32,
    pub version: u32,
}

impl PressQueue {
    /// How many presses the game took since the `earlier` snapshot. More than two count as two.
    pub fn pressed_since(self, earlier: Self) -> u32 {
        // A press adds 1 to both, and 1 more step when it is taken out again. A clear or a lone dequeue adds less.
        let steps = i64::from(self.version.wrapping_sub(earlier.version) as i32);
        let added = steps + i64::from(self.size) - i64::from(earlier.size);
        // A growth and a clear add as much as a press together, but don't move the tail.
        let two = added >= 4 && self.tail.wrapping_sub(earlier.tail) % 4 >= 2;
        u32::from(added >= 2) + u32::from(two)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The game's side.
    #[derive(Clone, Copy, Default)]
    pub struct Fake {
        pub now: PressQueue,
        capacity: u32,
    }

    impl Fake {
        pub fn enqueue(&mut self) {
            if self.now.size == self.capacity {
                self.capacity = (2 * self.capacity).max(self.capacity + 4);
                (self.now.head, self.now.tail) = (0, self.now.size);
                self.step();
            }
            self.now.tail = (self.now.tail + 1) % self.capacity;
            self.now.size += 1;
            self.step();
        }

        pub fn dequeue(&mut self) {
            self.now.head = (self.now.head + 1) % self.capacity;
            self.now.size -= 1;
            self.step();
        }

        pub fn clear(&mut self) {
            (self.now.head, self.now.tail, self.now.size) = (0, 0, 0);
            self.step();
        }

        fn step(&mut self) {
            self.now.version = self.now.version.wrapping_add(1);
        }
    }

    const PRESS: fn(&mut Fake) = Fake::enqueue;
    const TAKE: fn(&mut Fake) = Fake::dequeue;
    const CLEAR: fn(&mut Fake) = Fake::clear;

    /// Presses counted during `steps`. Before that came `done` presses that were handled at once and `waiting`
    /// ones that weren't.
    fn seen(done: u32, waiting: u32, steps: &[fn(&mut Fake)]) -> u32 {
        let mut queue = Fake::default();
        // The version wraps on the way.
        queue.now.version = u32::MAX - 3;
        for _ in 0..done {
            queue.enqueue();
            queue.dequeue();
        }
        for _ in 0..waiting {
            queue.enqueue();
        }
        let earlier = queue.now;
        for step in steps {
            step(&mut queue);
        }
        queue.now.pressed_since(earlier)
    }

    #[test]
    fn counts_the_presses_between_two_snapshots() {
        for done in 0..9 {
            assert_eq!(seen(done, 0, &[]), 0);
            assert_eq!(seen(done, 0, &[PRESS]), 1);
            assert_eq!(seen(done, 0, &[PRESS, TAKE]), 1);
            assert_eq!(seen(done, 1, &[TAKE]), 0);
            assert_eq!(seen(done, 1, &[TAKE, PRESS]), 1);
            assert_eq!(seen(done, 1, &[PRESS]), 1);
            assert_eq!(seen(done, 0, &[PRESS, TAKE, PRESS, TAKE]), 2);
            assert_eq!(seen(done, 0, &[CLEAR]), 0, "nothing was waiting");
            assert_eq!(seen(done, 1, &[TAKE, CLEAR]), 0);
            assert_eq!(seen(done, 1, &[CLEAR]), 0);
            assert_eq!(seen(done, 0, &[CLEAR, PRESS, TAKE]), 1);
            assert_eq!(seen(done, 0, &[PRESS, TAKE, CLEAR]), 1);
        }
    }

    #[test]
    fn a_version_that_went_back_counts_nothing() {
        let old = PressQueue {
            version: 50,
            ..PressQueue::default()
        };
        assert_eq!(PressQueue::default().pressed_since(old), 0);
    }
}
