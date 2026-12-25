use std::collections::VecDeque;

/// The schemas whose structure is still to be read, one at a time (CAT-7).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadQueue(VecDeque<String>);

impl LoadQueue {
    /// Starts with every schema, the given one first.
    pub fn new(schemas: impl IntoIterator<Item = String>, first: Option<&str>) -> Self {
        let mut queue = Self(schemas.into_iter().collect());
        if let Some(first) = first {
            queue.move_to_front(first);
        }
        queue
    }

    /// Moves a schema to the front, because a tab needs it now. Does nothing if
    /// it is not waiting.
    pub fn move_to_front(&mut self, schema: &str) {
        if let Some(name) = self.0.iter().position(|s| s == schema).and_then(|i| self.0.remove(i)) {
            self.0.push_front(name);
        }
    }

    /// Adds a schema at the end, unless it is waiting already.
    pub fn add(&mut self, schema: String) {
        if !self.0.contains(&schema) {
            self.0.push_back(schema);
        }
    }

    /// Takes the next schema.
    pub fn take_next(&mut self) -> Option<String> {
        self.0.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_needed_schema_jumps_the_queue() {
        let names = ["a", "b", "c", "d"].map(String::from);
        let mut queue = LoadQueue::new(names, Some("c"));
        assert_eq!(queue.take_next().as_deref(), Some("c"));
        queue.move_to_front("d");
        queue.move_to_front("c");
        queue.add("a".into());
        queue.add("c".into());
        let rest: Vec<_> = std::iter::from_fn(|| queue.take_next()).collect();
        assert_eq!(rest, ["d", "a", "b", "c"]);
    }
}
