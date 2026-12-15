use getset::Getters;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, Getters)]
#[get = "pub"]
pub struct PoolStatus {
  expand: Option<Progress>,
  healthy: bool,
  name: String,
  scan: Option<Progress>,
  status: String,
  status_detail: Option<String>,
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
