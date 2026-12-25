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
fn the_shelf_holds_the_users_games_and_a_way_to_add_more() {
    let one = Nav::shelf(&snapshot(State::Ready, signed_in(), 1));
    assert_eq!(one, vec![vec!["wowf".to_string(), ADD.to_string()]]);
    // Two of the six are not installed.
    let s = snapshot(State::Ready, signed_in(), 6);
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Right; 9]);
    assert_eq!((nav.position(), nav.tile()), ((0, 4), ADD));
    assert_eq!(Nav::catalog(&s).concat().len(), 6);
}

#[test]
fn a_game_that_is_not_available_does_nothing() {
    let s = snapshot(State::Unavailable, signed_in(), 1);
    let mut nav = Nav::new(&s);
    let effects = press(&mut nav, &s, &[Input::Accept, Input::Accept, Input::Menu]);
    assert!(effects.is_empty() && nav.catalog_open() && nav.panel().is_none());
    press(&mut nav, &s, &[Input::Back]);
    assert!(!nav.catalog_open());
}

#[test]
fn the_catalogue_is_walked_in_rows() {
    let mut s = snapshot(State::Ready, signed_in(), 1);
    for i in 0..9 {
        let mut game = s.games[0].clone();
        game.id = format!("other{i}");
        game.state = State::Unavailable;
        s.games.push(game);
    }
    let mut nav = Nav::new(&s);
    nav.open_catalog(&s);
    press(&mut nav, &s, &[Input::Right; 9]);
    assert_eq!(nav.pick_position(), (0, COLUMNS - 1));
    press(&mut nav, &s, &[Input::Down, Input::Down]);
    assert_eq!(nav.pick_position(), (1, 2));
    // A game that is already there is shown on the shelf.
    nav.tap_pick(0, 0, &s);
    assert_eq!((nav.catalog_open(), nav.tile()), (false, "wowf"));
}

#[test]
fn the_first_steps_end_with_a_game_on_the_shelf() {
    let out = snapshot(State::NotInstalled, Account::SignedOut, 1);
    let waiting = snapshot(State::NotInstalled, Account::SigningIn, 1);
    let signed = snapshot(State::NotInstalled, signed_in(), 1);
    let mut nav = Nav::new(&out);
    assert!(nav.is_new(&out) && !nav.is_new(&signed));
    nav.setup(Step::Welcome, &out);
    // There is nothing before the first one, nor a way around it.
    press(&mut nav, &out, &[Input::Back, Input::Menu, Input::System]);
    assert_eq!(nav.panel(), Some(&Panel::Setup(Step::Welcome)));
    press(&mut nav, &out, &[Input::Accept, Input::Accept]);
    assert_eq!(focused_row(&nav, &out), RowId::SignIn);
    press(&mut nav, &out, &[Input::Back]);
    assert_eq!(nav.panel(), Some(&Panel::Setup(Step::Checks)));
    press(&mut nav, &out, &[Input::Accept]);

    let command = sent(nav.input(Input::Accept, &out));
    assert_eq!(command, Command::SignIn(Region::Eu));
    nav.sync(&waiting);
    // A second press neither cancels nor goes on.
    assert!(nav.input(Input::Accept, &waiting).is_empty());
    assert_eq!(focused_row(&nav, &waiting), RowId::Waiting);

    let effects = nav.input(Input::Accept, &signed);
    assert_eq!(effects, vec![Effect::SavePreferences]);
    assert!(nav.welcomed && nav.choosing());
    let effects = press(&mut nav, &signed, &[Input::Accept, Input::Accept]);
    assert!(matches!(sent(effects), Command::Install { .. }));
    assert!(!nav.catalog_open());
    nav.sync(&snapshot(State::Working(progress()), signed_in(), 1));
    assert_eq!(nav.tile(), "wowf");
}

#[test]
fn the_first_steps_tell_what_is_missing() {
    let mut s = snapshot(State::NotInstalled, Account::SignedOut, 1);
    let mut nav = Nav::new(&s);
    nav.setup(Step::Checks, &s);
    let bad = |nav: &Nav, s: &Snapshot| {
        let notices = nav.panel_view(s).expect("panel").notices;
        notices.iter().filter(|n| n.tone == Tone::Bad).count()
    };
    assert_eq!(bad(&nav, &s), 0);
    s.games[0].protons.clear();
    s.browser = false;
    s.locations.clear();
    assert_eq!(bad(&nav, &s), 3);
    // It can go on all the same: a download needs none but the last.
    press(&mut nav, &s, &[Input::Accept]);
    assert_eq!(nav.panel(), Some(&Panel::Setup(Step::Connect)));
}

#[test]
fn the_game_and_afk_have_menus_of_their_own() {
    use RowId::*;
    let s = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Menu]);
    assert_eq!(nav.panel(), Some(&Panel::GameMenu("wowf".into())));
    press(&mut nav, &s, &[Input::Back, Input::System]);
    assert_eq!(
        rows(&nav, &s),
        vec![Account, Settings, Upgrades, About, Quit]
    );
    let effects = press(
        &mut nav,
        &s,
        &[
            Input::Down,
            Input::Down,
            Input::Down,
            Input::Down,
            Input::Accept,
        ],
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
    press(&mut nav, &ready, &[Input::Up, Input::Left, Input::Accept]);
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
        (State::Working(progress()), vec![Pause, Cancel, Close]),
        (State::Paused(progress()), vec![Resume, Cancel, Close]),
        (State::Ready, vec![Play, Verify, Proton, Close]),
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
fn proton_is_chosen_in_the_game_menu() {
    let mut s = snapshot(State::Ready, signed_in(), 1);
    s.games[0].protons = vec!["A".into(), "B".into()];
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Menu, Input::Down, Input::Down]);
    assert_eq!(focused_row(&nav, &s), RowId::Proton);
    // From the one in use, what left and right pick.
    let cases = [
        (None, Some("B"), Some("A")),
        (Some("A"), None, Some("B")),
        (Some("B"), Some("A"), None),
        (Some("gone"), Some("B"), None),
    ];
    for (now, left, right) in cases {
        s.games[0].proton = now.map(Into::into);
        for (input, proton) in [(Input::Left, left), (Input::Right, right)] {
            let proton = proton.map(Into::into);
            let game = "wowf".into();
            let command = sent(nav.input(input, &s));
            assert_eq!(command, Command::SetProton { game, proton });
        }
    }
    s.games[0].proton = Some("gone".into());
    let view = nav.panel_view(&s).expect("panel");
    assert!(view.warning.contains("«gone»"), "{}", view.warning);
}

#[test]
fn install_sends_the_chosen_options() {
    let s = snapshot(State::NotInstalled, Account::SignedOut, 1);
    let mut nav = Nav::new(&s);
    press(&mut nav, &s, &[Input::Accept, Input::Accept]);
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
    press(&mut nav, &s, &[Input::Accept, Input::Accept]);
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

#[test]
fn afk_is_updated_from_its_menu() {
    let mut s = snapshot(State::Ready, signed_in(), 1);
    let mut nav = Nav::new(&s);
    nav.open(Panel::Upgrade, &s);
    assert_eq!(sent(nav.input(Input::Accept, &s)), Command::CheckUpgrade);
    let version = || "9.0.0".to_string();
    // The focus stays on the button through every step.
    s.upgrade = Upgrade::Checking;
    nav.sync(&s);
    s.upgrade = Upgrade::Available { version: version() };
    assert_eq!(sent(nav.input(Input::Accept, &s)), Command::Upgrade);
    s.upgrade = Upgrade::Downloading {
        version: version(),
        done: 1,
        total: 2,
    };
    assert!(nav.input(Input::Accept, &s).is_empty());
    s.upgrade = Upgrade::Ready { version: version() };
    assert_eq!(nav.input(Input::Accept, &s), vec![Effect::Restart]);
    // Not while a game is open.
    s.games[0].state = State::Running;
    assert!(!nav.panel_view(&s).expect("panel").rows[0].enabled);
}

#[test]
fn a_copy_that_is_not_installed_offers_no_update() {
    let mut s = snapshot(State::Ready, signed_in(), 1);
    s.upgrade = Upgrade::Unsupported;
    let mut nav = Nav::new(&s);
    nav.open(Panel::Upgrade, &s);
    assert_eq!(rows(&nav, &s), vec![RowId::Close]);
}

#[test]
fn a_new_version_of_afk_is_told_once() {
    let mut s = snapshot(State::Ready, signed_in(), 1);
    let version = || "9.0.0".to_string();
    for (auto, told) in [(false, 1), (true, 0)] {
        let mut nav = Nav::new(&s);
        nav.auto_upgrade = auto;
        for upgrade in [
            Upgrade::Available { version: version() },
            Upgrade::Checking,
            Upgrade::Available { version: version() },
        ] {
            s.upgrade = upgrade;
            nav.sync(&s);
        }
        assert_eq!(nav.notices.unread(), told);
        s.upgrade = Upgrade::Ready { version: version() };
        nav.sync(&s);
        assert_eq!(nav.notices.unread(), told + 1);
        s.upgrade = Upgrade::Unknown;
    }
}
