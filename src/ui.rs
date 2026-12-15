mod apps;
mod banner;
mod clock;
mod containers;
mod display;
mod help;
mod input;
mod layout;
mod manager;
mod menu;
mod mouse;
mod network;
mod options;
mod preset;
mod smb;
mod storage;
mod theme;
mod update;
mod view;

use std::{
  io::IsTerminal,
  path::Path,
  time::{Duration, Instant},
};

pub(crate) use banner::Banner;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use theme::Theme;
use tokio::sync::watch;

use crate::{client, config::Settings};

#[derive(Debug, thiserror::Error)]
pub enum Error {
  #[error(transparent)]
  Client(#[from] client::Error),
  #[error(transparent)]
  Configuration(#[from] crate::config::Error),
  #[error(transparent)]
  Credentials(#[from] crate::credentials::Error),
  #[error(transparent)]
  Io(#[from] std::io::Error),
  #[error("tntop requires an interactive terminal")]
  NoTerminal,
  #[error(transparent)]
  Theme(#[from] theme::Error),
  #[error("no configured server named {0}")]
  UnknownServer(String),
}

struct Session {
  interval: watch::Sender<u64>,
  receiver: watch::Receiver<client::State>,
  task: tokio::task::JoinHandle<()>,
}

impl Drop for Session {
  fn drop(&mut self) {
    self.task.abort();
  }
}

#[derive(Default)]
struct Ui {
  smb: smb::View,
  containers: containers::View,
  background: Option<ratatui::buffer::Buffer>,
  app_row: usize,
  app_selected: Option<String>,
  app_details: bool,
  app_follow: Option<String>,
  app_paused: Option<client::State>,
  app_page: usize,
  dialog: Option<manager::Dialog>,
  discovery: Option<tokio::task::JoinHandle<Result<String, client::Error>>>,
  filter: String,
  filtering: Option<input::Input>,
  net_baselines: std::collections::HashMap<(usize, String), (f64, f64)>,
  message: Option<String>,
  notice: Option<(String, Instant)>,
  menu: Option<menu::Menu>,
  menu_parent: Option<usize>,
  interval_repeat: Option<(KeyCode, Instant, u8)>,
  options: options::Options,
  hits: Vec<(ratatui::layout::Rect, mouse::Action)>,
  picker: bool,
  preset: Option<usize>,
  pool: Option<String>,
  selected: usize,
  sessions: Vec<Option<Session>>,
  theme: Theme,
  update: update::Update,
}

impl Drop for Ui {
  fn drop(&mut self) {
    if let Some(task) = &self.discovery {
      task.abort();
    }
  }
}

pub async fn run(
  settings: &Settings,
  config_path: &Path,
  server: Option<&str>,
  preset: Option<usize>,
) -> Result<(), Error> {
  let mut settings = settings.clone();
  if let Some(index) = preset {
    settings = settings.with_preset(index)?;
  }
  let presets = settings.presets()?;
  let preset = preset
    .filter(|index| presets.get(*index).is_some_and(|preset| preset.same_layout(&settings)))
    .or_else(|| presets.iter().position(|preset| preset.same_layout(&settings)));
  let selected = select(&settings, server)?;
  if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
    return Err(Error::NoTerminal);
  }
  let mut ui = Ui {
    smb: Default::default(),
    containers: Default::default(),
    background: None,
    app_row: 0,
    app_selected: None,
    app_details: false,
    app_follow: None,
    app_paused: None,
    app_page: 1,
    dialog: None,
    discovery: None,
    filter: String::new(),
    filtering: None,
    net_baselines: Default::default(),
    message: None,
    notice: None,
    menu: None,
    menu_parent: None,
    interval_repeat: None,
    options: Default::default(),
    hits: Vec::new(),
    picker: selected.is_none(),
    preset,
    pool: None,
    selected: selected.unwrap_or(0),
    sessions: (0..settings.servers().len()).map(|_| None).collect(),
    theme: load_theme(&settings, config_path)?,
    update: Default::default(),
  };
  if let Some(parent) = config_path.parent() {
    std::fs::create_dir_all(parent)?;
  }
  let logging = crate::logger::Logger::redirect(&config_path.with_file_name("tntop.log"), settings.log_level())?;
  let mut baseline = settings.clone();
  let result = run_terminal(&mut ui, &mut settings, config_path, &mut baseline).await;
  let _ = ratatui::crossterm::execute!(std::io::stdout(), event::DisableMouseCapture);
  ratatui::restore();
  ui.update.stop().await;
  drop(logging);
  result?;
  if settings.save_on_exit() {
    crate::config::save_preferences(config_path, &baseline, &settings)?;
  }
  Ok(())
}

fn load_theme(settings: &Settings, config_path: &Path) -> Result<Theme, Error> {
  let path = if settings.force_tty() {
    Some(Path::new("TTY"))
  } else {
    settings.theme().as_deref()
  };
  Ok(Theme::load(path, config_path)?.with_background(settings.theme_background()))
}

fn apply_preferences(
  ui: &mut Ui,
  settings: &mut Settings,
  config_path: &Path,
  mut candidate: Settings,
) -> Result<(), Error> {
  candidate.validate()?;
  let theme = load_theme(&candidate, config_path)?;
  let presets = candidate.presets()?;
  ui.preset = ui
    .preset
    .filter(|index| presets.get(*index).is_some_and(|preset| preset.same_layout(&candidate)));
  *candidate.servers_mut() = settings.servers().clone();
  for session in ui.sessions.iter().flatten() {
    session.interval.send_if_modified(|interval| {
      let next = candidate.update_ms().max(2000);
      if *interval == next {
        return false;
      }
      *interval = next;
      true
    });
  }
  *settings = candidate;
  crate::logger::Logger::set_level(settings.log_level());
  ui.theme = theme;
  Ok(())
}

async fn run_terminal(
  ui: &mut Ui,
  settings: &mut Settings,
  config_path: &Path,
  baseline: &mut Settings,
) -> Result<(), Error> {
  let mut terminal = ratatui::try_init()?;
  if !ui.picker {
    draw(&mut terminal, ui, settings)?;
    if let Err(error) = manager::open(ui, settings).await {
      ui.picker = true;
      ui.message = Some(error.to_string());
    }
  }
  let mut redraw = Instant::now();
  let mut mouse_enabled = false;
  loop {
    if ui
      .notice
      .as_ref()
      .is_some_and(|(_, deadline)| *deadline <= Instant::now())
    {
      ui.notice = None;
      redraw = Instant::now();
    }
    if ui.update.poll().await {
      redraw = Instant::now();
    }
    if mouse_enabled == settings.disable_mouse() {
      if settings.disable_mouse() {
        ratatui::crossterm::execute!(std::io::stdout(), event::DisableMouseCapture)?;
      } else {
        ratatui::crossterm::execute!(std::io::stdout(), event::EnableMouseCapture)?;
      }
      mouse_enabled = !settings.disable_mouse();
    }
    if ui.discovery.as_ref().is_some_and(|task| task.is_finished()) {
      let result = ui.discovery.take().unwrap().await;
      match result {
        Ok(Ok(fingerprint)) => {
          ui.dialog = Some(manager::Dialog::Trust {
            fingerprint,
          })
        }
        Ok(Err(error)) => ui.message = Some(error.to_string()),
        Err(error) => ui.message = Some(error.to_string()),
      }
      redraw = Instant::now();
    }
    if redraw <= Instant::now() {
      draw(&mut terminal, ui, settings)?;
      redraw = Instant::now() + Duration::from_millis(settings.update_ms());
      if let Some((_, deadline)) = ui.notice {
        redraw = redraw.min(deadline);
      }
    }
    if event::poll(Duration::ZERO)? {
      let event = event::read()?;
      redraw = Instant::now();
      let key = match event {
        Event::Key(key) => key,
        Event::Mouse(event) => match mouse::key(ui, event, settings.disable_mouse()) {
          Some(key) => key,
          None => continue,
        },
        _ => continue,
      };
      if key.kind == KeyEventKind::Release {
        continue;
      }
      let interval = interval_value(ui, settings.update_ms(), key.code, Instant::now());
      if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return Ok(());
      }
      if ui.discovery.is_some() {
        if key.code == KeyCode::Esc {
          ui.discovery.take().unwrap().abort();
          ui.message = None;
        }
        continue;
      }
      if ui.dialog.is_some() {
        if let Err(error) = manager::handle(ui, settings, config_path, key.code).await {
          ui.message = Some(error.to_string());
        }
        continue;
      }
      if apps::edit_filter(ui, key.code) {
        continue;
      }
      let key = ratatui::crossterm::event::KeyEvent {
        code: navigation(ui, settings, key.code),
        ..key
      };
      if ui.menu == Some(menu::Menu::Options) && options::handle(ui, settings, config_path, key.code) {
        continue;
      }
      if key.code == KeyCode::Char('r') && key.modifiers.contains(KeyModifiers::CONTROL) {
        let result = crate::config::load(config_path)
          .map_err(Error::from)
          .and_then(|candidate| apply_preferences(ui, settings, config_path, candidate));
        match result {
          Ok(()) => {
            *baseline = settings.clone();
            ui.message = None;
            ui.notice = Some(("Preferences reloaded.".into(), Instant::now() + Duration::from_secs(5)));
          }
          Err(error) => ui.message = Some(error.to_string()),
        }
        continue;
      }
      if matches!(ui.menu, Some(menu::Menu::Storage(_))) && matches!(key.code, KeyCode::Char('[' | ']')) {
        storage::cycle(ui, settings, key.code == KeyCode::Char('['));
        ui.menu = Some(menu::Menu::Storage(0));
        continue;
      }
      if ui.menu == Some(menu::Menu::Containers) && containers::handle(ui, key.code) {
        continue;
      }
      if ui.menu == Some(menu::Menu::Smb) && smb::handle(ui, key.code) {
        continue;
      }
      if let Some(quit) = menu::handle(ui, key.code) {
        if quit {
          return Ok(());
        }
        continue;
      }
      if !ui.picker && layout::handle(ui, settings, config_path, key.code) {
        continue;
      }
      if !ui.picker && preset::handle(ui, settings, config_path, key.code) {
        continue;
      }
      if !ui.picker && network::handle(ui, settings, config_path, key.code) {
        continue;
      }
      if !ui.picker && apps::handle(ui, settings, config_path, key.code) {
        continue;
      }
      match key.code {
        KeyCode::Char('+' | '-' | '=') => {
          let value = interval.unwrap();
          let result = settings
            .with_preference("update_ms", serde_json::json!(value))
            .map_err(Error::from)
            .and_then(|candidate| apply_preferences(ui, settings, config_path, candidate));
          match result {
            Ok(()) => {
              ui.message = None;
              ui.notice = Some((
                format!("Redraw {} ms; collection minimum 2000 ms.", settings.update_ms()),
                Instant::now() + Duration::from_secs(5),
              ));
            }
            Err(error) => ui.message = Some(error.to_string()),
          }
        }
        KeyCode::Char('q') => return Ok(()),
        KeyCode::Down if ui.picker => ui.selected = (ui.selected + 1) % settings.servers().len().max(1),
        KeyCode::Up if ui.picker => {
          ui.selected = (ui.selected + settings.servers().len().max(1) - 1) % settings.servers().len().max(1)
        }
        KeyCode::Enter if ui.picker => {
          let result = manager::open(ui, settings).await;
          if let Err(error) = result {
            ui.message = Some(error.to_string());
          }
        }
        KeyCode::Char('a') if ui.picker => {
          ui.message = None;
          ui.dialog = Some(manager::Dialog::Add {
            field: 0,
            values: Default::default(),
          });
        }
        KeyCode::Char('d') if ui.picker && !settings.servers().is_empty() => {
          ui.message = None;
          ui.dialog = Some(manager::Dialog::Delete);
        }
        KeyCode::Char('e') if ui.picker && !settings.servers().is_empty() => {
          ui.message = None;
          ui.dialog = Some(manager::Dialog::Key {
            value: Default::default(),
          });
        }
        KeyCode::Char('U') if ui.picker && !settings.servers().is_empty() => {
          ui.message = None;
          ui.dialog = Some(manager::Dialog::Username {
            value: input::Input::new(settings.servers()[ui.selected].username().as_deref().unwrap_or("")),
          });
        }
        KeyCode::Char('t') if ui.picker && !settings.servers().is_empty() => manager::discover(ui, settings),
        KeyCode::Char(']') if !ui.picker => storage::cycle(ui, settings, false),
        KeyCode::Char('[') if !ui.picker => storage::cycle(ui, settings, true),
        _ => {}
      }
    }
    tokio::time::sleep(Duration::from_millis(16)).await;
  }
}

fn interval_value(ui: &mut Ui, current: u64, key: KeyCode, now: Instant) -> Option<u64> {
  if !matches!(key, KeyCode::Char('+' | '-' | '=')) {
    ui.interval_repeat = None;
    return None;
  }
  let previous = ui.interval_repeat.filter(|(last, _, _)| *last == key);
  let count = previous.map_or(1, |(_, _, count)| count.saturating_add(1).min(50));
  let rapid =
    count == 50 && previous.is_some_and(|(_, time, _)| now.duration_since(time) <= Duration::from_millis(200));
  ui.interval_repeat = Some((key, now, count));
  let value = if key == KeyCode::Char('-') {
    current
      .saturating_sub(if rapid && current >= 2000 { 1000 } else { 100 })
      .max(100)
  } else {
    current
      .saturating_add(if rapid && key == KeyCode::Char('+') && current <= 86399000 {
        1000
      } else {
        100
      })
      .min(86400000)
  };
  Some(value)
}

fn draw(terminal: &mut ratatui::DefaultTerminal, ui: &mut Ui, settings: &Settings) -> Result<(), Error> {
  use ratatui::crossterm::SynchronizedUpdate;
  let synchronize = settings.tty_sync() && !ui.theme.is_tty();
  let mut draw = || terminal.draw(|frame| view::draw(frame, ui, settings)).map(|_| ());
  if synchronize {
    std::io::stdout().sync_update(|_| draw())??;
  } else {
    draw()?;
  }
  Ok(())
}

fn navigation(ui: &Ui, settings: &Settings, key: KeyCode) -> KeyCode {
  if !settings.vim_keys()
    || ui.dialog.is_some()
    || ui.filtering.is_some()
    || (matches!(ui.menu, Some(menu::Menu::Help(_))) && key == KeyCode::Char('h'))
    || (ui.menu == Some(menu::Menu::Options) && ui.options.editing_text())
  {
    return key;
  }
  match key {
    KeyCode::Char('h') => KeyCode::Left,
    KeyCode::Char('j') => KeyCode::Down,
    KeyCode::Char('k') => KeyCode::Up,
    KeyCode::Char('l') => KeyCode::Right,
    _ => key,
  }
}

fn select(settings: &Settings, name: Option<&str>) -> Result<Option<usize>, Error> {
  match name {
    Some(name) => settings
      .servers()
      .iter()
      .position(|server| server.name() == name)
      .map(Some)
      .ok_or_else(|| Error::UnknownServer(name.into())),
    None if settings.servers().len() == 1 => Ok(Some(0)),
    None => Ok(None),
  }
}

#[cfg(test)]
mod tests {
  #[test]
  fn it_accelerates_repeated_interval_keys_and_keeps_bounds() {
    let mut ui = Ui::default();
    let now = Instant::now();
    assert_eq!(interval_value(&mut ui, 2000, KeyCode::Char('='), now), Some(2100));
    for index in 0..49 {
      assert_eq!(
        interval_value(
          &mut ui,
          2000,
          KeyCode::Char('+'),
          now + Duration::from_millis(index * 50)
        ),
        Some(2100)
      );
    }
    assert_eq!(
      interval_value(&mut ui, 2000, KeyCode::Char('+'), now + Duration::from_millis(2450)),
      Some(3000)
    );
    assert_eq!(
      interval_value(&mut ui, 86400000, KeyCode::Char('+'), now + Duration::from_millis(2500)),
      Some(86400000)
    );
    assert_eq!(
      interval_value(&mut ui, 2000, KeyCode::Char('+'), now + Duration::from_secs(3)),
      Some(2100)
    );
    for _ in 0..50 {
      interval_value(&mut ui, 2000, KeyCode::Char('-'), now + Duration::from_secs(4));
    }
    assert_eq!(
      interval_value(&mut ui, 2000, KeyCode::Char('-'), now + Duration::from_secs(4)),
      Some(1000)
    );
    assert_eq!(
      interval_value(&mut ui, 100, KeyCode::Char('-'), now + Duration::from_secs(4)),
      Some(100)
    );
    assert_eq!(
      interval_value(&mut ui, 2000, KeyCode::Char('r'), now + Duration::from_secs(4)),
      None
    );
    assert_eq!(
      interval_value(&mut ui, 2000, KeyCode::Char('-'), now + Duration::from_secs(4)),
      Some(1900)
    );
  }

  use super::*;

  mod navigation {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn it_keeps_help_reachable_and_preserves_text_input() {
      let mut ui = Ui::default();
      let settings = Settings::default();
      assert_eq!(navigation(&ui, &settings, KeyCode::Char('h')), KeyCode::Char('h'));
      let settings = settings.with_preference("vim_keys", serde_json::json!(true)).unwrap();
      for (letter, key) in [
        ('h', KeyCode::Left),
        ('j', KeyCode::Down),
        ('k', KeyCode::Up),
        ('l', KeyCode::Right),
      ] {
        assert_eq!(navigation(&ui, &settings, KeyCode::Char(letter)), key);
      }
      let help = navigation(&ui, &settings, KeyCode::Char('H'));
      menu::handle(&mut ui, help);
      assert_eq!(ui.menu, Some(menu::Menu::Help(0)));
      ui.filtering = Some(input::Input::default());
      assert_eq!(navigation(&ui, &settings, KeyCode::Char('j')), KeyCode::Char('j'));
      ui.filtering = None;
      ui.dialog = Some(manager::Dialog::Key {
        value: Default::default(),
      });
      assert_eq!(navigation(&ui, &settings, KeyCode::Char('k')), KeyCode::Char('k'));
    }
  }

  #[tokio::test]
  async fn it_reloads_preferences_without_replacing_sessions_and_rejects_bad_themes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    let mut settings = Settings::default();
    settings
      .servers_mut()
      .push(crate::config::Server::new("nas".into(), "http://nas.local".parse().unwrap()).unwrap());
    let (_, receiver) = watch::channel(client::State::default());
    let task = tokio::spawn(std::future::pending());
    let id = task.id();
    let mut ui = Ui::default();
    ui.sessions.push(Some(Session {
      interval: watch::channel(2000).0,
      receiver,
      task,
    }));
    std::fs::write(&path, "update_ms = 500\nsave_on_exit = false\n").unwrap();
    let candidate = crate::config::load(&path).unwrap();
    apply_preferences(&mut ui, &mut settings, &path, candidate).unwrap();
    assert_eq!(settings.update_ms(), 500);
    assert!(!settings.save_on_exit());
    assert_eq!(settings.servers().len(), 1);
    assert_eq!(ui.sessions[0].as_ref().unwrap().task.id(), id);
    let mut interval = ui.sessions[0].as_ref().unwrap().interval.subscribe();
    for (milliseconds, changed) in [(100, false), (2000, false), (3500, true), (86400000, true)] {
      let candidate = settings
        .with_preference("update_ms", serde_json::json!(milliseconds))
        .unwrap();
      apply_preferences(&mut ui, &mut settings, &path, candidate).unwrap();
      assert_eq!(interval.has_changed().unwrap(), changed);
      assert_eq!(*interval.borrow_and_update(), milliseconds.max(2000));
      assert_eq!(ui.sessions[0].as_ref().unwrap().task.id(), id);
    }
    for invalid in [99, 86400001] {
      assert!(
        settings
          .with_preference("update_ms", serde_json::json!(invalid))
          .is_err()
      );
    }
    std::fs::write(&path, "theme = 'missing.theme'\nupdate_ms = 1000\n").unwrap();
    let candidate = crate::config::load(&path).unwrap();
    assert!(apply_preferences(&mut ui, &mut settings, &path, candidate).is_err());
    assert_eq!(settings.update_ms(), 86400000);
    assert_eq!(ui.sessions[0].as_ref().unwrap().task.id(), id);
  }

  mod select {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn it_opens_only_a_single_or_explicitly_named_server() {
      let mut settings = Settings::default();
      assert_eq!(select(&settings, None).unwrap(), None);
      assert!(matches!(
        select(&settings, Some("missing")),
        Err(Error::UnknownServer(_))
      ));
      settings
        .servers_mut()
        .push(crate::config::Server::new("home".into(), "https://home.local".parse().unwrap()).unwrap());
      assert_eq!(select(&settings, None).unwrap(), Some(0));
      settings
        .servers_mut()
        .push(crate::config::Server::new("work".into(), "https://work.local".parse().unwrap()).unwrap());
      assert_eq!(select(&settings, None).unwrap(), None);
      assert_eq!(select(&settings, Some("work")).unwrap(), Some(1));
    }
  }
}
