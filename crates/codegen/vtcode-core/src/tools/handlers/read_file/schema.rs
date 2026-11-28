//! `read_file` tool JSON schema (moved from the handler impl).

use serde_json::{Value, json};

pub(super) fn read_file_schema() -> Option<Value> {
    Some(json!({
        "type": "object",
        "properties": {
            "file_path": {
                "type": "string",
                "description": "Absolute path to the file to read (for single-file mode)"
            },
            "offset": {
                "type": "integer",
                "description": "1-indexed line number to start from (default: 1)",
                "default": 1,
                "minimum": 1
            },
            "limit": {
                "type": "integer",
                "description": "Maximum lines to return. Requests above the configurable absolute cap (`max_read_lines`) are clamped, and the response carries `next_read_args` to continue reading.",
                "default": crate::tools::read_limits::read_limit_lines(),
                "minimum": 1
            },
            "mode": {
                "type": "string",
                "enum": ["slice", "indentation"],
                "description": "Read mode: slice for simple range, indentation for block",
                "default": "slice"
            },
            "indentation": {
                "description": "Indentation settings when mode=indentation",
                "anyOf": [
                    {"type": "boolean"},
                    {
                        "type": "object",
                        "properties": {
                            "anchor_line": {
                                "type": "integer",
                                "description": "Line number to anchor on (defaults to offset)"
                            },
                            "max_levels": {
                                "type": "integer",
                                "description": "Max indentation depth (0=unlimited)",
                                "default": 0
                            },
                            "include_siblings": {
                                "type": "boolean",
                                "description": "Include sibling blocks",
                                "default": false
                            },
                            "include_header": {
                                "type": "boolean",
                                "description": "Include header lines above anchor",
                                "default": true
                            },
                            "max_lines": {
                                "type": "integer",
                                "description": "Hard cap on returned lines"
                            }
                        }
                    }
                ]
            },
            "max_tokens": {
                "type": "integer",
                "description": "Optional token limit for response (approximate)"
            },
            "condense": {
                "type": "boolean",
                "description": "Condense long outputs to head/tail (default: true)",
                "default": true
            },
            "offset_bytes": {
                "type": "integer",
                "description": "Byte offset (0-indexed) to start reading from. Enables byte-range read mode.",
                "minimum": 0
            },
            "page_size_bytes": {
                "type": "integer",
                "description": "Number of bytes to read. Accepts alias `length`. Default: 8192.",
                "alias": "length",
                "minimum": 1
            },
            "reads": {
                "type": "array",
                "description": "Batch mode: array of file read requests to execute in parallel",
                "items": {
                    "type": "object",
                    "properties": {
                        "file_path": {
                            "type": "string",
                            "description": "Absolute path to the file"
                        },
                        "offset": {
                            "type": "integer",
                            "description": "1-indexed start line (default: 1)"
                        },
                        "limit": {
                            "type": "integer",
                            "description": "Max lines to return (default: 500 for batch)"
                        },
                        "ranges": {
                            "type": "array",
                            "description": "Multiple ranges from the same file",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "offset": { "type": "integer" },
                                    "limit": { "type": "integer" },
                                    "mode": { "type": "string", "enum": ["slice", "indentation"] }
                                }
                            }
                        }
                    },
                    "required": ["file_path"]
                }
            },
            "max_concurrency": {
                "type": "integer",
                "description": "Batch mode: max concurrent file reads (default: 8)",
                "default": 8
            }
        }
    }))
}
