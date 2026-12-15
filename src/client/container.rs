use std::collections::BTreeMap;

use getset::Getters;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, Getters)]
#[get = "pub"]
pub struct Container {
  id: u64,
  name: String,
  status: Option<Status>,
}

impl Container {
  pub fn state(&self) -> &str {
    self
      .status
      .as_ref()
      .map(|status| status.state.as_str())
      .unwrap_or("N/A")
  }
}

#[derive(Clone, Debug, Deserialize)]
struct Status {
  state: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ContainerMetrics(BTreeMap<String, BTreeMap<String, f64>>);

impl ContainerMetrics {
  pub fn value(&self, group: &str, key: &str) -> Option<f64> {
    self
      .0
      .get(group)?
      .get(key)
      .copied()
      .filter(|value| value.is_finite() && *value >= 0.0)
  }

  pub fn cpu(&self) -> Option<f64> {
    Some(self.value("cpu", "cpu_system_percentage")? + self.value("cpu", "cpu_user_percentage")?)
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  #[test]
  fn it_keeps_missing_groups_unavailable_and_rates_in_the_reported_units() {
    let metrics: BTreeMap<u64, ContainerMetrics> = serde_json::from_value(json!({
      "15":{"cpu":{"cpu_system_percentage":2,"cpu_user_percentage":3},"io":{"io_read_kib_s":12}},
      "16":{}
    }))
    .unwrap();
    assert_eq!(metrics[&15].cpu(), Some(5.0));
    assert_eq!(metrics[&15].value("io", "io_read_kib_s"), Some(12.0));
    assert_eq!(metrics[&15].value("mem_usage", "mem_usage_ram_mib"), None);
    assert_eq!(metrics[&16].cpu(), None);
  }
}
