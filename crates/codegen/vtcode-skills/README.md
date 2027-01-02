# vtcode-skills

Skill types, discovery, loading, and validation for VT Code.

Provides the core skill system including skill manifests, validation, and template rendering.

<!-- cargo-rdme start -->

## vtcode-skills - Skill Types, Discovery, and Validation

Provides the core skill system for VT Code including skill manifests, validation, and template rendering.

<!-- cargo-rdme end -->

## Modules

| Module                 | Purpose                                     |
| ---------------------- | ------------------------------------------- |
| `authoring`            | Skill authoring and creation tools          |
| `command_skills`       | Built-in command skill definitions          |
| `container_validation` | Container validation rules                  |
| `enhanced_validator`   | Enhanced validation with custom rules       |
| `file_references`      | File reference resolution                   |
| `locations`            | Skill discovery bounds and skip list        |
| `manifest`             | Skill manifest parsing and types            |
| `model`                | Skill model types                           |
| `prompt_integration`   | Prompt integration for skills               |
| `render`               | Skill content rendering                     |
| `system`               | System-level skill management               |
| `types`                | Core skill types                            |
| `validation_report`    | Validation report generation                |

## Features

- **Manifest-based**: YAML/JSON skill manifests with validation
- **Template rendering**: Render skill content with variable substitution
- **Validation**: Comprehensive skill validation with detailed reports

## Dependencies

- `vtcode-commons` (shared primitives, error types)
- `vtcode-config` (configuration loading)
