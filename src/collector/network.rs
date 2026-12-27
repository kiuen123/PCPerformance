use crate::buffer::store::MetricStore;
use crate::utils::{DataPoint, NetworkInterfaceInfo};
use sysinfo::Networks;

/// Network throughput collector.
pub struct NetworkCollector {
    networks: Networks,
    prev_rx: u64,
    prev_tx: u64,
    initialized: bool,
}

impl NetworkCollector {
    /// Create new NetworkCollector.
    pub fn new() -> Self {
        Self {
            networks: Networks::new(),
            prev_rx: 0,
            prev_tx: 0,
            initialized: false,
        }
    }

    /// Collect network interface traffic and calculate overall throughput.
    pub fn collect(&mut self, store: &mut MetricStore, time: f64, delta_secs: f64) {
        self.networks.refresh(true);
        
        let mut total_rx: u64 = 0;
        let mut total_tx: u64 = 0;
        let mut interfaces = Vec::new();
        
        for (name, interface) in self.networks.iter() {
            total_rx += interface.total_received();
            total_tx += interface.total_transmitted();
            
            // Per-interface stats (convert delta bytes over polling interval to bytes/sec)
            let (rx_bps, tx_bps) = if self.initialized && delta_secs > 0.0 {
                (
                    interface.received() as f64 / delta_secs,
                    interface.transmitted() as f64 / delta_secs,
                )
            } else {
                (0.0, 0.0)
            };
            interfaces.push(NetworkInterfaceInfo {
                name: name.clone(),
                rx_bytes_per_sec: rx_bps,
                tx_bytes_per_sec: tx_bps,
                total_rx_bytes: interface.total_received(),
                total_tx_bytes: interface.total_transmitted(),
            });

            // Record per-interface RX/TX history buffers
            let entry = store
                .net_if_history
                .entry(name.clone())
                .or_insert_with(|| {
                    (
                        crate::buffer::RingBuffer::new(crate::buffer::store::BUFFER_CAPACITY),
                        crate::buffer::RingBuffer::new(crate::buffer::store::BUFFER_CAPACITY),
                    )
                });
            entry.0.push(DataPoint::new(time, rx_bps));
            entry.1.push(DataPoint::new(time, tx_bps));
        }
        
        if self.initialized && delta_secs > 0.0 {
            // Overall RX/TX throughput per second
            let rx_diff = total_rx.saturating_sub(self.prev_rx) as f64;
            let tx_diff = total_tx.saturating_sub(self.prev_tx) as f64;
            
            let rx_rate = rx_diff / delta_secs;
            let tx_rate = tx_diff / delta_secs;
            
            store.net_rx.push(DataPoint::new(time, rx_rate));
            store.net_tx.push(DataPoint::new(time, tx_rate));
        } else {
            // First run, push 0
            store.net_rx.push(DataPoint::new(time, 0.0));
            store.net_tx.push(DataPoint::new(time, 0.0));
        }
        
        self.prev_rx = total_rx;
        self.prev_tx = total_tx;
        self.initialized = true;
        
        store.network_interfaces = interfaces;
    }
}
