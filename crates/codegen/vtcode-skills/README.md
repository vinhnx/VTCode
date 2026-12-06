# vtcode-skills

Skill types, discovery, loading, and validation for VT Code.

Provides the core skill system including skill manifests, validation, bundling, template rendering, and native plugin
support.

<!-- cargo-rdme start -->

## vtcode-skills - Skill Types, Discovery, and Validation

Provides the core skill system for VT Code including skill manifests, validation, bundling, template rendering, and
native plugin support.

<!-- cargo-rdme end -->

## Modules

| Module                 | Purpose                                     |
| ---------------------- | ------------------------------------------- |
| `authoring`            | Skill authoring and creation tools          |
| `bundle`               | Skill packaging and bundling                |
| `command_skills`       | Built-in command skill definitions          |
| `container_validation` | Container validation rules                  |
| `enhanced_validator`   | Enhanced validation with custom rules       |
| `file_references`      | File reference resolution                   |
| `locations`            | Skill discovery bounds and skip list        |
| `manifest`             | Skill manifest parsing and types            |
| `model`                | Skill model types                           |
| `native_plugin`        | Native plugin loading via dynamic libraries |
| `prompt_integration`   | Prompt integration for skills               |
| `render`               | Skill content rendering                     |
| `system`               | System-level skill management               |
| `types`                | Core skill types                            |
| `validation_report`    | Validation report generation                |
| `versioning`           | Skill versioning support                    |

## Features

- **Manifest-based**: YAML/JSON skill manifests with validation
- **Bundling**: Package skills for distribution
- **Native plugins**: Load compiled dynamic libraries only from explicitly trusted, user/application-managed locations
- **Template rendering**: Render skill content with variable substitution
- **Validation**: Comprehensive skill validation with detailed reports

## Dependencies

- `vtcode-commons` (shared primitives, error types)
- `vtcode-config` (configuration loading)
