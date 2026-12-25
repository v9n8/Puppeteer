use super::*;

#[test]
fn no_scopes_header_means_a_fine_grained_token() {
    let read = read_scopes(None);
    assert_eq!(read.token_kind, TokenKind::FineGrained);
    assert!(read.has_repo_scope);
    assert!(!read.missing_read_org);
    assert!(read.scopes.is_empty());
}

#[test]
fn a_classic_token_without_repo_keeps_the_warning() {
    let read = read_scopes(Some("project, workflow"));
    assert_eq!(read.token_kind, TokenKind::Classic);
    assert!(!read.has_repo_scope);
    assert!(!read.missing_read_org);
    assert_eq!(read.scopes, vec!["project", "workflow"]);
}

#[test]
fn a_classic_token_with_repo_but_no_org_read_gets_the_note() {
    let read = read_scopes(Some("project, repo, workflow"));
    assert_eq!(read.token_kind, TokenKind::Classic);
    assert!(read.has_repo_scope);
    assert!(read.missing_read_org);
}

#[test]
fn org_read_scopes_clear_the_note() {
    for header in ["repo, read:org", "public_repo, admin:org", "repo, write:org"] {
        let read = read_scopes(Some(header));
        assert!(read.has_repo_scope, "{header}");
        assert!(!read.missing_read_org, "{header}");
    }
}

#[test]
fn the_read_org_note_follows_the_team_slug_predicate() {
    for header in crate::pr_inbox::gql_scopes::STORED_SCOPE_SAMPLES {
        let read = read_scopes(Some(header));
        assert!(read.has_repo_scope, "{header}");
        assert_eq!(read.missing_read_org, !crate::pr_inbox::gql_scopes::can_read_team_slugs(&read.scopes), "{header}");
    }
    assert!(!read_scopes(Some("repo, read:discussion")).missing_read_org);
}

#[test]
fn an_empty_scopes_header_is_a_classic_token_with_no_scopes() {
    let read = read_scopes(Some(""));
    assert_eq!(read.token_kind, TokenKind::Classic);
    assert!(!read.has_repo_scope);
    assert!(read.scopes.is_empty());
}

#[test]
fn the_validation_serializes_the_kind_in_snake_case() {
    let v = PatValidation {
        username: "octo".into(),
        scopes: Vec::new(),
        has_repo_scope: true,
        token_kind: TokenKind::FineGrained,
        missing_read_org: false,
    };
    let json = serde_json::to_value(&v).unwrap();
    assert_eq!(json["token_kind"], "fine_grained");
    assert_eq!(json["missing_read_org"], false);
}
