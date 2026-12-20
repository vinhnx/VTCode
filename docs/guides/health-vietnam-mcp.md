# Health Vietnam MCP

Connect VT Code to [Health Vietnam](https://github.com/healthvietnam/healthvietnam.com), a read-only public medical reference and WHO Asia-Pacific clinical calculator server, over VT Code's Streamable HTTP MCP client at `https://healthvietnam.com/mcp`. No account, API key, or OAuth login is required; content is published under CC BY 4.0 for informational and educational reference rather than medical diagnosis.

## Configure the provider

Merge the [runnable example](../examples/health-vietnam-mcp.toml) into your trusted `vtcode.toml`:

```toml
[mcp]
enabled = true
experimental_use_rmcp_client = true

[[mcp.providers]]
name = "health-vietnam"
enabled = true
endpoint = "https://healthvietnam.com/mcp"
http_headers = { "User-Agent" = "VTCode/health-vietnam-mcp" }
```

Keep existing providers, timeouts, allowlists, and model settings intact. Do not add `api_key_env`, OAuth settings, or an `Authorization` header. The `User-Agent` header identifies VT Code to the edge endpoint (`HTTP 200` verified against `tools/list`).

If you enforce endpoint requirements, append `https://healthvietnam.com/mcp` to `mcp.requirements.allowed_http_endpoints`. If you enforce per-provider allowlists, you can limit access to read-only reference and calculator lookup tools:

```toml
[mcp.allowlist.providers.health-vietnam]
tools = ["search_medical_guides", "list_health_topics", "calculate_health_metric"]
```

## Verify and use

```bash
vtcode mcp get health-vietnam
vtcode mcp list
```

Start a session and pass only de-identified numeric parameters or general public queries — never send PII or protected health information (PHI) to a public remote MCP endpoint.

Available read-only tools (`12` total in `tools/list`, including `search_medical_guides`, `get_medical_knowledge_graph`, `search_medical_hubs`, `list_health_topics`, `recommend_clinical_tools`, `calculate_health_metric`, `get_clinical_methodology`, `get_health_quiz_methodology`, `calculate_vn_salary_benefits`, `search_medical_directory`, `search_healthcare_jobs`, `get_career_knowledge_graph`).

## Troubleshooting and removal

- Verify `enabled = true` on `[mcp]` and `[[mcp.providers]]` and confirm HTTPS reachability to `https://healthvietnam.com/mcp`.
- To disable only this integration, set `enabled = false` or remove its `[[mcp.providers]]` block.
