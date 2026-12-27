pub mod history;
pub mod store;

/// A fixed-capacity circular buffer that overwrites oldest entries when full.
#[derive(Clone)]
pub struct RingBuffer<T> {
    data: Vec<Option<T>>,
    capacity: usize,
    head: usize, // next write position
    len: usize,
}

impl<T: Clone> RingBuffer<T> {
    /// Create a new ring buffer with the given capacity.
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "RingBuffer capacity must be > 0");
        let mut data = Vec::with_capacity(capacity);
        data.resize_with(capacity, || None);
        Self {
            data,
            capacity,
            head: 0,
            len: 0,
        }
    }

    /// Push a new item into the buffer, overwriting the oldest if full.
    pub fn push(&mut self, item: T) {
        self.data[self.head] = Some(item);
        self.head = (self.head + 1) % self.capacity;
        if self.len < self.capacity {
            self.len += 1;
        }
    }

    /// Get the most recently pushed item.
    pub fn last(&self) -> Option<&T> {
        if self.len == 0 {
            return None;
        }
        let idx = if self.head == 0 {
            self.capacity - 1
        } else {
            self.head - 1
        };
        self.data[idx].as_ref()
    }

    /// Return items in chronological order (oldest first).
    pub fn iter_ordered(&self) -> impl Iterator<Item = &T> {
        let start = if self.len < self.capacity {
            0
        } else {
            self.head
        };

        let cap = self.capacity;
        let len = self.len;
        let data = &self.data;

        (0..len).filter_map(move |i| {
            let idx = (start + i) % cap;
            data[idx].as_ref()
        })
    }

    /// Current number of items in the buffer.
    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Whether the buffer is empty.
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Maximum capacity of the buffer.
    #[allow(dead_code)]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Clear all items from the buffer.
    pub fn clear(&mut self) {
        for slot in self.data.iter_mut() {
            *slot = None;
        }
        self.head = 0;
        self.len = 0;
    }
}

impl RingBuffer<crate::utils::DataPoint> {
    /// Points from the last `secs` seconds, oldest first.
    /// Metrics are sampled at different rates, so windows must be cut by time, not by sample count.
    pub fn window(&self, secs: f64) -> Vec<crate::utils::DataPoint> {
        let Some(last) = self.last() else {
            return Vec::new();
        };
        let start = last.time - secs;
        self.iter_ordered().filter(|p| p.time >= start).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::DataPoint;

    #[test]
    fn test_window_is_cut_by_time() {
        let mut buf = RingBuffer::new(10);
        assert!(buf.window(60.0).is_empty());
        for i in 0..10 {
            buf.push(DataPoint::new(i as f64 * 3.0, i as f64)); // one sample every 3s
        }
        let times: Vec<f64> = buf.window(6.0).iter().map(|p| p.time).collect();
        assert_eq!(times, vec![21.0, 24.0, 27.0]);
    }

    #[test]
    fn test_push_and_last() {
        let mut buf = RingBuffer::new(3);
        buf.push(1);
        assert_eq!(buf.last(), Some(&1));
        buf.push(2);
        assert_eq!(buf.last(), Some(&2));
        buf.push(3);
        assert_eq!(buf.last(), Some(&3));
        // Now full, next push overwrites oldest
        buf.push(4);
        assert_eq!(buf.last(), Some(&4));
        assert_eq!(buf.len(), 3);
    }

    #[test]
    fn test_iter_ordered() {
        let mut buf = RingBuffer::new(3);
        buf.push(1);
        buf.push(2);
        buf.push(3);
        let items: Vec<_> = buf.iter_ordered().cloned().collect();
        assert_eq!(items, vec![1, 2, 3]);

        buf.push(4);
        let items: Vec<_> = buf.iter_ordered().cloned().collect();
        assert_eq!(items, vec![2, 3, 4]);

        buf.push(5);
        let items: Vec<_> = buf.iter_ordered().cloned().collect();
        assert_eq!(items, vec![3, 4, 5]);
    }

    #[test]
    fn test_empty() {
        let buf: RingBuffer<i32> = RingBuffer::new(5);
        assert!(buf.is_empty());
        assert_eq!(buf.last(), None);
        assert_eq!(buf.len(), 0);
    }

    #[test]
    fn test_clear() {
        let mut buf = RingBuffer::new(3);
        buf.push(1);
        buf.push(2);
        buf.clear();
        assert!(buf.is_empty());
        assert_eq!(buf.last(), None);
    }
}
