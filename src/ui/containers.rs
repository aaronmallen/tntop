use ratatui::{
  Frame,
  crossterm::event::KeyCode,
  layout::{Constraint, Layout},
  text::Line,
  widgets::{Clear, Paragraph, Row, Table, TableState},
};

use super::{Ui, input::Input, view::panel};
use crate::client::State;

#[derive(Default)]
pub(super) struct View {
  details: bool,
  filter: String,
  input: Option<Input>,
  row: usize,
  selected: Option<u64>,
}

pub(super) fn handle(ui: &mut Ui, key: KeyCode) -> bool {
  let view = &mut ui.containers;
  if let Some(input) = &mut view.input {
    match key {
      KeyCode::Esc => view.input = None,
      KeyCode::Enter => {
        view.filter = input.value.to_string();
        view.input = None;
        view.selected = None;
        view.row = 0;
      }
      _ => input.handle(key),
    }
    return true;
  }
  match key {
    KeyCode::Char('/' | 'f') => view.input = Some(Input::new(&view.filter)),
    KeyCode::Delete => view.filter.clear(),
    KeyCode::Enter => view.details = !view.details,
    KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End => {
      view.row = match key {
        KeyCode::Up => view.row.saturating_sub(1),
        KeyCode::Down => view.row.saturating_add(1),
        KeyCode::PageUp => view.row.saturating_sub(10),
        KeyCode::PageDown => view.row.saturating_add(10),
        KeyCode::Home => 0,
        _ => usize::MAX,
      };
      view.selected = None;
    }
    _ => return false,
  }
  true
}

pub(super) fn draw(frame: &mut Frame, ui: &mut Ui, settings: &crate::config::Settings) {
  let state = ui
    .sessions
    .get(ui.selected)
    .and_then(Option::as_ref)
    .map(|session| session.receiver.borrow().clone())
    .unwrap_or_default();
  render(
    frame,
    &state,
    &mut ui.containers,
    &ui.theme,
    (settings.update_ms().div_ceil(1000) * 3).max(20),
  );
}

fn render(frame: &mut Frame, state: &State, view: &mut View, theme: &super::theme::Theme, stale_seconds: u64) {
  let block = panel(" LXC containers | L / Esc close ", "proc_box", theme);
  let inner = block.inner(frame.area());
  frame.render_widget(Clear, frame.area());
  frame.render_widget(block.style(theme.style()), frame.area());
  let [header, table, details, status] = Layout::vertical([
    Constraint::Length(1),
    Constraint::Min(2),
    Constraint::Length(if view.details { 9 } else { 0 }),
    Constraint::Length(2),
  ])
  .areas(inner);
  if let Some(input) = &view.input {
    input.draw(frame, header, true);
  } else {
    frame.render_widget(
      Paragraph::new(format!("/ filter: {} | Enter details | arrows select", view.filter)),
      header,
    );
  }
  let filter = view.filter.to_lowercase();
  let mut rows: Vec<_> = state
    .containers()
    .iter()
    .flatten()
    .filter(|container| container.name().to_lowercase().contains(&filter))
    .collect();
  rows.sort_by_key(|container| container.id());
  if let Some(index) = rows.iter().position(|container| Some(*container.id()) == view.selected) {
    view.row = index;
  }
  view.row = view.row.min(rows.len().saturating_sub(1));
  view.selected = rows.get(view.row).map(|container| *container.id());
  let metrics_stale = state
    .container_metrics_updated_at()
    .is_none_or(|time| time.elapsed().as_secs() > stale_seconds)
    || state.container_metrics_error().is_some()
    || state.error().is_some();
  let data = rows.iter().map(|container| {
    let metrics = state
      .container_metrics()
      .get(container.id())
      .filter(|_| container.state() == "RUNNING" && !metrics_stale);
    Row::new(vec![
      container.name().clone(),
      container.state().into(),
      number(metrics.and_then(|metrics| metrics.cpu())),
      number(metrics.and_then(|metrics| metrics.value("mem_usage", "mem_usage_ram_mib"))),
      number(metrics.and_then(|metrics| metrics.value("io", "io_read_kib_s"))),
      number(metrics.and_then(|metrics| metrics.value("io", "io_write_kib_s"))),
    ])
  });
  let mut selection = TableState::default().with_selected(view.selected.map(|_| view.row));
  frame.render_stateful_widget(
    Table::new(
      data,
      [
        Constraint::Min(10),
        Constraint::Length(9),
        Constraint::Length(7),
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Length(10),
      ],
    )
    .header(Row::new(["NAME", "STATE", "CPU %", "RAM MiB", "R KiB/s", "W KiB/s"]))
    .row_highlight_style(
      theme
        .style()
        .fg(theme.color("selected_fg"))
        .bg(theme.color("selected_bg")),
    )
    .highlight_symbol("> "),
    table,
    &mut selection,
  );
  if let Some(container) = rows.get(view.row) {
    let metrics = state
      .container_metrics()
      .get(container.id())
      .filter(|_| container.state() == "RUNNING" && !metrics_stale);
    let mut lines = vec![
      Line::from(format!(
        "{} | ID {} | {}",
        container.name(),
        container.id(),
        container.state()
      )),
      Line::from("Pressure: time workloads spend waiting for resources."),
    ];
    for resource in ["cpu", "mem", "io"] {
      lines.push(Line::from(format!(
        "{} pressure (10s): some {}% full {}%",
        resource,
        number(metrics.and_then(|metrics| metrics.value(
          &format!("{resource}_some_pressure"),
          &format!("{resource}_some_pressure_some_10_percentage")
        ))),
        number(metrics.and_then(|metrics| metrics.value(
          &format!("{resource}_full_pressure"),
          &format!("{resource}_full_pressure_full_10_percentage")
        )))
      )));
    }
    lines.push(Line::from(format!(
      "CPU throttled: {}% | duration {} ms",
      number(metrics.and_then(|metrics| metrics.value("throttled", "throttled_throttled_percentage"))),
      number(metrics.and_then(|metrics| metrics.value("throttled_duration", "throttled_duration_duration_ms")))
    )));
    frame.render_widget(Paragraph::new(lines), details);
  }
  let status_text = state
    .containers_error()
    .as_deref()
    .or(state.container_metrics_error().as_deref())
    .or(state.error().as_deref())
    .map(|error| format!("STALE / unavailable: {error}"))
    .unwrap_or_else(|| {
      if rows.is_empty() {
        "No matching LXC containers".into()
      } else if metrics_stale {
        "Metrics unavailable / stale; requires CONTAINER_READ".into()
      } else {
        "LXC metrics: CPU %, memory MiB, disk rates KiB/s".into()
      }
    });
  frame.render_widget(Paragraph::new(status_text), status);
}

fn number(value: Option<f64>) -> String {
  value.map(|value| format!("{value:.1}")).unwrap_or("N/A".into())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn it_maps_metrics_by_id_and_keeps_selection_through_lifecycle_changes() {
    let mut view = View {
      details: true,
      ..Default::default()
    };
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 24)).unwrap();
    for removed in [false, true] {
      let state = crate::client::fixtures::with_containers(removed);
      terminal
        .draw(|frame| render(frame, &state, &mut view, &Default::default(), 20))
        .unwrap();
      let text: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect();
      assert!(text.contains("STOPPED"));
      if removed {
        assert_eq!(view.selected, Some(16));
        assert!(!text.contains("running"));
      } else {
        assert_eq!(view.selected, Some(15));
        for expected in ["5.0", "28.0", "12.0", "N/A", "Pressure:", "CPU throttled: 1.0"] {
          assert!(text.contains(expected), "{expected}");
        }
      }
    }
  }
}
