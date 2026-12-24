use super::*;

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn session(name: &str, url: &str) -> SsoSessionDef {
    SsoSessionDef { name: name.into(), settings: map(&[("sso_start_url", url), ("sso_region", "us-east-1")]) }
}

/// An SSO profile using session `corp` (carried along).
fn def(name: &str, role: &str) -> AwsProfileDef {
    AwsProfileDef {
        name: name.into(),
        settings: map(&[("sso_session", "corp"), ("sso_account_id", "111122223333"), ("sso_role_name", role)]),
        sso_session: Some(session("corp", "https://corp.awsapps.com/start")),
    }
}

/// A legacy SSO profile: start URL in the profile, no session.
fn legacy(name: &str) -> AwsProfileDef {
    AwsProfileDef {
        name: name.into(),
        settings: map(&[("sso_start_url", "https://old.awsapps.com/start"), ("sso_region", "eu-west-1")]),
        sso_session: None,
    }
}

fn state(plan: &Plan, name: &str) -> (RowState, Option<Reason>) {
    let row = plan.rows.iter().find(|r| r.name == name).unwrap();
    (row.state, row.reason)
}

fn section<'a>(sections: &'a [Section], kind: Kind, name: &str) -> &'a Section {
    find(sections, kind, name).unwrap_or_else(|| panic!("no {kind:?} {name}"))
}

// ---- Parser -----------------------------------------------------------------------------------

#[test]
fn parses_like_aws_cli() {
    let text = "# top comment\n; other comment\n[profile dev] # note\nRegion : ap-northeast-1\nSSO_Role_Name=Admin\n  # indented comment\n; output = text\n;[profile commented]\n[profile a b]\nregion = x\n[sso-session corp]\nsso_start_url = https://corp/start\n[default]\noutput=json\n";
    let sections = parse(text);
    let dev = section(&sections, Kind::Profile, "dev");
    assert_eq!(dev.keys, map(&[("region", "ap-northeast-1"), ("sso_role_name", "Admin")]), "`;` lines are comments");
    assert!(sections.iter().all(|s| s.name != "commented"));
    assert!(sections.iter().all(|s| s.name != "a" && s.name != "b"), "3-part header is no profile");
    assert_eq!(sections.iter().filter(|s| s.kind == Kind::Other).count(), 1);
    assert_eq!(section(&sections, Kind::SsoSession, "corp").keys["sso_start_url"], "https://corp/start");
    assert_eq!(section(&sections, Kind::DefaultProfile, "default").keys["output"], "json");
}

#[test]
fn profile_default_and_quoted_names_read_like_botocore() {
    let sections = parse("[profile default]\nregion = a\n[profile \"q\"]\nregion = b\n[DEFAULT]\nregion = c\n");
    assert_eq!(section(&sections, Kind::DefaultProfile, "default").keys["region"], "a");
    assert_eq!(section(&sections, Kind::Profile, "q").keys["region"], "b");
    assert!(sections.iter().any(|s| s.kind == Kind::Default));
}

/// configparser's header is `\[(.+)\]`, greedy: it runs to the last `]` of the line.
#[test]
fn header_ends_at_the_last_bracket() {
    let sections = parse("[profile x] # see [docs]\nregion = a\n[profile y]]\nregion = b\n");
    assert!(sections.iter().all(|s| !(s.kind == Kind::Profile && s.name == "x")), "{sections:?}");
    assert_eq!(sections[0].kind, Kind::Other);
    assert_eq!(section(&sections, Kind::Profile, "y]").keys["region"], "b");
}

/// A name given twice: the later section is the one read (lookups take the last).
#[test]
fn later_duplicate_section_wins() {
    let text = "[profile x]\nregion = a\nsso_start_url = https://first/start\n[profile x]\nregion = b\nsso_start_url = https://second/start\n";
    assert_eq!(section(&parse(text), Kind::Profile, "x").keys["region"], "b");
    let defs = export_defs(text, &names(&["x"]));
    assert_eq!(defs[0].settings["sso_start_url"], "https://second/start");
}

#[test]
fn indented_line_is_continuation_not_key() {
    let text = "[profile dev]\nregion = us-east-1\ns3 =\n  aws_access_key_id = x\n  max_concurrent_requests = 20\noutput = json\n";
    let dev = parse(text).into_iter().find(|s| s.name == "dev").unwrap();
    assert!(!dev.keys.contains_key("aws_access_key_id"));
    assert!(!dev.keys.contains_key("max_concurrent_requests"));
    assert_eq!(dev.keys["s3"], "\naws_access_key_id = x\nmax_concurrent_requests = 20");
    assert_eq!(dev.keys["output"], "json");
}

#[test]
fn crlf_and_bom_parse() {
    let text = "\u{feff}[profile dev]\r\nregion = us-east-1\r\n[sso-session corp]\r\nsso_region = eu-west-1";
    let sections = parse(text);
    assert_eq!(section(&sections, Kind::Profile, "dev").keys["region"], "us-east-1");
    assert_eq!(section(&sections, Kind::SsoSession, "corp").keys["sso_region"], "eu-west-1");
}

// ---- Export -----------------------------------------------------------------------------------

const WITH_KEYS: &str = "[DEFAULT]\naws_access_key_id = AKIADEFAULTKEY\n\
[profile dev]\nsso_session = corp\nsso_account_id = 111122223333\nsso_role_name = Admin\nregion = us-east-1\n\
aws_access_key_id = AKIAPROFILEKEY\naws_secret_access_key = profile-secret\naws_session_token = profile-token\n\
credential_process = /bin/creds\nrole_arn = arn:aws:iam::1:role/x\nsource_profile = base\n\
[sso-session corp]\nsso_start_url = https://corp.awsapps.com/start\nsso_region = us-east-1\n\
sso_registration_scopes = sso:account:access\naws_secret_access_key = session-secret\n\
[profile keys-only]\nrole_arn = arn:aws:iam::1:role/y\nregion = eu-west-1\n";

#[test]
fn export_never_carries_keys() {
    let defs = export_defs(WITH_KEYS, &names(&["dev"]));
    let json = serde_json::to_string(&defs).unwrap();
    for word in AUTH_KEYS.iter().chain(&["AKIA", "secret", "token", "/bin/creds", "arn:aws"]) {
        assert!(!json.contains(word), "{word} leaked: {json}");
    }
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].settings.keys().cloned().collect::<Vec<_>>(), names(&["region", "sso_account_id", "sso_role_name", "sso_session"]));
}

#[test]
fn export_only_sso_profiles() {
    let defs = export_defs(WITH_KEYS, &names(&["keys-only", "missing", "dev"]));
    assert_eq!(defs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["dev"]);
    assert_eq!(export_defs("", &names(&["dev"])), vec![]);
}

#[test]
fn export_takes_the_session_it_names() {
    let defs = export_defs(WITH_KEYS, &names(&["dev"]));
    let s = defs[0].sso_session.as_ref().unwrap();
    assert_eq!(s.name, "corp");
    assert_eq!(
        s.settings,
        map(&[
            ("sso_start_url", "https://corp.awsapps.com/start"),
            ("sso_region", "us-east-1"),
            ("sso_registration_scopes", "sso:account:access"),
        ])
    );
}

#[test]
fn export_carries_a_legacy_sso_profile_without_session() {
    let defs = export_defs("[profile old]\nsso_start_url = https://old/start\nsso_role_name = R\n", &names(&["old"]));
    assert_eq!(defs[0].sso_session, None);
    assert_eq!(defs[0].settings["sso_start_url"], "https://old/start");
}

#[test]
fn missing_config_exports_nothing() {
    assert!(export_defs("", &names(&["dev", "default"])).is_empty());
}

// ---- Plan -------------------------------------------------------------------------------------

#[test]
fn missing_profiles_will_be_added() {
    let plan = plan_append("[profile other]\nregion = x\n", &[def("a", "Admin"), legacy("b")], None);
    assert_eq!(state(&plan, "a"), (RowState::WillAdd, None));
    assert_eq!(state(&plan, "b"), (RowState::WillAdd, None));
    assert_eq!(plan.profiles_to_add.len(), 2);
    assert_eq!(plan.sessions_to_add, vec![session("corp", "https://corp.awsapps.com/start")]);
    assert_eq!(plan.rows[0].start_url.as_deref(), Some("https://corp.awsapps.com/start"));
    assert_eq!(plan.rows[0].sso_session.as_deref(), Some("corp"));
    assert_eq!(plan.rows[1].start_url.as_deref(), Some("https://old.awsapps.com/start"));
}

#[test]
fn same_profile_is_exists() {
    let here = "[profile a]\nsso_session = corp\nsso_account_id = 111122223333\nsso_role_name = Admin\n\
                [sso-session corp]\nsso_start_url = https://corp.awsapps.com/start\nsso_region = us-east-1\n";
    let plan = plan_append(here, &[def("a", "Admin")], None);
    assert_eq!(state(&plan, "a"), (RowState::Exists, None));
    assert!(plan.profiles_to_add.is_empty());
}

#[test]
fn same_name_different_role_is_conflict() {
    let here = "[profile a]\nsso_session = corp\nsso_account_id = 111122223333\nsso_role_name = ReadOnly\n";
    let plan = plan_append(here, &[def("a", "Admin")], Some(&names(&["a"])));
    assert_eq!(state(&plan, "a"), (RowState::Conflict, None));
    assert!(plan.profiles_to_add.is_empty());
    assert_eq!(render_append(here, &plan), "");
}

#[test]
fn same_profile_with_local_auth_key_is_conflict() {
    let here = "[profile a]\nsso_session = corp\nsso_account_id = 111122223333\nsso_role_name = Admin\naws_access_key_id = x\n";
    assert_eq!(state(&plan_append(here, &[def("a", "Admin")], None), "a"), (RowState::Conflict, None));
}

#[test]
fn session_that_differs_is_conflict() {
    let here = "[sso-session corp]\nsso_start_url = https://elsewhere/start\nsso_region = us-east-1\n";
    let plan = plan_append(here, &[def("a", "Admin")], None);
    assert_eq!(state(&plan, "a"), (RowState::Conflict, Some(Reason::SessionDiffers)));
    let mut other = def("b", "Admin");
    other.sso_session = Some(session("corp", "https://other/start"));
    let plan = plan_append("", &[def("a", "Admin"), other], None);
    assert_eq!(state(&plan, "b"), (RowState::Conflict, Some(Reason::SessionDiffers)));
    assert_eq!(plan.sessions_to_add.len(), 1);
}

#[test]
fn local_session_with_same_body_is_reused() {
    let here = "[sso-session corp]\nsso_start_url = https://corp.awsapps.com/start\nsso_region = us-east-1\n";
    let plan = plan_append(here, &[def("a", "Admin")], None);
    assert_eq!(state(&plan, "a"), (RowState::WillAdd, None));
    assert!(plan.sessions_to_add.is_empty());
}

#[test]
fn default_profile_is_refused() {
    for here in ["", "[profile x]\n", "[default]\nregion = x\n"] {
        let plan = plan_append(here, &[legacy("default")], None);
        assert_eq!(state(&plan, "default"), (RowState::Refused, Some(Reason::Default)), "{here}");
        assert!(plan.profiles_to_add.is_empty());
    }
}

#[test]
fn auth_keys_in_default_section_refuse_everything() {
    for here in [
        "[DEFAULT]\naws_access_key_id = x\n",
        "[default]\ncredential_process = /bin/x\n",
        "[profile default]\nrole_arn = arn\nsource_profile = s\n",
    ] {
        let plan = plan_append(here, &[def("a", "Admin"), legacy("b")], None);
        for name in ["a", "b"] {
            assert_eq!(state(&plan, name), (RowState::Refused, Some(Reason::AuthInDefault)), "{here}");
        }
        assert!(plan.profiles_to_add.is_empty());
        assert_eq!(render_append(here, &plan), "");
    }
    let plan = plan_append("[default]\nregion = us-east-1\n", &[legacy("b")], None);
    assert_eq!(state(&plan, "b"), (RowState::WillAdd, None), "a plain [default] blocks nothing");
}

#[test]
fn session_used_by_existing_profile_is_not_added() {
    let here = "[profile old]\nsso_session = corp\nsso_role_name = R\n";
    let plan = plan_append(here, &[def("a", "Admin")], None);
    assert_eq!(state(&plan, "a"), (RowState::Refused, Some(Reason::SessionInUse)));
    assert!(plan.sessions_to_add.is_empty());
    assert!(!render_append(here, &plan).contains("sso-session"));
}

#[test]
fn profile_without_any_session_body_is_refused() {
    let mut d = def("a", "Admin");
    d.sso_session = None;
    assert_eq!(state(&plan_append("", &[d], None), "a"), (RowState::Refused, Some(Reason::MissingSession)));
}

#[test]
fn unsafe_names_are_refused() {
    for name in ["a b", "x]\n[profile y", "", "a]", "[a", "a=b", "ä", " dev", "dev ", "dev\0"] {
        let plan = plan_append("", &[legacy(name)], None);
        assert_eq!(plan.rows[0].state, RowState::Refused, "{name:?}");
        assert_eq!(plan.rows[0].reason, Some(Reason::BadName), "{name:?}");
        assert!(plan.profiles_to_add.is_empty());
    }
    let mut d = def("ok", "Admin");
    d.settings.insert("sso_session".into(), "co rp".into());
    d.sso_session.as_mut().unwrap().name = "co rp".into();
    assert_eq!(state(&plan_append("", &[d], None), "ok"), (RowState::Refused, Some(Reason::BadName)));
    assert_eq!(state(&plan_append("", &[legacy("Dev_1.x-y")], None), "Dev_1.x-y"), (RowState::WillAdd, None));
}

#[test]
fn values_with_newlines_or_extra_keys_are_refused() {
    let bad: [(&str, &str); 7] = [
        ("region", "u\n[profile z]"),
        ("region", "u\r\naws_access_key_id = x"),
        ("region", "u\r[profile z]"),
        ("region", "nul\0"),
        ("region", "tab\there"),
        ("aws_secret_access_key", "x"),
        ("role_arn", "arn"),
    ];
    for (key, value) in bad {
        let mut d = legacy("a");
        d.settings.insert(key.into(), value.into());
        let plan = plan_append("", &[d], None);
        assert_eq!(state(&plan, "a"), (RowState::Refused, Some(Reason::BadValue)), "{key} = {value:?}");
        assert!(plan.profiles_to_add.is_empty());
    }
    let mut d = def("a", "Admin");
    d.sso_session.as_mut().unwrap().settings.insert("aws_session_token".into(), "t".into());
    assert_eq!(state(&plan_append("", &[d], None), "a"), (RowState::Refused, Some(Reason::BadValue)));
    let mut d = def("a", "Admin");
    d.sso_session.as_mut().unwrap().name = "other".into();
    assert_eq!(state(&plan_append("", &[d], None), "a"), (RowState::Refused, Some(Reason::BadValue)), "session name mismatch");
    let empty = AwsProfileDef { name: "a".into(), settings: BTreeMap::new(), sso_session: None };
    assert_eq!(state(&plan_append("", &[empty], None), "a"), (RowState::Refused, Some(Reason::BadValue)));
}

/// In `key = value` the value is everything after the first `=`: `=`, `[` and `]` in it open
/// nothing, so a start URL with a query or a fragment travels as it is.
#[test]
fn values_may_hold_equals_and_brackets() {
    let url = "https://d-1234.awsapps.com/start?a=b&c==d#/[x]";
    let mut d = legacy("q");
    d.settings.insert("sso_start_url".into(), url.into());
    let plan = plan_append("", std::slice::from_ref(&d), None);
    assert_eq!(state(&plan, "q"), (RowState::WillAdd, None));
    let text = render_append("", &plan);
    assert!(text.contains(&format!("\nsso_start_url = {url}\n")), "{text}");
    let sections = parse(&text);
    assert_eq!(sections.len(), 1, "no extra section");
    assert_eq!(section(&sections, Kind::Profile, "q").keys, d.settings, "reads back the same");
    assert_eq!(state(&plan_append(&text, &[d], None), "q"), (RowState::Exists, None));
}

#[test]
fn duplicate_sections_are_never_written() {
    let plan = plan_append("", &[legacy("dev"), legacy("dev")], None);
    assert_eq!(plan.rows[1].state, RowState::Refused);
    assert_eq!(plan.rows[1].reason, Some(Reason::Duplicate));
    let text = render_append("", &plan);
    assert_eq!(text.matches("[profile dev]").count(), 1);
}

#[test]
fn render_refuses_a_plan_that_would_duplicate_a_section() {
    let plan = Plan { profiles_to_add: vec![legacy("dev")], ..Plan::default() };
    assert_eq!(render_append("[profile dev]\nregion = x\n", &plan), "");
    let plan = Plan { profiles_to_add: vec![legacy("dev"), legacy("dev")], ..Plan::default() };
    assert_eq!(render_append("", &plan), "");
    let plan = Plan {
        profiles_to_add: vec![def("a", "Admin")],
        sessions_to_add: vec![session("corp", "u"), session("corp", "u")],
        ..Plan::default()
    };
    assert_eq!(render_append("", &plan), "");
}

#[test]
fn shared_session_is_written_once() {
    let plan = plan_append("", &[def("a", "Admin"), def("b", "ReadOnly")], None);
    assert_eq!(plan.sessions_to_add.len(), 1);
    let text = render_append("", &plan);
    assert_eq!(text.matches("[sso-session corp]").count(), 1);
    assert!(text.contains("[profile a]") && text.contains("[profile b]"));
}

#[test]
fn only_ticked_names_are_planned() {
    let plan = plan_append("", &[def("a", "Admin"), legacy("b")], Some(&names(&["b"])));
    assert_eq!(state(&plan, "a"), (RowState::WillAdd, None), "row kept for the preview");
    assert_eq!(plan.profiles_to_add.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["b"]);
    assert!(plan.sessions_to_add.is_empty(), "a's session is not added without a");
    // The session rides with the second profile when only that one is ticked.
    let plan = plan_append("", &[def("a", "Admin"), def("b", "R")], Some(&names(&["b"])));
    assert_eq!(plan.sessions_to_add.len(), 1);
}

// ---- Render -----------------------------------------------------------------------------------

const OLD: &str = "# my settings\n\n[profile keep]\nregion = eu-west-1   \n\n; trailing comment\n";

#[test]
fn existing_bytes_are_kept_exactly() {
    let plan = plan_append(OLD, &[def("a", "Admin")], None);
    let tail = render_append(OLD, &plan);
    let new = format!("{OLD}{tail}");
    assert!(new.starts_with(OLD));
    assert_eq!(
        tail,
        "\n[sso-session corp]\nsso_start_url = https://corp.awsapps.com/start\nsso_region = us-east-1\n\n\
         [profile a]\nsso_session = corp\nsso_account_id = 111122223333\nsso_role_name = Admin\n"
    );
    let sections = parse(&new);
    assert_eq!(section(&sections, Kind::Profile, "keep").keys["region"], "eu-west-1");
    assert_eq!(section(&sections, Kind::Profile, "a").keys, def("a", "Admin").settings);
}

#[test]
fn crlf_file_gets_crlf_sections() {
    let old = "\u{feff}[profile keep]\r\nregion = x\r\n";
    let tail = render_append(old, &plan_append(old, &[legacy("b")], None));
    assert_eq!(tail, "\r\n[profile b]\r\nsso_start_url = https://old.awsapps.com/start\r\nsso_region = eu-west-1\r\n");
    assert!(!tail.replace("\r\n", "").contains('\n'));
}

#[test]
fn missing_final_newline_gets_one() {
    let old = "[profile keep]\r\nregion = x";
    let tail = render_append(old, &plan_append(old, &[legacy("b")], None));
    assert!(tail.starts_with("\r\n\r\n[profile b]\r\n"), "{tail:?}");
    let sections = parse(&format!("{old}{tail}"));
    assert_eq!(section(&sections, Kind::Profile, "keep").keys["region"], "x");
    assert_eq!(section(&sections, Kind::Profile, "b").keys["sso_region"], "eu-west-1");
}

#[test]
fn new_file_is_lf() {
    let tail = render_append("", &plan_append("", &[legacy("b")], None));
    assert_eq!(tail, "[profile b]\nsso_start_url = https://old.awsapps.com/start\nsso_region = eu-west-1\n");
    assert_eq!(line_ending(""), "\n");
}

#[test]
fn preview_row_holds_names_and_start_url_only() {
    let plan = plan_append("", &[def("a", "Admin")], None);
    let json = serde_json::to_value(&plan.rows).unwrap();
    assert_eq!(
        json,
        serde_json::json!([{ "name": "a", "state": "willAdd", "startUrl": "https://corp.awsapps.com/start", "ssoSession": "corp" }])
    );
    let refused = serde_json::to_value(&plan_append("", &[legacy("default")], None).rows).unwrap();
    assert_eq!(refused[0]["state"], "refused");
    assert_eq!(refused[0]["reason"], "default");
}

// ---- CR round 1 ---------------------------------------------------------------------------------

/// A nested block under a whitelisted key is one multi-line value to the parser; its lines must
/// never reach the bundle (the bundle's `aws_profiles` is not sealed).
#[test]
fn export_drops_nested_values_under_whitelisted_keys() {
    let text = "[profile dev]\nsso_session = corp\nsso_account_id = 1\nregion =\n  aws_secret_access_key = SECRETVALUE\n\
[sso-session corp]\nsso_start_url = https://x/start\nsso_region =\n  aws_session_token = SESSIONTOKEN\n";
    let defs = export_defs(text, &names(&["dev"]));
    let json = serde_json::to_string(&defs).unwrap();
    for leak in ["SECRETVALUE", "SESSIONTOKEN", "aws_secret_access_key", "aws_session_token"] {
        assert!(!json.contains(leak), "{leak} leaked: {json}");
    }
    assert_eq!(defs[0].settings, map(&[("sso_session", "corp"), ("sso_account_id", "1")]));
    assert_eq!(defs[0].sso_session.as_ref().unwrap().settings, map(&[("sso_start_url", "https://x/start")]));
}

#[test]
fn same_profile_with_different_session_is_conflict() {
    let here = "[profile a]\nsso_session = corp\nsso_account_id = 111122223333\nsso_role_name = Admin\n\
                [sso-session corp]\nsso_start_url = https://old/start\nsso_region = us-east-1\n";
    let plan = plan_append(here, &[def("a", "Admin")], None);
    assert_eq!(state(&plan, "a"), (RowState::Conflict, Some(Reason::SessionDiffers)));
    assert!(plan.profiles_to_add.is_empty());
}

#[test]
fn second_def_of_a_name_is_duplicate_even_after_a_refused_first() {
    let mut bad = legacy("dev");
    bad.settings.insert("region".into(), "x\ny".into());
    let plan = plan_append("", &[bad, legacy("dev")], None);
    assert_eq!(plan.rows[0].reason, Some(Reason::BadValue));
    assert_eq!(plan.rows[1].reason, Some(Reason::Duplicate));
    assert!(plan.profiles_to_add.is_empty());
}

/// botocore: a section whose name starts with `profile` / `sso-session` and splits (shlex) into two
/// words is that profile / session; `[ profile x ]` starts with a space and is no profile.
#[test]
fn headers_are_read_like_botocore() {
    let text = "[profilex dev]\nsso_start_url = https://mine/start\n[sso-sessionx corp]\nsso_region = a\n\
[profile \"two words\"]\nregion = b\n[ profile spaced ]\nregion = c\n[profileonly]\nregion = d\n[profile 'open]\nregion = e\n";
    let sections = parse(text);
    assert_eq!(section(&sections, Kind::Profile, "dev").keys["sso_start_url"], "https://mine/start");
    assert_eq!(section(&sections, Kind::SsoSession, "corp").keys["sso_region"], "a");
    assert_eq!(section(&sections, Kind::Profile, "two words").keys["region"], "b");
    assert!(sections.iter().all(|s| s.kind != Kind::Profile || !s.name.contains("spaced")));
    assert_eq!(sections.iter().filter(|s| s.kind == Kind::Other).count(), 3, "{sections:?}");
    let plan = plan_append(text, &[legacy("dev")], None);
    assert_eq!(state(&plan, "dev"), (RowState::Conflict, None), "never a second [profile dev]");
    let plan = plan_append("[profilex default]\naws_access_key_id = x\n", &[legacy("b")], None);
    assert_eq!(state(&plan, "b"), (RowState::Refused, Some(Reason::AuthInDefault)));
}

/// configparser counts the indent in characters: a no-break space (2 bytes) is one.
#[test]
fn indent_is_counted_in_characters() {
    let text = "[profile dev]\n\u{a0}region = a\n  output = json\n";
    let dev = section(&parse(text), Kind::Profile, "dev").keys.clone();
    assert_eq!(dev["region"], "a\noutput = json", "2 spaces are deeper than 1 char");
    assert!(!dev.contains_key("output"));
}
