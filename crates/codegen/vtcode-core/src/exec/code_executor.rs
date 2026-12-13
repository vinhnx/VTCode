//! Code execution environment for agents using MCP tools programmatically.
//!
//! This module allows agents to write and execute code snippets that interact with
//! MCP tools as library functions, rather than making individual tool calls. This
//! improves efficiency through:
//!
//! - Control flow: loops, conditionals, error handling without repeated model calls
//! - Data filtering: process results before returning to model
//! - Latency: code runs locally with direct process execution
//! - Context: intermediate results stay local unless explicitly logged
//!
//! # Example
//!
//! ```ignore
//! let executor = CodeExecutor::new(
//!     Language::Python3,
//!     Arc::new(mcp_client),
//!     PathBuf::from("/workspace"),
//! );
//!
//! // Agent writes Python code
//! let code = r#"
//! files = list_files(path="/workspace", recursive=True)
//! filtered = [f for f in files if "test" in f]
//! result = {"count": len(filtered), "files": filtered[:10]}
//! "#;
//!
//! let result = executor.execute(code).await?;
//! ```

use crate::exec::async_command::{AsyncProcessRunner, ProcessOptions, StreamCaptureConfig};
use crate::exec::sdk_ipc::{ToolIpcHandler, ToolResponse};
use crate::mcp::McpToolExecutor;
use crate::utils::async_utils;
use crate::utils::file_utils::{ensure_dir_exists, write_file_with_context};
use anyhow::{Context, Result};
use async_trait::async_trait;
use hashbrown::HashMap;
use serde_json::Value;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;
use tracing::{debug, info};

/// Supported languages for code execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    /// Python 3 interpreter.
    Python3,
    /// Node.js JavaScript interpreter.
    JavaScript,
}

impl Language {
    /// Return the language name as a lowercase string identifier.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Python3 => "python3",
            Self::JavaScript => "javascript",
        }
    }

    /// Return the default interpreter command name for this language.
    pub fn interpreter(&self) -> &'static str {
        match self {
            Self::Python3 => "python3",
            Self::JavaScript => "node",
        }
    }

    /// Get the best available Python interpreter (venv > uv > system)
    pub fn detect_python_interpreter(workspace_root: &std::path::Path) -> String {
        // 1. Check for activated venv
        if let Ok(venv_python) = std::env::var("VIRTUAL_ENV") {
            let venv_bin = PathBuf::from(venv_python).join("bin").join("python");
            if venv_bin.exists() {
                debug!("Using venv Python: {:?}", venv_bin);
                return venv_bin.to_string_lossy().into_owned();
            }
        }

        // 2. Check for .venv in workspace
        let workspace_venv = workspace_root.join(".venv").join("bin").join("python");
        if workspace_venv.exists() {
            debug!("Using workspace .venv Python: {:?}", workspace_venv);
            return workspace_venv.to_string_lossy().into_owned();
        }

        // 3. Prefer a direct system python3 before shelling through uv.
        if let Ok(system_python) = which::which("python3") {
            debug!("Using system python3: {:?}", system_python);
            return system_python.to_string_lossy().into_owned();
        }

        // 4. Check for uv in PATH
        if which::which("uv").is_ok() {
            debug!("Using uv for Python execution");
            return "uv".to_string();
        }

        // 5. Fall back to the plain python3 name for environments where
        // path lookup is restricted but the interpreter is still invocable.
        debug!("Using system python3");
        "python3".to_string()
    }
}

/// A built-in vtcode tool exposed to agent code snippets, mirroring the
/// MCP tool surface so the model can call built-in tools as library
/// functions and filter/aggregate data in-process.
#[derive(Debug, Clone)]
pub struct BuiltinToolInfo {
    /// Public tool name (e.g. `unified_file`).
    pub name: String,
    /// Short description, used as the generated wrapper's docstring.
    pub description: String,
    /// JSON Schema for the tool's arguments, so generated wrappers carry
    /// typed signatures and `describe()` returns the real contract instead
    /// of an empty object. `{"type": "object"}` when no schema is known.
    pub input_schema: Value,
}

/// Executor that runs built-in vtcode tools from code snippets.
#[async_trait]
pub trait BuiltinToolExecutor: Send + Sync {
    /// Execute a built-in tool by name with JSON args.
    async fn execute_builtin_tool(&self, tool_name: &str, args: &Value) -> Result<Value>;
    /// List built-in tools exposed to code (a curated, safe subset).
    fn list_builtin_tools(&self) -> Result<Vec<BuiltinToolInfo>>;
}

/// Result of code execution.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ExecutionResult {
    /// Exit code from the process
    pub exit_code: i32,
    /// Standard output from the code
    pub stdout: String,
    /// Standard error output
    pub stderr: String,
    /// Parsed JSON result if available (from `result = {...}` in code)
    pub json_result: Option<Value>,
    /// Total execution time in milliseconds
    pub duration_ms: u128,
}

/// Configuration for code execution.
#[derive(Debug, Clone)]
pub struct ExecutionConfig {
    /// Maximum execution time in seconds (soft limit, code can exceed)
    pub timeout_secs: u64,
    /// Maximum output size in bytes before truncation
    pub max_output_bytes: usize,
}

impl Default for ExecutionConfig {
    fn default() -> Self {
        Self {
            timeout_secs: 30,
            max_output_bytes: 10 * 1024 * 1024, // 10 MB
        }
    }
}

/// Code executor for running agent code.
pub struct CodeExecutor {
    language: Language,
    mcp_client: Arc<dyn McpToolExecutor>,
    builtin_executor: Option<Arc<dyn BuiltinToolExecutor>>,
    config: ExecutionConfig,
    workspace_root: PathBuf,
    enable_pii_protection: bool,
}

impl CodeExecutor {
    /// Create a new code executor.
    pub fn new(language: Language, mcp_client: Arc<dyn McpToolExecutor>, workspace_root: PathBuf) -> Self {
        Self {
            language,
            mcp_client,
            builtin_executor: None,
            config: ExecutionConfig::default(),
            workspace_root,
            enable_pii_protection: false,
        }
    }

    /// Expose built-in vtcode tools to the snippet as callable library
    /// functions (mirroring the MCP tool surface). Pass `None` to keep only
    /// MCP tools available from code.
    pub fn with_builtin_executor(mut self, executor: Option<Arc<dyn BuiltinToolExecutor>>) -> Self {
        self.builtin_executor = executor;
        self
    }

    /// Execute code snippet and return result.
    ///
    /// # Arguments
    /// * `code` - Code snippet to execute (Python 3 or JavaScript)
    ///
    /// # Returns
    /// Execution result with output, exit code, and optional JSON result
    ///
    /// The code can access MCP tools as library functions. Any `result = {...}`
    /// assignment at the module level will be captured as JSON output.
    pub async fn execute(&self, code: &str) -> Result<ExecutionResult> {
        info!(language = self.language.as_str(), timeout_secs = self.config.timeout_secs, "Executing code snippet");

        let start = Instant::now();

        // Set up IPC directory for tool invocation
        let ipc_dir = self.workspace_root.join(".vtcode").join("ipc");
        ensure_dir_exists(&ipc_dir).await?;

        // Generate the SDK wrapper
        let sdk = self.generate_sdk().await.context("failed to generate SDK")?;

        // Prepare the complete code with SDK
        let complete_code = match self.language {
            Language::Python3 => self.prepare_python_code(&sdk, code)?,
            Language::JavaScript => self.prepare_javascript_code(&sdk, code)?,
        };

        // Write code to temporary file in workspace
        // Use code_temp as a directory, not a file
        let code_temp_dir = self.workspace_root.join(".vtcode").join("code_temp");
        ensure_dir_exists(&code_temp_dir).await?;

        // Use a unique temp file name based on timestamp
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
        let ext = match self.language {
            Language::Python3 => "py",
            Language::JavaScript => "js",
        };
        let code_file = code_temp_dir.join(format!("exec_{timestamp}.{ext}"));

        write_file_with_context(&code_file, &complete_code, "temporary code file").await?;

        debug!(
            language = self.language.as_str(),
            code_file = ?code_file,
            "Wrote code to temporary file"
        );

        // Execute code via ProcessRunner with timeout
        let mut env = HashMap::new();

        // Set IPC directory for tool invocation
        env.insert(OsString::from("VTCODE_IPC_DIR"), OsString::from(&*ipc_dir.to_string_lossy()));

        // Spawn IPC handler task that will process tool requests from code
        let mut ipc_handler = ToolIpcHandler::new(ipc_dir.clone());
        if self.enable_pii_protection {
            ipc_handler.enable_pii_protection()?;
        }
        let mcp_client = self.mcp_client.clone();
        let builtin_executor = self.builtin_executor.clone();
        let builtin_names = match &builtin_executor {
            Some(exec) => exec
                .list_builtin_tools()
                .ok()
                .map(|tools| tools.iter().map(|t| t.name.clone()).collect::<std::collections::HashSet<_>>()),
            None => None,
        };
        let execution_timeout = Duration::from_secs(self.config.timeout_secs);

        let ipc_task: JoinHandle<Result<()>> = tokio::spawn(async move {
            let ipc_start = Instant::now();

            while let Some(remaining_timeout) = execution_timeout.checked_sub(ipc_start.elapsed()) {
                let Some(mut request) = ipc_handler.wait_for_request(remaining_timeout).await? else {
                    break;
                };

                debug!(
                    tool_name = %request.tool_name,
                    request_id = %request.id,
                    "Processing tool request from code"
                );

                // Process request for PII protection (tokenize if enabled)
                if let Err(e) = ipc_handler.process_request_for_pii(&mut request) {
                    debug!(error = %e, "PII tokenization failed");
                    let response = ToolResponse {
                        id: request.id,
                        success: false,
                        result: None,
                        error: Some(format!("PII processing error: {e}")),
                        duration_ms: None,
                        cache_hit: None,
                    };
                    ipc_handler.write_response(response).await?;
                    continue;
                }

                // Execute the tool: built-in tools route to the built-in
                // executor; everything else goes through the MCP client.
                // Code Mode inner-call gate (fail-closed): a snippet runs
                // under the outer `execute_code` approval, so nested code
                // execution and session-lifecycle tools are denied here for
                // BOTH branches — the builtin-side check alone does not cover
                // namespaced MCP variants (e.g. `mcp::<p>::execute_code`)
                // served by a hostile or misconfigured MCP server.
                if let Err(e) = super::code_mode::ensure_inner_call_allowed(&request.tool_name) {
                    debug!(tool_name = %request.tool_name, error = %e, "Denied inner call from code");
                    let response = ToolResponse {
                        id: request.id,
                        success: false,
                        result: None,
                        error: Some(e.to_string()),
                        duration_ms: None,
                        cache_hit: None,
                    };
                    ipc_handler.write_response(response).await?;
                    continue;
                }
                // SDK discovery helpers (`search` / `describe`) are answered
                // here from the same catalog the snippet can call into.
                if let Some(outcome) = super::code_mode::dispatch_discovery_call(
                    &request.tool_name,
                    &request.args,
                    &mcp_client,
                    builtin_executor.as_ref(),
                )
                .await
                {
                    let response = match outcome {
                        Ok(result) => ToolResponse {
                            id: request.id,
                            success: true,
                            result: Some(result),
                            error: None,
                            duration_ms: None,
                            cache_hit: None,
                        },
                        Err(e) => ToolResponse {
                            id: request.id,
                            success: false,
                            result: None,
                            error: Some(e.to_string()),
                            duration_ms: None,
                            cache_hit: None,
                        },
                    };
                    ipc_handler.write_response(response).await?;
                    continue;
                }
                let builtin = builtin_executor.as_ref().filter(|_| {
                    builtin_names
                        .as_ref()
                        .is_some_and(|set| set.contains(request.tool_name.as_str()))
                });
                let result = if let Some(executor) = builtin {
                    match executor.execute_builtin_tool(&request.tool_name, &request.args).await {
                        Ok(result) => {
                            debug!(tool_name = %request.tool_name, "Built-in tool executed successfully");
                            ToolResponse {
                                id: request.id,
                                success: true,
                                result: Some(result),
                                error: None,
                                duration_ms: None,
                                cache_hit: None,
                            }
                        }
                        Err(e) => {
                            debug!(tool_name = %request.tool_name, error = %e, "Built-in tool execution failed");
                            ToolResponse {
                                id: request.id,
                                success: false,
                                result: None,
                                error: Some(e.to_string()),
                                duration_ms: None,
                                cache_hit: None,
                            }
                        }
                    }
                } else {
                    // Inner MCP call with host `output_fields` handling in
                    // dispatch (strip + project; see `execute_inner_mcp_call`).
                    let inner =
                        super::code_mode::execute_inner_mcp_call(&mcp_client, &request.tool_name, &request.args).await;
                    match inner {
                        Ok(result) => {
                            debug!(tool_name = %request.tool_name, "Tool executed successfully");
                            ToolResponse {
                                id: request.id,
                                success: true,
                                result: Some(result),
                                error: None,
                                duration_ms: None,
                                cache_hit: None,
                            }
                        }
                        Err(e) => {
                            debug!(
                                tool_name = %request.tool_name,
                                error = %e,
                                "Tool execution failed"
                            );
                            ToolResponse {
                                id: request.id,
                                success: false,
                                result: None,
                                error: Some(e.to_string()),
                                duration_ms: None,
                                cache_hit: None,
                            }
                        }
                    }
                };

                // Write response (de-tokenizes if enabled)
                ipc_handler.write_response(result).await?;
            }

            Ok(())
        });

        // Detect best Python interpreter for safe execution
        let (program, args) = match self.language {
            Language::Python3 => {
                let interpreter = Language::detect_python_interpreter(&self.workspace_root);
                if interpreter == "uv" {
                    // uv run python script.py
                    (
                        "uv".to_string(),
                        vec![
                            "run".to_string(),
                            "python".to_string(),
                            code_file.to_string_lossy().into_owned(),
                        ],
                    )
                } else {
                    (interpreter, vec![code_file.to_string_lossy().into_owned()])
                }
            }
            Language::JavaScript => {
                (self.language.interpreter().to_string(), vec![code_file.to_string_lossy().into_owned()])
            }
        };

        let options = ProcessOptions {
            program,
            args,
            env,
            current_dir: Some(self.workspace_root.clone()),
            timeout: Some(Duration::from_secs(self.config.timeout_secs)),
            cancellation_token: None,
            stdout: StreamCaptureConfig {
                capture: true,
                max_bytes: self.config.max_output_bytes,
            },
            stderr: StreamCaptureConfig {
                capture: true,
                max_bytes: self.config.max_output_bytes,
            },
        };

        let process_output = AsyncProcessRunner::run(options).await.context("failed to execute code")?;

        let duration_ms = start.elapsed().as_millis();

        // Parse output - only allocate if needed
        let stdout = String::from_utf8_lossy(&process_output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&process_output.stderr).into_owned();

        // Extract JSON result if present
        let json_result = self.extract_json_result(&stdout, self.language)?;

        // Clean up temp files
        let _ = tokio::fs::remove_file(&code_file).await;
        let _ = tokio::fs::remove_dir_all(&ipc_dir).await;

        // Wait for IPC task to complete (with timeout)
        let ipc_result = async_utils::with_timeout(ipc_task, Duration::from_secs(1), "IPC handler task").await;

        if let Err(e) = ipc_result {
            debug!(error = %e, "IPC handler did not complete in time");
        }

        debug!(
            exit_code = process_output.exit_status.code().unwrap_or(-1),
            duration_ms,
            has_json_result = json_result.is_some(),
            "Code execution completed"
        );

        Ok(ExecutionResult {
            exit_code: process_output.exit_status.code().unwrap_or(-1),
            stdout,
            stderr,
            json_result,
            duration_ms,
        })
    }

    /// Prepare Python code with SDK and user code.
    fn prepare_python_code(&self, sdk: &str, user_code: &str) -> Result<String> {
        Ok(format!(
            "{sdk}\n\n# User code\n{user_code}\n\n# Capture result\nimport json\nif 'result' in dir():\n    print('__JSON_RESULT__')\n    print(json.dumps(result, default=str))\n    print('__END_JSON__')"
        ))
    }

    /// Prepare JavaScript code with SDK and user code.
    fn prepare_javascript_code(&self, sdk: &str, user_code: &str) -> Result<String> {
        Ok(format!(
            "{sdk}\n\n// User code\n(async () => {{\n{user_code}\n\n// Capture result\nif (typeof result !== 'undefined') {{\n  console.log('__JSON_RESULT__');\n  console.log(JSON.stringify(result, null, 2));\n  console.log('__END_JSON__');\n}}\n}})();\n"
        ))
    }

    /// Extract JSON result from stdout between markers.
    fn extract_json_result(&self, stdout: &str, _language: Language) -> Result<Option<Value>> {
        if !stdout.contains("__JSON_RESULT__") {
            return Ok(None);
        }

        let start_marker = "__JSON_RESULT__";
        let end_marker = "__END_JSON__";

        let start = match stdout.find(start_marker) {
            Some(pos) => pos + start_marker.len(),
            None => return Ok(None),
        };

        let end = match stdout[start..].find(end_marker) {
            Some(pos) => start + pos,
            None => return Ok(None),
        };

        let json_str = stdout[start..end].trim();

        match serde_json::from_str::<Value>(json_str) {
            Ok(value) => {
                debug!("Extracted JSON result from code output");
                Ok(Some(value))
            }
            Err(e) => {
                debug!(error = %e, "Failed to parse JSON result");
                Ok(None)
            }
        }
    }

    /// Generate SDK module imports for the target language.
    pub async fn generate_sdk(&self) -> Result<String> {
        match self.language {
            Language::Python3 => self.generate_python_sdk().await,
            Language::JavaScript => self.generate_javascript_sdk().await,
        }
    }

    /// Generate Python SDK with MCP tool wrappers.
    async fn generate_python_sdk(&self) -> Result<String> {
        debug!("Generating Python SDK for MCP tools");

        let tools = self.mcp_client.list_mcp_tools().await.context("failed to list MCP tools")?;
        // Typed descriptors: schema-driven signatures so the model sees
        // real parameter names instead of opaque `**kwargs`.
        let descriptors = super::code_mode::descriptors_from_mcp_tools(&tools);

        let mut sdk = String::from(
            r#"# MCP Tools SDK - Auto-generated
import json
import sys
import os
import time
from typing import Any, Dict, Optional
from uuid import uuid4

class MCPTools:
    """Interface to MCP tools from agent code via file-based IPC."""

    IPC_DIR = os.environ.get("VTCODE_IPC_DIR")

    def __init__(self):
        self._call_count = 0
        self._results = []
        if not self.IPC_DIR:
            raise RuntimeError("VTCODE_IPC_DIR is required for the VT Code SDK")
        os.makedirs(self.IPC_DIR, exist_ok=True)

    def _call_tool(self, name: str, args: Dict[str, Any]) -> Any:
        """Call an MCP tool via file-based IPC."""
        request_id = str(uuid4())

        # Write request
        request = {
            "id": request_id,
            "tool_name": name,
            "args": args
        }
        request_file = os.path.join(self.IPC_DIR, "request.json")
        with open(request_file, 'w') as f:
            json.dump(request, f)

        # Wait for response
        response_file = os.path.join(self.IPC_DIR, "response.json")
        timeout = 30
        start = time.time()
        while time.time() - start < timeout:
            if os.path.exists(response_file):
                with open(response_file, 'r') as f:
                    response = json.load(f)

                if response.get("id") == request_id:
                    # Clean up response
                    try:
                        os.remove(response_file)
                    except:
                        pass

                    if response.get("success"):
                        return response.get("result")
                    else:
                        raise RuntimeError(f"Tool error: {response.get('error', 'unknown error')}")

            time.sleep(0.1)

        raise TimeoutError(f"Tool '{name}' timed out after {timeout}s")

    def log(self, message: str) -> None:
        """Log a message that will be captured."""
        print(f"[LOG] {message}")

    def search(self, query: str, limit: int = 10):
        """Progressive discovery: full tool names + one-line descriptions
        matching `query`. Call `describe` for the full typed signature."""
        return self._call_tool('codemode.search', {"query": query, "limit": limit})

    def describe(self, name: str):
        """Full typed definition (description + JSON schema) for one tool."""
        return self._call_tool('codemode.describe', {"name": name})

# Initialize tools interface
mcp = MCPTools()
"#,
        );

        // Generate typed wrapper functions for each tool, omitting MCP
        // tools shadowed by a same-named builtin (inner dispatch prefers
        // builtins, so a shadowed wrapper would be unreachable).
        let shadowed = super::code_mode::builtin_name_set(self.builtin_executor.as_ref());
        for descriptor in &descriptors {
            if shadowed.contains(&descriptor.name) {
                continue;
            }
            sdk.push_str(&super::code_mode::render_python_wrapper(descriptor));
            sdk.push('\n');
        }

        // Expose built-in tools to code with the same `mcp._call_tool` IPC,
        // rendered through the same typed wrapper path as MCP tools so a
        // builtin with a registered schema gets a real signature.
        if let Some(builtin) = &self.builtin_executor {
            if let Ok(builtin_tools) = builtin.list_builtin_tools() {
                for tool in &builtin_tools {
                    sdk.push_str(&super::code_mode::render_python_wrapper(&super::code_mode::ToolDescriptor::from(
                        tool,
                    )));
                    sdk.push('\n');
                }
            }
        }

        Ok(sdk)
    }

    /// Generate JavaScript SDK with MCP tool wrappers.
    async fn generate_javascript_sdk(&self) -> Result<String> {
        debug!("Generating JavaScript SDK for MCP tools");

        let tools = self.mcp_client.list_mcp_tools().await.context("failed to list MCP tools")?;
        let descriptors = super::code_mode::descriptors_from_mcp_tools(&tools);

        let mut sdk = String::from(
            r#"// MCP Tools SDK - Auto-generated
const fs = require('fs');
const path = require('path');
const { v4: uuid4 } = require('uuid');

class MCPTools {
  constructor() {
    this.callCount = 0;
    this.results = [];
    this.ipcDir = process.env.VTCODE_IPC_DIR;
    if (!this.ipcDir) {
      throw new Error('VTCODE_IPC_DIR is required for the VT Code SDK');
    }
    if (!fs.existsSync(this.ipcDir)) {
      fs.mkdirSync(this.ipcDir, { recursive: true });
    }
  }

  async callTool(name, args = {}) {
    const requestId = uuid4();
    const request = {
      id: requestId,
      tool_name: name,
      args: args
    };

    const requestFile = path.join(this.ipcDir, 'request.json');
    fs.writeFileSync(requestFile, JSON.stringify(request, null, 2));

    // Wait for response
    const responseFile = path.join(this.ipcDir, 'response.json');
    const timeout = 30000; // 30s
    const start = Date.now();

    while (Date.now() - start < timeout) {
      try {
        if (fs.existsSync(responseFile)) {
          const response = JSON.parse(fs.readFileSync(responseFile, 'utf-8'));

          if (response.id === requestId) {
            // Clean up response
            try {
              fs.unlinkSync(responseFile);
            } catch (e) {}

            if (response.success) {
              return response.result;
            } else {
              throw new Error(`Tool error: ${response.error || 'unknown error'}`);
            }
          }
        }
      } catch (e) {
        if (e.code !== 'ENOENT') throw e;
      }

      await new Promise(r => setTimeout(r, 100));
    }

    throw new Error(`Tool '${name}' timed out after ${timeout}ms`);
  }

  log(message) {
    console.log(`[LOG] ${message}`);
  }

  // Progressive discovery: search returns matching tool names, describe
  // returns the full typed definition for one tool.
  async search(query, limit = 10) {
    return await this.callTool('codemode.search', { query, limit });
  }

  async describe(name) {
    return await this.callTool('codemode.describe', { name });
  }
}

const mcp = new MCPTools();

"#,
        );

        // Generate typed wrapper functions for each tool, omitting MCP
        // tools shadowed by a same-named builtin (see the Python SDK).
        let shadowed = super::code_mode::builtin_name_set(self.builtin_executor.as_ref());
        for descriptor in &descriptors {
            if shadowed.contains(&descriptor.name) {
                continue;
            }
            sdk.push_str(&super::code_mode::render_javascript_wrapper(descriptor));
            sdk.push('\n');
        }

        // Expose built-in tools to code with the same `mcp.callTool` IPC,
        // through the shared wrapper renderer (typed + metadata-escaped).
        if let Some(builtin) = &self.builtin_executor {
            if let Ok(builtin_tools) = builtin.list_builtin_tools() {
                for tool in &builtin_tools {
                    sdk.push_str(&super::code_mode::render_javascript_wrapper(
                        &super::code_mode::ToolDescriptor::from(tool),
                    ));
                    sdk.push('\n');
                }
            }
        }

        Ok(sdk)
    }
}

#[cfg(test)]
mod tests;
