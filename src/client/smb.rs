use getset::Getters;
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Getters)]
#[get = "pub"]
pub struct SmbSession {
  session_id: String,
  username: Option<String>,
  hostname: Option<String>,
  remote_machine: Option<String>,
}

#[derive(Clone, Default, Getters)]
#[get = "pub"]
pub struct Smb {
  pub(super) sessions: Option<Vec<SmbSession>>,
  pub(super) error: Option<String>,
  pub(super) service: Option<String>,
  pub(super) details: std::collections::BTreeMap<String, Value>,
  pub(super) details_for: Option<String>,
}

pub(super) fn records(value: Value) -> Result<Value, super::Error> {
  if value.is_array() || value.is_object() {
    Ok(value)
  } else {
    Err(super::Error::Protocol("invalid SMB status response".into()))
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  #[test]
  fn it_accepts_empty_lists_and_keyed_locks_without_assuming_session_shape() {
    assert!(records(json!([])).is_ok());
    assert!(records(json!({"file":{"opens":{"1":{"sharemode":{"READ":true}}}}})).is_ok());
    assert!(records(json!(null)).is_err());
    let sessions: Vec<SmbSession> = serde_json::from_value(json!([
      {"session_id":"1","username":"user","remote_machine":"client"}
    ]))
    .unwrap();
    assert_eq!(sessions[0].session_id(), "1");
    assert!(sessions[0].hostname().is_none());
  }
}
