use scram_rs::{
  ChannelBindType, ScramAuthClient, ScramCbHelper, ScramNonce, ScramSha512Ring, scram_sync::SyncScramClient,
};
use serde_json::{Value, json};

use super::{Client, Error};
use crate::config::Server;

struct Credentials {
  username: String,
  secret: zeroize::Zeroizing<String>,
}

impl std::fmt::Debug for Credentials {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str("Credentials([redacted])")
  }
}

impl ScramAuthClient for Credentials {
  fn get_username(&self) -> &str {
    &self.username
  }

  fn get_password(&self) -> &str {
    &self.secret
  }
}

#[derive(Debug)]
struct NoBinding;
impl ScramCbHelper for NoBinding {}

pub(super) async fn login(client: &mut Client, server: &Server, key: &str) -> Result<(), Error> {
  let username = server
    .username()
    .as_deref()
    .filter(|name| !name.is_empty())
    .ok_or(Error::UsernameRequired)?;
  let (id, secret) = key
    .split_once('-')
    .filter(|(id, secret)| {
      !id.is_empty()
        && id.bytes().all(|byte| byte.is_ascii_digit())
        && !secret.is_empty()
        && secret.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
    .ok_or(Error::AuthProtocol("SCRAM requires a raw API key in <id>-<key> format"))?;
  let credentials = Credentials {
    username: format!("{}:{id}", username.replace('=', "=3D").replace(',', "=2C")),
    secret: zeroize::Zeroizing::new(secret.into()),
  };
  let nonce = ScramNonce::none().map_err(|_| Error::AuthProtocol("cannot generate SCRAM nonce"))?;
  let mut session =
    SyncScramClient::<ScramSha512Ring, _, _>::new(credentials, nonce, ChannelBindType::None, NoBinding, false)
      .map_err(|_| Error::AuthProtocol("cannot start SCRAM-SHA-512"))?;
  let first = session
    .init_client()
    .unwrap_output()
    .map_err(|_| Error::AuthProtocol("cannot create SCRAM challenge"))?;
  let response = client
    .call(
      "auth.login_ex",
      json!([{
        "mechanism":"SCRAM","scram_type":"CLIENT_FIRST_MESSAGE","rfc_str":first
      }]),
    )
    .await?;
  let challenge = response_message(&response, "SERVER_FIRST_RESPONSE")?.to_owned();
  let nonce = first.rsplit_once(",r=").unwrap().1;
  if !challenge
    .split(',')
    .next()
    .and_then(|field| field.strip_prefix("r="))
    .is_some_and(|value| {
      (value.starts_with(nonce) && value.len() > nonce.len())
        || scram_rs::base64_decode_block(value)
          .ok()
          .zip(scram_rs::base64_decode_block(nonce).ok())
          .is_some_and(|(combined, original)| combined.starts_with(&original) && combined.len() > original.len())
    })
  {
    return Err(Error::AuthProtocol("SCRAM server nonce rejected"));
  }
  let iterations = challenge
    .split(',')
    .find_map(|field| field.strip_prefix("i="))
    .and_then(|value| value.parse::<u32>().ok());
  if !iterations.is_some_and(|count| (1..=1_000_000).contains(&count)) {
    return Err(Error::AuthProtocol("invalid or excessive SCRAM iteration count"));
  }
  let (mut session, proof) = tokio::task::spawn_blocking(move || {
    let proof = session
      .parse_response(&challenge)
      .and_then(|result| result.unwrap_output())
      .map_err(|_| Error::AuthProtocol("invalid SCRAM server challenge"))?;
    Ok::<_, Error>((session, proof))
  })
  .await
  .map_err(|_| Error::AuthProtocol("SCRAM calculation failed"))??;
  let response = client
    .call(
      "auth.login_ex",
      json!([{
        "mechanism":"SCRAM","scram_type":"CLIENT_FINAL_MESSAGE","rfc_str":proof
      }]),
    )
    .await?;
  let final_message = response_message(&response, "SERVER_FINAL_RESPONSE")?;
  let state = session
    .parse_response(final_message)
    .map_err(|_| Error::AuthProtocol("SCRAM server proof rejected"))?;
  if !state.is_final() {
    return Err(Error::AuthProtocol("incomplete SCRAM exchange"));
  }
  Ok(())
}

pub(super) async fn restrict(client: &mut Client, version: super::Version) -> Result<&'static str, Error> {
  if version != super::Version::V27 {
    return Ok("Read-only not enforced: API 25.10");
  }
  match client.call("privilege.become_readonly", json!([])).await {
    Ok(Value::Null) => Ok("Read-only enforced"),
    Ok(_) => Err(Error::Protocol("invalid read-only restriction response".into())),
    Err(Error::Rpc {
      code: -32601, ..
    }) => Ok("Read-only not enforced: unsupported"),
    Err(Error::Rpc {
      errno: Some(13), ..
    }) => Ok("Read-only not enforced: denied"),
    Err(error) => Err(error),
  }
}

fn response_message<'a>(response: &'a Value, expected: &str) -> Result<&'a str, Error> {
  match response["response_type"].as_str() {
    Some("AUTH_ERR") => return Err(Error::Authentication),
    Some("EXPIRED") => return Err(Error::AuthProtocol("API key expired; replace it in Servers")),
    Some("DENIED") => return Err(Error::AuthProtocol("account lacks API access")),
    Some("SCRAM_RESPONSE") if response["scram_type"] == expected => {}
    _ => return Err(Error::AuthProtocol("unexpected SCRAM response; no plaintext fallback")),
  }
  response["rfc_str"]
    .as_str()
    .filter(|message| message.len() <= 8192)
    .ok_or(Error::AuthProtocol("missing or oversized SCRAM message"))
}

#[cfg(test)]
pub(super) mod tests {
  use scram_rs::{
    SCRAM_TYPES, ScramAuthServer, ScramPassword, ScramResult, ScramResultServer, ScramServerDyn,
    scram_sync::SyncScramServer,
  };

  use super::*;

  #[derive(Debug)]
  pub(crate) struct TestCredentials;
  impl ScramCbHelper for TestCredentials {}
  impl ScramAuthServer<ScramSha512Ring> for TestCredentials {
    fn get_password_for_user(&self, username: &str, _: Option<&str>) -> ScramResult<ScramPassword> {
      assert_eq!(username, "test:1");
      ScramPassword::found_plaintext_password_with_iterations::<ScramSha512Ring>(
        b"testapikey",
        std::num::NonZeroU32::new(4096).unwrap(),
        None,
      )
    }
  }

  pub(crate) fn server_session() -> SyncScramServer<ScramSha512Ring, TestCredentials, TestCredentials> {
    SyncScramServer::new(
      TestCredentials,
      TestCredentials,
      ScramNonce::none().unwrap(),
      SCRAM_TYPES.get_scramtype("SCRAM-SHA-512").unwrap(),
      false,
    )
    .unwrap()
  }

  pub(crate) fn reply(
    session: &mut SyncScramServer<ScramSha512Ring, TestCredentials, TestCredentials>,
    request: &Value,
  ) -> Value {
    let result = session.parse_response(request["params"][0]["rfc_str"].as_str().unwrap());
    assert!(result.is_ok());
    json!({"response_type":"SCRAM_RESPONSE","scram_type":if matches!(result,ScramResultServer::Final(_)) { "SERVER_FINAL_RESPONSE" } else { "SERVER_FIRST_RESPONSE" },
      "rfc_str":result.get_raw_output()})
  }

  #[tokio::test]
  #[ignore = "requires a live NAS and TNTOP_SMOKE_URL, USER, PIN, KEY"]
  async fn it_authenticates_against_a_live_27_server() {
    let server = Server::new(
      "smoke".into(),
      std::env::var("TNTOP_SMOKE_URL").unwrap().parse().unwrap(),
    )
    .unwrap()
    .with_api_version(super::super::Version::V27)
    .with_username(std::env::var("TNTOP_SMOKE_USER").unwrap())
    .with_certificate_sha256(std::env::var("TNTOP_SMOKE_PIN").unwrap());
    let key = zeroize::Zeroizing::new(std::env::var("TNTOP_SMOKE_KEY").unwrap());
    let mut client = Client::connect(&server, &key).await.unwrap();
    assert_eq!(
      restrict(&mut client, super::super::Version::V27).await.unwrap(),
      "Read-only enforced"
    );
    assert_eq!(
      client.call("system.version", json!([])).await.unwrap(),
      "TrueNAS-27.0.0"
    );
    assert!(client.call("system.info", json!([])).await.unwrap().is_object());
    assert!(client.call("app.query", json!([])).await.unwrap().is_array());
    for collection in ["reporting.realtime:{\"interval\":2}", "app.stats:{\"interval\":2}"] {
      client.call("core.subscribe", json!([collection])).await.unwrap();
    }
    let mut received = std::collections::BTreeSet::new();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
      while received.len() < 2 {
        let (message, _) = client.next().await.unwrap();
        if message["method"] == "collection_update" {
          let collection = message["params"]["collection"].as_str().unwrap();
          if collection.starts_with("reporting.realtime") {
            super::super::Version::V27
              .metrics(message["params"]["fields"].clone())
              .unwrap();
            received.insert("realtime");
          } else if collection.starts_with("app.stats") {
            super::super::Version::V27
              .app_stats(message["params"]["fields"].clone())
              .unwrap();
            received.insert("apps");
          }
        }
      }
    })
    .await
    .unwrap();
  }

  #[tokio::test]
  async fn it_distinguishes_read_only_enforcement_denial_and_missing_methods() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    for (response, expected) in [
      (json!({"result":null}), Some("Read-only enforced")),
      (
        json!({"error":{"code":-32601}}),
        Some("Read-only not enforced: unsupported"),
      ),
      (
        json!({"error":{"code":-32000,"data":{"error":13}}}),
        Some("Read-only not enforced: denied"),
      ),
      (json!({"error":{"code":-32000,"data":{"error":5}}}), None),
      (json!({"result":false}), None),
    ] {
      let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
      let address = listener.local_addr().unwrap();
      let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        let mut restricted = false;
        while let Some(Ok(Message::Text(message))) = socket.next().await {
          let request: Value = serde_json::from_str(&message).unwrap();
          let mut reply = match request["method"].as_str().unwrap() {
            "auth.login_with_api_key" => json!({"result":true}),
            "privilege.become_readonly" => {
              restricted = response.get("result") == Some(&Value::Null);
              response.clone()
            }
            "system.info" => json!({"result":{}}),
            "pool.create" => {
              assert!(restricted);
              json!({"error":{"code":-32000,"data":{"error":13}}})
            }
            method => panic!("unexpected method: {method}"),
          };
          reply["id"] = request["id"].clone();
          socket.send(Message::Text(reply.to_string().into())).await.unwrap();
        }
      });
      let server = Server::new("test".into(), format!("http://{address}").parse().unwrap()).unwrap();
      let mut client = Client::connect(&server, "test").await.unwrap();
      assert_eq!(
        restrict(&mut client, super::super::Version::V25_10).await.unwrap(),
        "Read-only not enforced: API 25.10"
      );
      assert_eq!(restrict(&mut client, super::super::Version::V27).await.ok(), expected);
      if expected.is_some() {
        assert!(client.call("system.info", json!([])).await.unwrap().is_object());
      }
      if expected == Some("Read-only enforced") {
        assert!(matches!(
          client.call("pool.create", json!([])).await,
          Err(Error::Rpc {
            errno: Some(13),
            ..
          })
        ));
      }
      drop(client);
      peer.await.unwrap();
    }
  }

  #[tokio::test]
  async fn it_verifies_server_proofs_and_rejects_malformed_or_denied_exchanges() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    for failure in ["", "proof", "challenge", "AUTH_ERR", "EXPIRED", "DENIED"] {
      let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
      let address = listener.local_addr().unwrap();
      let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        let mut session = server_session();
        for step in 0..2 {
          let request: Value = serde_json::from_str(socket.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
          assert_eq!(request["method"], "auth.login_ex");
          assert_eq!(request["params"][0]["mechanism"], "SCRAM");
          let mut result = reply(&mut session, &request);
          if step == 0 && ["AUTH_ERR", "EXPIRED", "DENIED"].contains(&failure) {
            result = json!({"response_type":failure});
          } else if step == 0 && failure == "challenge" {
            result["rfc_str"] = json!("r=wrong,s=bad,i=4096");
          } else if step == 1 && failure == "proof" {
            result["rfc_str"] = json!("v=AAAA");
          }
          socket
            .send(Message::Text(
              json!({"id":request["id"],"result":result}).to_string().into(),
            ))
            .await
            .unwrap();
          if step == 0 && !["", "proof"].contains(&failure) {
            break;
          }
        }
      });
      let server = Server::new("test".into(), format!("http://{address}").parse().unwrap())
        .unwrap()
        .with_api_version(super::super::Version::V27)
        .with_username("test".into());
      let result = Client::connect(&server, "1-testapikey").await;
      assert_eq!(result.is_ok(), failure.is_empty(), "{failure}");
      peer.await.unwrap();
    }
  }
}
