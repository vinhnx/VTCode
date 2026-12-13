//! Authorization stage for `execute_tool_ref_internal`: full-auto
//! allowlist, policy decision, and policy constraints on the handler args.

use super::*;

impl ToolRegistry {
    /// Run the authorization gates in their original order. On success the
    /// context args are replaced by the policy-constrained args.
    pub(super) async fn authorize_call(&self, ctx: &mut CallContext, recorder: &FailureRecorder<'_>) -> Result<()> {
        let full_auto_denied = {
            let gateway = self.policy_gateway.clone();
            let tool_name_ref = &ctx.tool_name;
            async move { gateway.is_denied_in_full_auto(tool_name_ref).await }
        };
        let full_auto_denied = full_auto_denied.await;
        if full_auto_denied {
            recorder.record(
                ctx.tool_name_owned.clone(),
                false,
                None,
                ctx.args_for_recording.clone(),
                "Tool execution denied by policy".to_string(),
                ctx.timeout_category_label.clone(),
                ctx.base_timeout_ms,
                ctx.adaptive_timeout_ms,
                None,
                false,
            );

            return Err(anyhow!(super::super::execution_stages::full_auto_denial_message(
                &ctx.tool_name,
                &ctx.display_name,
            ))
            .context("tool denied by full-auto allowlist"));
        }

        let policy_revision = self.policy_gateway.revision();
        let current_policy = self.policy_gateway.get_tool_policy(&ctx.tool_name).await;
        let retry_approved = super::super::execution_attempts::RETRY_APPROVAL
            .try_with(|slot| {
                slot.borrow().as_ref().is_some_and(|approval| {
                    Arc::ptr_eq(&approval.policy_gateway, &self.policy_gateway)
                        && approval.tool_name == ctx.tool_name
                        && approval.args == ctx.args
                        && approval.policy_revision == policy_revision
                        && approval.policy == current_policy
                })
            })
            .unwrap_or(false);
        // A configured Deny stays authoritative over any minted reservation
        // or retry approval: approval is not a policy override. The
        // reservation is only consumed when it actually skips the prompt,
        // so a denied attempt does not burn a minted token.
        let skip_policy_prompt = current_policy != crate::tool_policy::ToolPolicy::Deny
            && (retry_approved || self.policy_gateway.take_preapproved(&ctx.tool_name).await);

        let decision = if skip_policy_prompt {
            ToolExecutionDecision::Allowed
        } else {
            self.policy_gateway.should_execute_tool(&ctx.tool_name).await?
        };

        if !decision.is_allowed() {
            let error_msg = match decision {
                ToolExecutionDecision::DeniedWithFeedback(feedback) => {
                    format!("Tool '{}' denied by user: {feedback}", ctx.display_name)
                }
                _ => format!("Tool '{}' execution denied by policy", ctx.display_name),
            };

            recorder.record(
                ctx.tool_name_owned.clone(),
                false,
                None,
                ctx.args_for_recording.clone(),
                error_msg.clone(),
                ctx.timeout_category_label.clone(),
                ctx.base_timeout_ms,
                ctx.adaptive_timeout_ms,
                None,
                false,
            );

            return Err(anyhow!("{error_msg}").context("tool denied by policy"));
        }

        let _ = super::super::execution_attempts::RETRY_APPROVAL.try_with(|slot| {
            *slot.borrow_mut() = Some(super::super::execution_attempts::RetryApproval {
                tool_name: ctx.tool_name.to_string(),
                args: ctx.args.clone(),
                policy_revision,
                policy_gateway: self.policy_gateway.clone(),
                policy: current_policy,
            });
        });
        let gateway = self.policy_gateway.clone();
        let constrained_result = gateway.apply_policy_constraints(&ctx.tool_name, &ctx.args).await;
        ctx.args = match constrained_result {
            Ok(processed_args) => processed_args,
            Err(err) => {
                let error = ToolExecutionError::with_original_error(
                    ctx.tool_name_owned.clone(),
                    ToolErrorType::InvalidParameters,
                    "Failed to apply policy constraints".to_string(),
                    err.to_string(),
                );

                recorder.record(
                    ctx.tool_name_owned.clone(),
                    false,
                    None,
                    ctx.args_for_recording.clone(),
                    format!("Failed to apply policy constraints: {err}"),
                    ctx.timeout_category_label.clone(),
                    ctx.base_timeout_ms,
                    ctx.adaptive_timeout_ms,
                    None,
                    false,
                );

                return Err(anyhow!(error.to_json_value()).context("tool denied by policy constraints"));
            }
        };
        Ok(())
    }
}
