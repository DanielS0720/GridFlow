use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{Currency, Sign};
use gridflow_desktop::controller::startup::{Backend, SetupForm, StartupState, connect, setup};
use gridflow_desktop::controller::{
    Screen, UiError, can_administer, can_write, handle_error, parse_brand_color, parse_money,
    resolve_error, screens_for,
};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::{MemoryStore, SecretStore};
use gridflow_store::Role;
use tempfile::TempDir;

const WRITE_SCREENS: [Screen; 8] = [
    Screen::Sales,
    Screen::Purchases,
    Screen::Expenses,
    Screen::Settlements,
    Screen::Adjustments,
    Screen::Opening,
    Screen::Settings,
    Screen::Users,
];

#[test]
fn screens_by_role() {
    let owner = screens_for(Role::Owner);
    assert_eq!(owner.len(), 17);
    assert_eq!(owner, Screen::ALL.to_vec());
    for screen in WRITE_SCREENS {
        assert!(owner.contains(&screen), "{screen:?}");
    }

    let bookkeeper = screens_for(Role::Bookkeeper);
    assert_eq!(bookkeeper.len(), 14);
    assert!(!bookkeeper.contains(&Screen::Settings));
    assert!(!bookkeeper.contains(&Screen::Users));
    assert!(!bookkeeper.contains(&Screen::Opening));
    assert!(bookkeeper.contains(&Screen::Sales));

    let viewer = screens_for(Role::Viewer);
    for screen in [Screen::Dashboard, Screen::Operations, Screen::Reports] {
        assert!(viewer.contains(&screen), "{screen:?}");
    }
    for screen in WRITE_SCREENS {
        assert!(!viewer.contains(&screen), "{screen:?}");
    }
    for screen in [
        Screen::Products,
        Screen::Contacts,
        Screen::Categories,
        Screen::MoneyAccounts,
        Screen::FixedAssets,
    ] {
        assert!(viewer.contains(&screen), "{screen:?}");
    }

    assert!(can_write(Role::Owner) && can_write(Role::Bookkeeper) && !can_write(Role::Viewer));
    assert!(
        can_administer(Role::Owner)
            && !can_administer(Role::Bookkeeper)
            && !can_administer(Role::Viewer)
    );
    let keys: std::collections::BTreeSet<&str> = Screen::ALL.iter().map(|s| s.key()).collect();
    assert_eq!(keys.len(), 17);
}

#[test]
fn api_errors_become_messages() {
    let forbidden = ClientError::Api {
        status: 403,
        code: "forbidden".into(),
        message: "your role does not allow this".into(),
        details: None,
    };
    assert_eq!(
        handle_error(&forbidden),
        UiError::Message {
            code: "forbidden".into(),
            fallback: "your role does not allow this".into(),
        }
    );
    assert_eq!(
        handle_error(&ClientError::Timeout),
        UiError::Message {
            code: "timeout".into(),
            fallback: "the server took too long to answer".into(),
        }
    );
    assert_eq!(
        handle_error(&ClientError::Unauthenticated),
        UiError::SessionEnded
    );
}

#[test]
fn the_wait_after_too_many_attempts_is_in_whole_minutes_rounded_up() {
    for (seconds, minutes) in [
        (Some(0), "1"),
        (Some(60), "1"),
        (Some(61), "2"),
        (Some(899), "15"),
        (Some(900), "15"),
        (None, ""),
    ] {
        assert_eq!(
            handle_error(&ClientError::TooManyAttempts {
                retry_after: seconds
            }),
            UiError::Message {
                code: "too_many_attempts".into(),
                fallback: minutes.into(),
            }
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unauthenticated_becomes_session_ended() {
    let dir = TempDir::new().unwrap();
    let mode = Mode::Local {
        database: dir.path().join("books.db"),
    };
    let store = MemoryStore::new();
    let (backend, client, state) = connect(&mode, &store, None).await;
    assert!(
        matches!(state, StartupState::Setup { needs_code: false }),
        "{state:?}"
    );
    let form = SetupForm {
        business_name: "Ferretería López".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: "correct horse battery".into(),
        password_again: "correct horse battery".into(),
        setup_code: None,
    };
    let session = setup(&client, &form).await.unwrap();
    let token = session.client.token().unwrap();
    store.set(&mode.secret_key(), &token).unwrap();

    let timeout = resolve_error(&ClientError::Timeout, Some(&token), &store, &mode);
    assert!(matches!(timeout, UiError::Message { .. }));
    assert_eq!(store.get(&mode.secret_key()).unwrap(), Some(token.clone()));

    let other = ApiClient::new(client.base_url()).unwrap();
    other.set_token(Some(token.clone()));
    other.logout().await.unwrap();

    let error = session.client.me().await.unwrap_err();
    assert_eq!(error, ClientError::Unauthenticated);

    store.set(&mode.secret_key(), "a newer session").unwrap();
    assert_eq!(
        resolve_error(&error, Some(&token), &store, &mode),
        UiError::SessionEnded
    );
    assert_eq!(
        store.get(&mode.secret_key()).unwrap().as_deref(),
        Some("a newer session")
    );

    store.set(&mode.secret_key(), &token).unwrap();
    assert_eq!(
        resolve_error(&error, Some(&token), &store, &mode),
        UiError::SessionEnded
    );
    assert_eq!(store.get(&mode.secret_key()).unwrap(), None);

    if let Some(Backend::Local(api)) = backend {
        api.stop().await.unwrap();
    }
}

#[test]
fn money_field_codes() {
    let mxn = Currency::parse("MXN").unwrap();
    let jpy = Currency::parse("JPY").unwrap();
    assert_eq!(parse_money(" $1,234.50 ", mxn, Sign::Positive), Ok(123_450));
    assert_eq!(parse_money("1,500", jpy, Sign::Positive), Ok(1_500));
    assert_eq!(parse_money("", mxn, Sign::Positive), Err("required"));
    assert_eq!(
        parse_money("1.234,56", mxn, Sign::Positive),
        Err("invalid_amount")
    );
    assert_eq!(
        parse_money("1.234", mxn, Sign::Positive),
        Err("too_many_decimals")
    );
    assert_eq!(parse_money("-5", mxn, Sign::NonNegative), Err("negative"));
    assert_eq!(parse_money("0", mxn, Sign::Positive), Err("zero"));
    assert_eq!(
        parse_money("99999999999999999999", mxn, Sign::Any),
        Err("too_large")
    );
}

#[test]
fn brand_colours_parse_or_fall_back() {
    let colour = parse_brand_color("#1565C0").unwrap();
    assert_eq!(
        (colour.red(), colour.green(), colour.blue(), colour.alpha()),
        (0x15, 0x65, 0xC0, 0xFF)
    );
    assert_eq!(parse_brand_color(" #1565c0 "), Some(colour));
    for bad in [
        "",
        "1565C0",
        "#1565C",
        "#1565C0FF",
        "#GG65C0",
        "blue",
        "#１２３４５",
    ] {
        assert_eq!(parse_brand_color(bad), None, "{bad:?}");
    }
}
