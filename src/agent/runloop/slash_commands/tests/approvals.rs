use super::*;

#[tokio::test]
async fn approvals_bare_and_list_open_the_list_action() {
    let mut renderer = renderer_for_tests();
    let workspace = std::path::PathBuf::from("/tmp");
    for input in ["approvals", "approvals list", "approvals ls"] {
        let outcome = handle_slash_command(input, &mut renderer, &workspace).await.unwrap();
        assert!(
            matches!(outcome, SlashCommandOutcome::ManageApprovals { action: ApprovalsCommandAction::List }),
            "{input} must list remembered approvals"
        );
    }
}

#[tokio::test]
async fn approvals_clear_opens_the_clear_action() {
    let mut renderer = renderer_for_tests();
    let workspace = std::path::PathBuf::from("/tmp");
    let outcome = handle_slash_command("approvals clear", &mut renderer, &workspace)
        .await
        .unwrap();
    assert!(matches!(outcome, SlashCommandOutcome::ManageApprovals { action: ApprovalsCommandAction::Clear }));
}

#[tokio::test]
async fn approvals_unknown_subcommand_is_handled_with_usage() {
    let mut renderer = renderer_for_tests();
    let workspace = std::path::PathBuf::from("/tmp");
    let outcome = handle_slash_command("approvals bogus", &mut renderer, &workspace)
        .await
        .unwrap();
    assert!(matches!(outcome, SlashCommandOutcome::Handled));
}
