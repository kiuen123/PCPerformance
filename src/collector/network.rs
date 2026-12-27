use crate::buffer::store::MetricStore;
use crate::utils::{DataPoint, NetworkInterfaceInfo};
use sysinfo::Networks;

/// Network throughput collector.
pub struct NetworkCollector {
    networks: Networks,
}

impl NetworkCollector {
    /// Create new NetworkCollector.
    pub fn new() -> Self {
        Self {
            networks: Networks::new(),
        }
    }

    /// Read per-interface traffic since the previous call.
    ///
    /// `received()/transmitted()` are 0 for an interface sysinfo sees for the first time (or again
    /// after it disappeared), so (re)connecting an adapter never shows up as traffic.
    pub fn sample(&mut self, delta_secs: f64) -> Vec<NetworkInterfaceInfo> {
        self.networks.refresh(true);

        let rate = |bytes: u64| if delta_secs > 0.0 { bytes as f64 / delta_secs } else { 0.0 };
        self.networks
            .iter()
            .map(|(name, interface)| NetworkInterfaceInfo {
                name: name.clone(),
                rx_bytes_per_sec: rate(interface.received()),
                tx_bytes_per_sec: rate(interface.transmitted()),
                total_rx_bytes: interface.total_received(),
                total_tx_bytes: interface.total_transmitted(),
            })
            .collect()
    }
}

/// Record interface rates and their sum as the overall throughput.
pub fn store_network(store: &mut MetricStore, interfaces: Vec<NetworkInterfaceInfo>, time: f64) {
    for interface in &interfaces {
        let entry = store
            .net_if_history
            .entry(interface.name.clone())
            .or_insert_with(|| {
                (
                    crate::buffer::RingBuffer::new(crate::buffer::store::BUFFER_CAPACITY),
                    crate::buffer::RingBuffer::new(crate::buffer::store::BUFFER_CAPACITY),
                )
            });
        entry.0.push(DataPoint::new(time, interface.rx_bytes_per_sec));
        entry.1.push(DataPoint::new(time, interface.tx_bytes_per_sec));
    }

    let rx_rate = interfaces.iter().map(|i| i.rx_bytes_per_sec).sum();
    let tx_rate = interfaces.iter().map(|i| i.tx_bytes_per_sec).sum();
    store.net_rx.push(DataPoint::new(time, rx_rate));
    store.net_tx.push(DataPoint::new(time, tx_rate));
    store.network_interfaces = interfaces;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(name: &str, rx: f64, total_rx: u64) -> NetworkInterfaceInfo {
        NetworkInterfaceInfo {
            name: name.to_string(),
            rx_bytes_per_sec: rx,
            tx_bytes_per_sec: rx / 2.0,
            total_rx_bytes: total_rx,
            total_tx_bytes: 0,
        }
    }

    #[test]
    fn test_reconnected_interface_adds_no_spike() {
        let mut store = MetricStore::new();
        store_network(&mut store, vec![interface("Ethernet", 100.0, 1_000)], 0.0);
        // VPN appears with a large cumulative total but no traffic in this interval
        store_network(
            &mut store,
            vec![interface("Ethernet", 100.0, 1_200), interface("VPN", 0.0, 9_000_000)],
            2.0,
        );
        assert_eq!(store.net_rx.last().unwrap().value, 100.0);
        assert_eq!(store.net_tx.last().unwrap().value, 50.0);
    }
}
