use super::*;
use crate::demo::{self, Demo, DemoState};
use afk_api::{Backend, Phase, Progress};

fn snapshot(state: State, account: Account, games: usize) -> Snapshot {
    let mut s = Demo::new(demo::Options {
        games,
        ..demo::Options::default()
    })
    .snapshot();
    s.account = account;
    s.games[0].state = state;
    s
}

fn signed_in() -> Account {
    Account::SignedIn {
        name: None,
        region: Region::Eu,
    }
}

fn sent(effects: Vec<Effect>) -> Command {
    match effects.as_slice() {
        [Effect::Send(c)] => c.clone(),
        other => panic!("expected one command, got {other:?}"),
    }
}

fn rows(nav: &Nav, s: &Snapshot) -> Vec<RowId> {
    nav.panel_view(s)
        .expect("panel")
        .rows
        .iter()
        .map(|r| r.id)
        .collect()
}

fn focused_row(nav: &Nav, s: &Snapshot) -> RowId {
    let v = nav.panel_view(s).expect("panel");
    v.rows[v.focus].id
}

fn press(nav: &mut Nav, s: &Snapshot, inputs: &[Input]) -> Vec<Effect> {
    inputs.iter().flat_map(|i| nav.input(*i, s)).collect()
}

fn progress() -> Progress {
    Progress {
        phase: Phase::Downloading,
        done: 1,
        total: 2,
        bytes_per_second: 1,
    }
}

#[test]
fn the_shelf_holds_only_games() {
    let one = Nav::shelf(&snapshot(State::Ready, signed_in(), 1));
    assert_eq!(one, vec![vec!["wowf".to_string()]]);
    let s = snapshot(State::Ready, signed_in(), 6);
    assert_eq!(Nav::shelf(&s).concat().len(), 6);
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Right; 9]);
    assert_eq!(nav.position(), (0, 5));
}

#[test]
fn a_game_that_is_not_available_does_nothing() {
    let s = snapshot(State::Unavailable, signed_in(), 1);
    let mut nav = Nav::new(&s);
    assert!(press(&mut nav, &s, &[Input::Accept, Input::Menu]).is_empty());
    assert!(nav.panel().is_none());
}

#[test]
fn the_game_and_afk_have_menus_of_their_own() {
    use RowId::*;
    let s = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Menu]);
    assert_eq!(nav.panel(), Some(&Panel::GameMenu("wowf".into())));
    press(&mut nav, &s, &[Input::Back, Input::System]);
    assert_eq!(rows(&nav, &s), vec![Account, Settings, About, Quit]);
    let effects = press(
        &mut nav,
        &s,
        &[Input::Down, Input::Down, Input::Down, Input::Accept],
    );
    assert_eq!(effects, vec![Effect::Quit]);
}

#[test]
fn a_finished_download_leaves_a_notice() {
    let working = snapshot(State::Working(progress()), signed_in(), 1);
    let ready = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&working);
    assert!(nav.notices.list().is_empty());
    nav.sync(&ready);
    nav.sync(&ready);
    assert_eq!(nav.notices.unread(), 1);
    assert_eq!(nav.notices.list()[0].title, "Descarga completada");

    // Opening the menu reads it; it stays until it is cleared.
    press(
        &mut nav,
        &ready,
        &[Input::Up, Input::Left, Input::Accept],
    );
    assert_eq!((nav.notices.unread(), nav.notices.list().len()), (0, 1));
    let index = rows(&nav, &ready)
        .iter()
        .position(|r| *r == RowId::ClearNotices)
        .expect("row");
    nav.tap_row(index, &ready);
    assert!(nav.notices.list().is_empty());
}

#[test]
fn cancelled_work_is_not_announced_as_finished() {
    let working = snapshot(State::Working(progress()), signed_in(), 1);
    let ready = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&working);
    // A on a working game opens its options.
    press(
        &mut nav,
        &working,
        &[
            Input::Accept,
            Input::Down,
            Input::Accept,
            Input::Down,
            Input::Accept,
        ],
    );
    nav.sync(&ready);
    assert!(nav.notices.list().is_empty());
}

#[test]
fn up_reaches_the_top_bar_and_down_comes_back() {
    let s = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&s);
    let cases = [
        (vec![Input::Up], Top::Account, Panel::Account),
        (vec![Input::Up, Input::Left], Top::Notices, Panel::Notices),
        (
            vec![Input::Up, Input::Left, Input::Left],
            Top::System,
            Panel::System,
        ),
    ];
    for (inputs, top, panel) in cases {
        press(&mut nav, &s, &inputs);
        assert_eq!(nav.top, Some(top));
        press(&mut nav, &s, &[Input::Accept]);
        assert_eq!(nav.panel(), Some(&panel));
        press(&mut nav, &s, &[Input::Back, Input::Down]);
        assert!(nav.top.is_none() && nav.panel().is_none());
    }
}

#[test]
fn the_background_is_chosen_in_the_settings() {
    let s = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&s);
    nav.open(Panel::Settings, &s);
    assert_eq!(nav.background, Background::Game);
    let effects = nav.input(Input::Right, &s);
    assert_eq!(effects, vec![Effect::SavePreferences]);
    assert_eq!(nav.background, Background::Ember);
    press(&mut nav, &s, &[Input::Left, Input::Left]);
    assert_eq!(nav.background, Background::Rings);
}

#[test]
fn accept_on_a_game_depends_on_its_state() {
    let id = "wowf".to_string();
    let cases = [
        (State::Ready, Command::Play(id.clone())),
        (State::Paused(progress()), Command::Resume(id.clone())),
        (
            State::UpdateAvailable {
                version: "2".into(),
                download: 1,
            },
            Command::Update(id.clone()),
        ),
        (
            State::Failed {
                message: "x".into(),
                retry: Command::Verify(id.clone()),
            },
            Command::Verify(id.clone()),
        ),
    ];
    for (state, command) in cases {
        let s = snapshot(state, signed_in(), 1);
        assert_eq!(sent(Nav::new(&s).input(Input::Accept, &s)), command);
    }
    for state in [State::Launching, State::Running] {
        let s = snapshot(state, signed_in(), 1);
        let mut nav = Nav::new(&s);
        assert!(nav.input(Input::Accept, &s).is_empty());
        assert!(nav.panel().is_none());
    }
}

#[test]
fn playing_without_a_session_asks_to_sign_in() {
    for account in [Account::SignedOut, Account::Expired] {
        let s = snapshot(State::Ready, account, 1);
        let mut nav = Nav::new(&s);
        assert!(nav.input(Input::Accept, &s).is_empty());
        assert_eq!(nav.panel(), Some(&Panel::Account));
        assert_eq!(focused_row(&nav, &s), RowId::SignIn);
        assert_eq!(
            sent(nav.input(Input::Accept, &s)),
            Command::SignIn(Region::Eu)
        );
    }
}

#[test]
fn a_second_press_after_signing_in_does_not_cancel() {
    let out = snapshot(State::Ready, Account::SignedOut, 1);
    let waiting = snapshot(State::Ready, Account::SigningIn, 1);
    let mut nav = Nav::new(&out);
    press(&mut nav, &out, &[Input::Accept, Input::Accept]);
    nav.sync(&waiting);
    assert_eq!(focused_row(&nav, &waiting), RowId::Close);
    assert!(nav.input(Input::Accept, &waiting).is_empty());
}

#[test]
fn the_game_menu_offers_what_the_state_allows() {
    use RowId::*;
    let cases = [
        (State::NotInstalled, vec![Install, Close]),
        (State::Working(progress()), vec![Pause, Cancel, Close]),
        (State::Paused(progress()), vec![Resume, Cancel, Close]),
        (State::Ready, vec![Play, Verify, Close]),
        (State::Launching, vec![Close]),
        (State::Running, vec![Close]),
    ];
    for (state, expected) in cases {
        let s = snapshot(state, signed_in(), 1);
        let mut nav = Nav::new(&s);
        nav.input(Input::Menu, &s);
        assert_eq!(rows(&nav, &s), expected);
    }
}

#[test]
fn install_sends_the_chosen_options() {
    let s = snapshot(State::NotInstalled, Account::SignedOut, 1);
    let mut nav = Nav::new(&s);
    nav.input(Input::Accept, &s);
    assert_eq!(focused_row(&nav, &s), RowId::StartInstall);
    // Up to the language, one step forward, back down.
    press(
        &mut nav,
        &s,
        &[Input::Up, Input::Up, Input::Right, Input::Down, Input::Down],
    );
    let command = sent(nav.input(Input::Accept, &s));
    assert_eq!(
        command,
        Command::Install {
            game: "wowf".into(),
            folder: s.locations[0].path.clone(),
            region: Region::Eu,
            language: "esMX".into(),
            high_res: false,
        }
    );
    assert!(nav.panel().is_none());
}

#[test]
fn what_does_not_fit_cannot_be_installed() {
    let s = snapshot(State::NotInstalled, signed_in(), 1);
    let mut nav = Nav::new(&s);
    nav.input(Input::Accept, &s);
    // microSD (61 GB) with HighRes textures (90,3 GB).
    press(
        &mut nav,
        &s,
        &[Input::Up, Input::Up, Input::Up, Input::Right],
    );
    press(&mut nav, &s, &[Input::Down, Input::Down, Input::Right]);
    let view = nav.panel_view(&s).expect("panel");
    assert!(view.warning.starts_with("No cabe"), "{}", view.warning);
    let start = view.rows.iter().find(|r| r.id == RowId::StartInstall);
    assert!(!start.expect("button").enabled);
    // Down jumps over the disabled button.
    nav.input(Input::Down, &s);
    assert_eq!(focused_row(&nav, &s), RowId::Close);
    let index = view
        .rows
        .iter()
        .position(|r| r.id == RowId::StartInstall)
        .expect("button");
    assert!(nav.tap_row(index, &s).is_empty());
}

#[test]
fn cancel_and_sign_out_ask_first() {
    let s = snapshot(State::Working(progress()), signed_in(), 1);
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Accept, Input::Down, Input::Accept]);
    assert_eq!(focused_row(&nav, &s), RowId::No);
    let effects = press(&mut nav, &s, &[Input::Down, Input::Accept]);
    assert_eq!(sent(effects), Command::Cancel("wowf".into()));

    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Up, Input::Accept, Input::Accept]);
    assert_eq!(nav.panel(), Some(&Panel::ConfirmSignOut));
    assert_eq!(focused_row(&nav, &s), RowId::No);
    let effects = press(&mut nav, &s, &[Input::Down, Input::Accept]);
    assert_eq!(sent(effects), Command::SignOut);
}

#[test]
fn focus_survives_a_change_of_state() {
    let working = snapshot(State::Working(progress()), signed_in(), 1);
    let ready = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&working);
    press(&mut nav, &working, &[Input::Accept, Input::Down]);
    assert_eq!(focused_row(&nav, &working), RowId::Cancel);
    nav.sync(&ready);
    assert_eq!(focused_row(&nav, &ready), RowId::Verify);

    // A confirmation about finished work closes by itself.
    let mut nav = Nav::new(&working);
    press(
        &mut nav,
        &working,
        &[Input::Accept, Input::Down, Input::Accept],
    );
    nav.sync(&ready);
    assert_eq!(nav.panel(), Some(&Panel::GameMenu("wowf".into())));
}

#[test]
fn focus_survives_a_game_that_disappears() {
    let six = snapshot(State::Ready, signed_in(), 6);
    let one = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&six);
    press(&mut nav, &six, &[Input::Right; 5]);
    nav.sync(&one);
    let (r, c) = nav.position();
    assert_eq!(Nav::shelf(&one)[r][c], nav.tile());
}

#[test]
fn every_state_is_reachable_in_the_demo() {
    for state in DemoState::ALL {
        let s = Demo::new(demo::Options {
            state: *state,
            ..demo::Options::default()
        })
        .snapshot();
        assert!(!s.games.is_empty());
    }
}

#[test]
fn the_engine_has_every_language_on_offer() {
    for (code, name) in LANGUAGES {
        assert!(afk_launcher::LANGUAGES.contains(code), "{name}");
    }
}
