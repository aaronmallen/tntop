use super::Ui;
use crate::{client::State, config::Settings};

pub(super) fn names(state: &State, filter: &str) -> Vec<String> {
  let (exclude, filter) = filter
    .strip_prefix("exclude=")
    .map_or((false, filter), |filter| (true, filter));
  state
    .history()
    .back()
    .into_iter()
    .flat_map(|metrics| metrics.pools().keys())
    .chain(state.pools().iter().map(|pool| pool.name()))
    .filter(|name| filter.trim().is_empty() || (filter.split_whitespace().any(|part| name.contains(part)) != exclude))
    .cloned()
    .collect::<std::collections::BTreeSet<_>>()
    .into_iter()
    .collect()
}

pub(super) fn cycle(ui: &mut Ui, settings: &Settings, backwards: bool) {
  let names = ui
    .sessions
    .get(ui.selected)
    .and_then(Option::as_ref)
    .map(|session| names(&session.receiver.borrow(), settings.disks_filter()))
    .unwrap_or_default();
  if names.is_empty() {
    ui.pool = None;
    return;
  }
  let index = ui
    .pool
    .as_ref()
    .and_then(|selected| names.iter().position(|name| name == selected));
  let next = index.map_or(0, |index| {
    (index + if backwards { names.len() - 1 } else { 1 }) % names.len()
  });
  ui.pool = Some(names[next].clone());
}

pub(super) fn draw(frame: &mut ratatui::Frame, ui: &mut Ui, settings: &Settings) {
  use ratatui::{
    text::Line,
    widgets::{Clear, Paragraph, Wrap},
  };
  let state = ui
    .sessions
    .get(ui.selected)
    .and_then(Option::as_ref)
    .map(|session| session.receiver.borrow().clone())
    .unwrap_or_default();
  let names = names(&state, settings.disks_filter());
  if !ui.pool.as_ref().is_some_and(|name| names.contains(name)) {
    ui.pool = names.first().cloned();
  }
  let mut lines = vec![Line::from("[ / ] pool | Up / Down scroll | Esc close")];
  if let Some(error) = state.pools_error().as_ref().or(state.error().as_ref()) {
    lines.push(Line::from(format!("STALE / unavailable: {error}")));
  }
  if let Some(pool) = state.pools().iter().find(|pool| Some(pool.name()) == ui.pool.as_ref()) {
    lines.push(Line::from(format!(
      "{}: {} | healthy: {}",
      pool.name(),
      pool.status(),
      pool.healthy()
    )));
    lines.push(Line::from(
      pool.status_detail().as_deref().unwrap_or("No status detail"),
    ));
    lines.push(Line::from(
      pool
        .scan()
        .as_ref()
        .map(|scan| scan.summary())
        .unwrap_or("No scan reported".into()),
    ));
    lines.push(Line::from(
      pool
        .expand()
        .as_ref()
        .map(|expand| expand.summary())
        .unwrap_or("No expansion reported".into()),
    ));
    lines.push(Line::from("Vdev I/O: rates over the last refresh; errors are counts"));
    for (depth, node) in pool.vdevs() {
      lines.push(Line::from(format!(
        "{}{} [{}] {}",
        "  ".repeat(depth),
        node.name(),
        node.guid(),
        node.state()
      )));
      lines.push(Line::from(match node.rates() {
        Some([read, write, read_ops, write_ops]) => format!(
          "  R {}/s W {}/s | R {read_ops:.1} ops/s W {write_ops:.1} ops/s",
          super::view::bytes(*read, settings.base_10_sizes()),
          super::view::bytes(*write, settings.base_10_sizes())
        ),
        None => "  I/O rates N/A (waiting for two samples)".into(),
      }));
      lines.push(Line::from(format!(
        "  Errors: read {} write {} checksum {}",
        node.stats().read_errors(),
        node.stats().write_errors(),
        node.stats().checksum_errors()
      )));
    }
    if pool.topology().is_none() {
      lines.push(Line::from("Vdev topology unavailable"));
    }
  } else {
    lines.push(Line::from("Pool health unavailable; requires API 27 and POOL_READ"));
  }
  let area = frame.area();
  let Some(super::menu::Menu::Storage(offset)) = &mut ui.menu else {
    return;
  };
  *offset = (*offset).min(lines.len().saturating_sub(1));
  frame.render_widget(Clear, area);
  frame.render_widget(
    Paragraph::new(lines)
      .style(ui.theme.style())
      .block(super::view::panel(" pool details ", "mem_box", &ui.theme))
      .wrap(Wrap {
        trim: false,
      })
      .scroll(((*offset).min(u16::MAX as usize) as u16, 0)),
    area,
  );
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn it_keeps_offline_pools_selectable_and_shows_scan_details() {
    let state = crate::client::fixtures::with_pool_status();
    assert!(names(&state, "").contains(&"offline".into()));
    let (_, receiver) = tokio::sync::watch::channel(state);
    let mut ui = Ui::default();
    ui.sessions.push(Some(super::super::Session {
      interval: tokio::sync::watch::channel(2000).0,
      receiver,
      task: tokio::spawn(std::future::pending()),
    }));
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 24)).unwrap();
    for (name, expected) in [
      ("offline", "OFFLINE"),
      ("storage_share", "RESILVER: SCANNING 50.0% ~10s left"),
    ] {
      ui.pool = Some(name.into());
      ui.menu = Some(super::super::menu::Menu::Storage(0));
      terminal
        .draw(|frame| draw(frame, &mut ui, &Settings::default()))
        .unwrap();
      let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
      assert!(text.contains(expected));
    }
  }

  #[tokio::test]
  async fn it_filters_pools_cycles_both_ways_and_handles_missing_selections() {
    let state = crate::client::fixtures::state();
    assert_eq!(names(&state, "storage"), vec!["storage_share"]);
    assert_eq!(names(&state, "exclude=boot"), vec!["storage_share"]);
    assert_eq!(names(&state, "boot storage"), vec!["boot-pool", "storage_share"]);
    assert!(names(&state, "missing").is_empty());
    let (_, receiver) = tokio::sync::watch::channel(state);
    let mut ui = Ui::default();
    ui.sessions.push(Some(super::super::Session {
      interval: tokio::sync::watch::channel(2000).0,
      receiver,
      task: tokio::spawn(std::future::pending()),
    }));
    let settings = Settings::default();
    for (backwards, expected) in [(false, "boot-pool"), (true, "storage_share"), (false, "boot-pool")] {
      cycle(&mut ui, &settings, backwards);
      assert_eq!(ui.pool.as_deref(), Some(expected));
    }
    ui.pool = Some("removed".into());
    cycle(&mut ui, &settings, false);
    assert_eq!(ui.pool.as_deref(), Some("boot-pool"));
    cycle(
      &mut ui,
      &settings
        .with_preference("disks_filter", serde_json::json!("missing"))
        .unwrap(),
      false,
    );
    assert!(ui.pool.is_none());
  }
}
