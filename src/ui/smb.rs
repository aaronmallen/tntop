use ratatui::{
  Frame,
  crossterm::event::KeyCode,
  layout::{Constraint, Layout},
  widgets::{Clear, Paragraph, Row, Table, TableState},
};

use super::{Ui, view::panel};
use crate::client::State;

#[derive(Default)]
pub(super) struct View {
  details: bool,
  offset: usize,
  horizontal: u16,
  row: usize,
  selected: Option<String>,
}

pub(super) fn handle(ui: &mut Ui, key: KeyCode) -> bool {
  let view = &mut ui.smb;
  match key {
    KeyCode::Left if view.details => view.horizontal = view.horizontal.saturating_sub(8),
    KeyCode::Right if view.details => view.horizontal = view.horizontal.saturating_add(8),
    KeyCode::Enter => {
      view.details = !view.details;
      view.offset = 0;
    }
    KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End => {
      let row = if view.details { &mut view.offset } else { &mut view.row };
      *row = match key {
        KeyCode::Up => row.saturating_sub(1),
        KeyCode::Down => row.saturating_add(1),
        KeyCode::PageUp => row.saturating_sub(10),
        KeyCode::PageDown => row.saturating_add(10),
        KeyCode::Home => 0,
        _ => usize::MAX,
      };
      if !view.details {
        view.selected = None;
      }
    }
    _ => return false,
  }
  true
}

pub(super) fn draw(frame: &mut Frame, ui: &mut Ui) {
  let state = ui
    .sessions
    .get(ui.selected)
    .and_then(Option::as_ref)
    .map(|session| session.receiver.borrow().clone())
    .unwrap_or_default();
  render(frame, &state, &mut ui.smb, &ui.theme);
}

fn render(frame: &mut Frame, state: &State, view: &mut View, theme: &super::theme::Theme) {
  let block = panel(
    " SMB activity | B / Esc close | Enter files / sessions ",
    "net_box",
    theme,
  );
  let inner = block.inner(frame.area());
  frame.render_widget(Clear, frame.area());
  frame.render_widget(block.style(theme.style()), frame.area());
  let [body, status] = Layout::vertical([Constraint::Min(1), Constraint::Length(3)]).areas(inner);
  let sessions = state.smb().sessions().as_deref().unwrap_or_default();
  if let Some(index) = sessions
    .iter()
    .position(|session| Some(session.session_id()) == view.selected.as_ref())
  {
    view.row = index;
  } else if view.selected.is_some() {
    view.details = false;
  }
  view.row = view.row.min(sessions.len().saturating_sub(1));
  view.selected = sessions.get(view.row).map(|session| session.session_id().clone());
  if let Some(request) = state.smb_request() {
    let next = Some(if view.details {
      view.selected.clone().unwrap_or_default()
    } else {
      String::new()
    });
    request.send_if_modified(|value| {
      if *value == next {
        false
      } else {
        *value = next;
        true
      }
    });
  }
  if view.details {
    let text = if state.smb().details_for() == &view.selected && !state.smb().details().is_empty() {
      state
        .smb()
        .details()
        .iter()
        .map(|(level, value)| format!("{level}\n{}", serde_json::to_string_pretty(value).unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("\n")
    } else {
      "Waiting for open files and byte-range locks…".into()
    };
    view.offset = view
      .offset
      .min(text.lines().count().saturating_sub(body.height as usize));
    frame.render_widget(
      Paragraph::new(text).scroll((view.offset.min(u16::MAX as usize) as u16, view.horizontal)),
      body,
    );
  } else {
    let rows = sessions.iter().map(|session| {
      Row::new(vec![
        session.session_id().clone(),
        session.username().clone().unwrap_or("N/A".into()),
        session
          .hostname()
          .as_ref()
          .or(session.remote_machine().as_ref())
          .cloned()
          .unwrap_or("N/A".into()),
      ])
    });
    let mut selection = TableState::default().with_selected(view.selected.as_ref().map(|_| view.row));
    frame.render_stateful_widget(
      Table::new(
        rows,
        [Constraint::Length(20), Constraint::Length(20), Constraint::Min(10)],
      )
      .header(Row::new(["SESSION", "USER", "CLIENT"]))
      .highlight_symbol("> ")
      .row_highlight_style(
        theme
          .style()
          .fg(theme.color("selected_fg"))
          .bg(theme.color("selected_bg")),
      ),
      body,
      &mut selection,
    );
  }
  let mut text = state
    .smb()
    .error()
    .as_ref()
    .or(state.error().as_ref())
    .map(|error| format!("STALE / unavailable: {error}"))
    .unwrap_or_else(|| match state.smb().service().as_deref() {
      Some("STOPPED") => "SMB service stopped".into(),
      Some("RUNNING") if sessions.is_empty() => "SMB running: no active sessions".into(),
      Some(service) => format!("SMB service: {service}"),
      None => "Service state unavailable (SERVICE_READ); sessions need SHARING_SMB_READ".into(),
    });
  text.push_str("\nRefresh 10s while open; arrows / PageUp / PageDown scroll.");
  frame.render_widget(Paragraph::new(text), status);
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn it_preserves_session_selection_and_leaves_removed_session_details() {
    let mut view = View::default();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 24)).unwrap();
    for removed in [false, true] {
      let state = crate::client::fixtures::with_smb(removed, "RUNNING", None);
      terminal
        .draw(|frame| render(frame, &state, &mut view, &Default::default()))
        .unwrap();
      if removed {
        assert!(view.selected.is_none());
        assert!(!view.details);
        let text: String = terminal
          .backend()
          .buffer()
          .content
          .iter()
          .map(|cell| cell.symbol())
          .collect();
        assert!(text.contains("no active sessions"));
      } else {
        assert_eq!(view.selected.as_deref(), Some("1"));
        view.details = true;
      }
    }
  }

  #[test]
  fn it_distinguishes_a_stopped_service_from_denied_access() {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(70, 24)).unwrap();
    for (service, error, expected) in [
      ("STOPPED", None, "SMB service stopped"),
      (
        "RUNNING",
        Some("SHARING_SMB_READ denied"),
        "STALE / unavailable: SHARING_SMB_READ denied",
      ),
    ] {
      let state = crate::client::fixtures::with_smb(true, service, error);
      terminal
        .draw(|frame| render(frame, &state, &mut View::default(), &Default::default()))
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
}
