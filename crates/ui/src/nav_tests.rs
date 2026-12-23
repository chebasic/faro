use super::*;
use crate::demo::{self, Demo, DemoState};
use faro_api::{Backend, Phase, Progress};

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
fn one_game_shares_its_row_with_the_system_cards() {
    let shelf = Nav::shelf(&snapshot(State::Ready, signed_in(), 1));
    assert_eq!(shelf.len(), 1);
    assert_eq!(shelf[0].len(), 5);
}

#[test]
fn six_games_leave_the_system_cards_below() {
    let s = snapshot(State::Ready, signed_in(), 6);
    let shelf = Nav::shelf(&s);
    assert_eq!((shelf.len(), shelf[0].len(), shelf[1].len()), (2, 6, 4));
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Right; 9]);
    assert_eq!(nav.position(), (0, 5));
    press(&mut nav, &s, &[Input::Down]);
    assert_eq!(nav.position(), (1, 3));
    assert_eq!(nav.tile(), &Tile::Quit);
    press(&mut nav, &s, &[Input::Down, Input::Up]);
    assert_eq!(nav.position(), (0, 3));
}

#[test]
fn the_backdrop_stays_while_a_system_card_has_focus() {
    let s = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Right]);
    assert_eq!(nav.tile(), &Tile::Account);
    assert_eq!(nav.backdrop, s.games[0].id);
}

#[test]
fn up_reaches_the_capsule_and_down_comes_back() {
    let s = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Up]);
    assert!(nav.on_capsule);
    press(&mut nav, &s, &[Input::Accept]);
    assert_eq!(nav.panel(), Some(&Panel::Account));
    press(&mut nav, &s, &[Input::Back, Input::Down]);
    assert!(!nav.on_capsule && nav.panel().is_none());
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
    press(&mut nav, &s, &[Input::Menu, Input::Down, Input::Accept]);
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
    press(&mut nav, &working, &[Input::Menu, Input::Down]);
    assert_eq!(focused_row(&nav, &working), RowId::Cancel);
    nav.sync(&ready);
    assert_eq!(focused_row(&nav, &ready), RowId::Verify);

    // A confirmation about finished work closes by itself.
    let mut nav = Nav::new(&working);
    press(
        &mut nav,
        &working,
        &[Input::Menu, Input::Down, Input::Accept],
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
    assert_eq!(&Nav::shelf(&one)[r][c], nav.tile());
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
        assert!(faro_launcher::LANGUAGES.contains(code), "{name}");
    }
}
