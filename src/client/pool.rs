use getset::Getters;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, Getters)]
#[get = "pub"]
pub struct PoolStatus {
  expand: Option<Progress>,
  guid: Option<u64>,
  healthy: bool,
  name: String,
  scan: Option<Progress>,
  status: String,
  status_detail: Option<String>,
  topology: Option<std::collections::BTreeMap<String, Vec<Vdev>>>,
}

impl PoolStatus {
  pub(super) fn record(&mut self, previous: Option<(&Self, std::time::Duration)>) {
    let previous =
      previous.filter(|(pool, elapsed)| self.guid.is_some() && self.guid == pool.guid && !elapsed.is_zero());
    let mut counters = std::collections::BTreeMap::new();
    if let Some((pool, _)) = previous {
      for (_, node) in pool.vdevs() {
        counters.insert(node.guid, node.stats.counters());
      }
    }
    for nodes in self.topology.iter_mut().flat_map(|topology| topology.values_mut()) {
      for node in nodes {
        record(node, &counters, previous.map(|(_, elapsed)| elapsed.as_secs_f64()));
      }
    }
  }

  pub fn vdevs(&self) -> Vec<(usize, &Vdev)> {
    let mut rows = Vec::new();
    for nodes in self.topology.iter().flat_map(|topology| topology.values()) {
      for node in nodes {
        flatten(node, 0, &mut rows);
      }
    }
    rows
  }
}

#[derive(Clone, Debug, Deserialize, Getters)]
#[get = "pub"]
pub struct Vdev {
  children: Vec<Vdev>,
  guid: u64,
  name: String,
  #[serde(skip)]
  rates: Option<[f64; 4]>,
  state: String,
  stats: VdevStats,
}

#[derive(Clone, Debug, Deserialize, Getters)]
#[get = "pub"]
pub struct VdevStats {
  bytes_read: u64,
  bytes_write: u64,
  checksum_errors: u64,
  ops_read: u64,
  ops_write: u64,
  read_errors: u64,
  write_errors: u64,
}

impl VdevStats {
  fn counters(&self) -> [u64; 4] {
    [self.bytes_read, self.bytes_write, self.ops_read, self.ops_write]
  }
}

fn flatten<'a>(node: &'a Vdev, depth: usize, rows: &mut Vec<(usize, &'a Vdev)>) {
  rows.push((depth, node));
  for child in &node.children {
    flatten(child, depth + 1, rows);
  }
}

fn record(node: &mut Vdev, previous: &std::collections::BTreeMap<u64, [u64; 4]>, elapsed: Option<f64>) {
  node.rates = previous.get(&node.guid).zip(elapsed).and_then(|(previous, elapsed)| {
    let current = node.stats.counters();
    let mut rates = [0.0; 4];
    for index in 0..4 {
      rates[index] = current[index].checked_sub(previous[index])? as f64 / elapsed;
    }
    Some(rates)
  });
  for child in &mut node.children {
    record(child, previous, elapsed);
  }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Progress {
  function: Option<String>,
  pause: Option<u64>,
  percentage: Option<f64>,
  state: String,
  total_secs_left: Option<u64>,
  waiting_for_resilver: Option<u64>,
}

impl Progress {
  pub fn summary(&self) -> String {
    let action = self.function.as_deref().unwrap_or("Expansion");
    let state = if self.pause.is_some() { "PAUSED" } else { &self.state };
    let mut text = format!("{action}: {state}");
    if state == "SCANNING" {
      if let Some(percent) = self.percentage.filter(|value| value.is_finite()) {
        text.push_str(&format!(" {:.1}%", percent.clamp(0.0, 100.0)));
      }
      if self.waiting_for_resilver.is_some_and(|value| value != 0) {
        text.push_str(" waiting for resilver");
      } else if let Some(seconds) = self.total_secs_left {
        text.push_str(&format!(" ~{seconds}s left"));
      }
    }
    text
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  fn sample(counter: u64, child: u64) -> PoolStatus {
    let stats = json!({"bytes_read":counter,"bytes_write":counter*2,"ops_read":counter,"ops_write":counter,
      "read_errors":2,"write_errors":3,"checksum_errors":4});
    serde_json::from_value(json!({"guid":1,"name":"tank","healthy":true,"status":"ONLINE",
      "topology":{"data":[{"guid":2,"name":"mirror","state":"ONLINE","stats":stats,
        "children":[{"guid":child,"name":"disk","state":"ONLINE","stats":stats,"children":[]}]}]}}))
    .unwrap()
  }

  #[test]
  fn it_rates_stable_devices_and_resets_missing_or_replaced_baselines() {
    let previous = sample(100, 3);
    let mut current = sample(120, 3);
    current.record(Some((&previous, std::time::Duration::from_secs(2))));
    let nodes = current.vdevs();
    assert_eq!(nodes[0].0, 0);
    assert_eq!(nodes[1].0, 1);
    assert_eq!(*nodes[1].1.rates(), Some([10.0, 20.0, 10.0, 10.0]));
    assert_eq!(*nodes[1].1.stats().checksum_errors(), 4);
    for (counter, child, baseline) in [(10, 3, true), (120, 4, true), (120, 3, false)] {
      let mut next = sample(counter, child);
      next.record(baseline.then_some((&previous, std::time::Duration::from_secs(2))));
      assert!(next.vdevs()[1].1.rates().is_none());
    }
    let mut missing = previous.clone();
    missing.topology.as_mut().unwrap().get_mut("data").unwrap()[0]
      .children
      .clear();
    current.record(Some((&missing, std::time::Duration::from_secs(2))));
    assert!(current.vdevs()[1].1.rates().is_none());
  }

  use super::*;

  #[test]
  fn it_distinguishes_active_paused_and_finished_work() {
    for (state, pause, expected) in [
      ("SCANNING", None, "SCRUB: SCANNING 50.0% ~10s left"),
      ("SCANNING", Some(1), "SCRUB: PAUSED"),
      ("FINISHED", None, "SCRUB: FINISHED"),
      ("CANCELED", None, "SCRUB: CANCELED"),
    ] {
      let progress: Progress = serde_json::from_value(json!({
        "function":"SCRUB","state":state,"pause":pause,"percentage":50,"total_secs_left":10
      }))
      .unwrap();
      assert_eq!(progress.summary(), expected);
    }
    let pool: PoolStatus = serde_json::from_value(json!({
      "name":"offline","healthy":false,"status":"OFFLINE","scan":null,"expand":null
    }))
    .unwrap();
    assert!(pool.scan().is_none());
    let expand: Progress = serde_json::from_value(json!({
      "state":"SCANNING","percentage":25,"waiting_for_resilver":1,"total_secs_left":10
    }))
    .unwrap();
    assert_eq!(expand.summary(), "Expansion: SCANNING 25.0% waiting for resilver");
  }
}
