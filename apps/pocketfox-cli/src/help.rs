use crate::command_model::{
    COMPLETION_SHELLS, HTTP_METHODS, REQUEST_OPTIONS, ROOT_COMMANDS, VERSION, WORKSPACE_COMMANDS,
    WORKSPACE_OPTIONS,
};

const GLOBAL_OPTIONS: &[&str] = &["--non-interactive"];

pub(super) const REQUEST: &str = "Usage: pocketfox-cli <method> <url> [request options]\nUse --body-file - to read raw request bytes from stdin and --output - to write only raw response bytes to stdout. Diagnostics remain on stderr. Run `pocketfox-cli --help` to list request options.";
pub(super) const SCRIPT: &str = "Usage: pocketfox-cli script <file.js>";
pub(super) const QUERY: &str = "Usage: pocketfox-cli query <jsonpath|xpath> <expression> <response-body-file> [--charset <name>]";
pub(super) const CODEGEN: &str = "Usage: pocketfox-cli codegen <curl|rust-reqwest|javascript-fetch|python-requests|go-net-http|java-http-client> <method> <url> [request options]";

pub(super) fn is_help_argument(value: &str) -> bool {
    matches!(value, "-h" | "--help")
}

pub(super) fn general() -> String {
    let mut output = format!(
        "PocketFox local API client · command model v{VERSION}\nUsage: pocketfox-cli [--non-interactive] <COMMAND>\n\nCommands:\n"
    );
    for command in ROOT_COMMANDS {
        output.push_str(&format!("  {:28} {}\n", command.name, command.summary));
    }
    output.push_str("\nHTTP request options:");
    append_names(&mut output, REQUEST_OPTIONS);
    output.push_str("\nGlobal options:\n  --non-interactive  Never prompt; missing required input returns an error.\n");
    output.push_str("Use -h or --help after a command to show its usage.\n");
    output.push_str("Exit codes: 0 success, 1 internal/unclassified, 2 invalid input, 3 failed assertions, 4 HTTP transport, 130 cancelled.\n");
    output
}

pub(super) fn workspace() -> String {
    let mut output = format!(
        "PocketFox workspace commands · command model v{VERSION}\nUsage: pocketfox-cli workspace <COMMAND> [ARGS]\n\nCommands:\n"
    );
    for command in WORKSPACE_COMMANDS {
        output.push_str(&format!("  {:28} {}\n", command.name, command.summary));
    }
    output.push_str("\nWorkspace options:");
    append_names(&mut output, WORKSPACE_OPTIONS);
    output.push('\n');
    output
}

pub(super) fn workspace_command(action: &str) -> String {
    if action.eq_ignore_ascii_case("run-collection") {
        return "Usage: pocketfox-cli workspace run-collection <collection-id> [workspace-path] [--request <id> ... | --request-path <relative-path> ... | --tag <tag> ... | --folder <id>] [--preview-selection] [run options]\nSelectors are combined; the preview lists matched requests in collection order and sends no requests. Repeated --request IDs preserve the specified order. Use --report-jsonl - to write only versioned run/step records to stdout.\n".into();
    }
    if action.eq_ignore_ascii_case("run-request") {
        return "Usage: pocketfox-cli workspace run-request <collection-id> <request-id> [workspace-path] [--output <path|->] [--events-jsonl <path|->] [request options]\nUse --strict-write with --save-example or --update-example to reject detected secret findings. Without strict mode, findings are reported by location; matched text is never printed. Diagnostics remain on stderr.\n".into();
    }
    if action.eq_ignore_ascii_case("list-assets") {
        return "Usage: pocketfox-cli workspace list-assets [workspace-path]\nList collection-owned request files and response-example bodies as versioned JSON.\n".into();
    }
    if action.eq_ignore_ascii_case("restore-asset") {
        return "Usage: pocketfox-cli workspace restore-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]\nCopy a local file to restore a missing collection asset. Large files require explicit confirmation.\n".into();
    }
    if action.eq_ignore_ascii_case("add-asset") {
        return "Usage: pocketfox-cli workspace add-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]\nExplicitly copy a local file into collection request-files. Large files require explicit confirmation.\n".into();
    }
    if action.eq_ignore_ascii_case("move-asset") {
        return "Usage: pocketfox-cli workspace move-asset <collection-id> <source-relative-path> <destination-relative-path> [workspace-path]\nMove a request file within its collection and update all saved request references.\n".into();
    }
    if action.eq_ignore_ascii_case("set-collection-metadata") {
        return "Usage: pocketfox-cli workspace set-collection-metadata <collection-id> [workspace-path] [--folder folder-id] [--description markdown] [--tag tag ... | --clear-tags] [--strict-write]\nPossible secret patterns are reported by location; --strict-write blocks the metadata update. Matched text is never printed.\n".into();
    }
    if action.eq_ignore_ascii_case("set-request-metadata") {
        return "Usage: pocketfox-cli workspace set-request-metadata <collection-id> <request-id> [workspace-path] [--description markdown] [--tag tag ... | --clear-tags] [--record-history true|false] [--strict-write]\nUpdate saved request metadata. In strict-write mode, possible secret findings block this write; matched text is never printed.\n".into();
    }
    if action.eq_ignore_ascii_case("set-environment-variable") {
        return "Usage: pocketfox-cli workspace set-environment-variable <collection-id> <environment-id> <name> <value> [workspace-path] [--strict-write]\nPossible secret patterns are reported by location; --strict-write blocks the environment update. Matched text is never printed.\n".into();
    }
    if action.eq_ignore_ascii_case("set-collection-variable") {
        return "Usage: pocketfox-cli workspace set-collection-variable <collection-id> <name> <value> [workspace-path] [--strict-write]\nSet an ordinary collection variable. Possible secret patterns are reported by location; --strict-write blocks the write. Matched text is never printed.\n".into();
    }
    if action.eq_ignore_ascii_case("set-workspace-variable") {
        return "Usage: pocketfox-cli workspace set-workspace-variable <name> <value> [workspace-path] [--strict-write]\nSet an ordinary workspace variable. Possible secret patterns are reported by location; --strict-write blocks the write. Matched text is never printed.\n".into();
    }
    if action.eq_ignore_ascii_case("edit-example") {
        return "Usage: pocketfox-cli workspace edit-example <collection-id> <request-id> <example-id> <name> <success|error> <environment-id|none> <description> [workspace-path] [--tag tag ... | --clear-tags] [--strict-write]\nUpdate saved response-example metadata. Strict mode rejects possible secret findings before writing; non-strict mode reports locations without matched text.\n".into();
    }
    if action.eq_ignore_ascii_case("edit-example") {
        return "Usage: pocketfox-cli workspace edit-example <collection-id> <request-id> <example-id> <name> <success|error> <environment-id|none> <description> [workspace-path] [--tag tag ... | --clear-tags]\nUpdate saved response-example details and tags.\n".into();
    }
    if action.eq_ignore_ascii_case("edit-tags") {
        return "Usage: pocketfox-cli workspace edit-tags [workspace-path] [--query text] [--collection id] [--type collection|folder|request|response-example] [--where-tag tag] [--add tag ...] [--remove tag ...] [--yes] [--strict-write]\nPrint the affected entities and resulting tags first; pass --yes to apply the preview. Strict mode blocks possible secret patterns. Matched text is never printed.\n".into();
    }
    if action.eq_ignore_ascii_case("import-curl") {
        return "Usage: pocketfox-cli workspace import-curl <command-file|-> <collection-id> [workspace-path] [--accept-losses] [--strict-write]\nPossible secret patterns in tracked request fields are reported by location; --strict-write blocks the import before files are copied or saved. Matched text is never printed.\n".into();
    }
    if action.eq_ignore_ascii_case("import-postman") {
        return "Usage: pocketfox-cli workspace import-postman <collection.json> [workspace-path] [--accept-losses]\nReview the preview for unsupported data and possible secret patterns. --accept-losses explicitly confirms importing after that review.\n".into();
    }
    if action.eq_ignore_ascii_case("create-manual-example") {
        return "Usage: pocketfox-cli workspace create-manual-example <collection-id> <request-id> <name> <status> <body-file> [workspace-path] --confirm-response-body-secrets [--strict-write] [options]\nPossible secret patterns are reported by location; --strict-write blocks the example before its body is saved. Matched text is never printed.\n".into();
    }
    let name_write_usage = match action.to_ascii_lowercase().as_str() {
        "create-collection" => Some("create-collection <name> [path]"),
        "create-folder" => {
            Some("create-folder <collection-id> <name> <parent-folder-id|root> [workspace-path]")
        }
        "rename-folder" => {
            Some("rename-folder <collection-id> <folder-id> <new-name> [workspace-path]")
        }
        "rename-collection" => Some("rename-collection <collection-id> <new-name> [path]"),
        "rename-request" => Some("rename-request <collection-id> <request-id> <new-name> [path]"),
        "duplicate-request" => {
            Some("duplicate-request <collection-id> <request-id> <new-name> [path]")
        }
        "copy-example" => Some(
            "copy-example <collection-id> <request-id> <example-id> <new-name> [workspace-path]",
        ),
        "create-environment" => Some("create-environment <collection-id> <name> [path]"),
        _ => None,
    };
    if let Some(usage) = name_write_usage {
        let summary = WORKSPACE_COMMANDS
            .iter()
            .find(|command| command.name.eq_ignore_ascii_case(action))
            .map(|command| command.summary)
            .unwrap_or("Update a workspace entity.");
        return format!(
            "Usage: pocketfox-cli workspace {action} [ARGS]\n{summary}\nSyntax: pocketfox-cli workspace {usage} [--strict-write]\nPossible secret patterns in the new name or copied content are reported by location; --strict-write blocks the write. Matched text is never printed.\n"
        );
    }
    if action.eq_ignore_ascii_case("add-asset") {
        return "Usage: pocketfox-cli workspace add-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]\nExplicitly copy a local file into collection request-files. Large files require explicit confirmation.\n".into();
    }
    let summary = WORKSPACE_COMMANDS
        .iter()
        .find(|command| command.name.eq_ignore_ascii_case(action))
        .map(|command| command.summary);
    match summary {
        Some(summary) => format!(
            "Usage: pocketfox-cli workspace {action} [ARGS]\n{summary}\nRun `pocketfox-cli workspace --help` to list workspace commands.\n"
        ),
        None => format!(
            "Usage: pocketfox-cli workspace {action} [ARGS]\nRun `pocketfox-cli workspace --help` to list workspace commands.\n"
        ),
    }
}

pub(super) fn completion(shell: &str) -> Result<String, String> {
    match shell {
        "bash" => Ok(bash_completion()),
        "zsh" => Ok(zsh_completion()),
        "fish" => Ok(fish_completion()),
        _ => Err(format!(
            "unsupported shell `{shell}`; supported shells: {}",
            COMPLETION_SHELLS.join(", ")
        )),
    }
}

pub(super) fn completion_usage() -> String {
    format!(
        "Usage: pocketfox-cli completions <{}>",
        COMPLETION_SHELLS.join("|")
    )
}

fn append_names(output: &mut String, names: &[&str]) {
    output.push('\n');
    for chunk in names.chunks(5) {
        output.push_str("  ");
        output.push_str(&chunk.join("  "));
        output.push('\n');
    }
}

fn bash_completion() -> String {
    let root = root_completions();
    let workspace = workspace_completions();
    let request_options = REQUEST_OPTIONS
        .iter()
        .chain(GLOBAL_OPTIONS)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let workspace_options = WORKSPACE_OPTIONS
        .iter()
        .chain(GLOBAL_OPTIONS)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "_pocketfox_cli() {{\n  local cur\n  cur=\"${{COMP_WORDS[COMP_CWORD]}}\"\n  COMPREPLY=()\n  if (( COMP_CWORD == 1 )); then\n    COMPREPLY=( $(compgen -W \"{root}\" -- \"$cur\") )\n  elif [[ ${{COMP_WORDS[1]}} == workspace && COMP_CWORD == 2 ]]; then\n    COMPREPLY=( $(compgen -W \"{workspace} -h --help\" -- \"$cur\") )\n  elif [[ ${{COMP_WORDS[1]}} == completions && COMP_CWORD == 2 ]]; then\n    COMPREPLY=( $(compgen -W \"bash zsh fish\" -- \"$cur\") )\n  elif [[ $cur == -* ]]; then\n    if [[ ${{COMP_WORDS[1]}} == workspace ]]; then\n      COMPREPLY=( $(compgen -W \"{workspace_options} -h --help\" -- \"$cur\") )\n    else\n      COMPREPLY=( $(compgen -W \"{request_options} -h --help\" -- \"$cur\") )\n    fi\n  fi\n}}\ncomplete -F _pocketfox_cli pocketfox-cli\n"
    )
}

fn zsh_completion() -> String {
    let roots = root_completions();
    let workspace = workspace_completions();
    let request_options = REQUEST_OPTIONS
        .iter()
        .chain(GLOBAL_OPTIONS)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let workspace_options = WORKSPACE_OPTIONS
        .iter()
        .chain(GLOBAL_OPTIONS)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "#compdef pocketfox-cli\nlocal -a commands workspace_commands shells\ncommands=({roots})\nworkspace_commands=({workspace})\nshells=(bash zsh fish)\nif [[ $words[2] == workspace && $CURRENT -eq 3 ]]; then\n  _describe 'workspace command' workspace_commands\nelif [[ $words[2] == completions && $CURRENT -eq 3 ]]; then\n  _describe 'shell' shells\nelif [[ $words[CURRENT] == -* ]]; then\n  if [[ $words[2] == workspace ]]; then\n    _values 'workspace option' {workspace_options}\n  else\n    _values 'request option' {request_options}\n  fi\nelse\n  _describe 'command' commands\nfi\n"
    )
}

fn fish_completion() -> String {
    let root = root_completions();
    let workspace = workspace_completions();
    let http_methods = HTTP_METHODS.join(" ");
    let request_options = REQUEST_OPTIONS
        .iter()
        .chain(GLOBAL_OPTIONS)
        .map(|option| {
            format!(
                "complete -c pocketfox-cli -n '__fish_seen_subcommand_from {http_methods}' -l {}",
                option.trim_start_matches("--")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let workspace_options = WORKSPACE_OPTIONS
        .iter()
        .chain(GLOBAL_OPTIONS)
        .map(|option| {
            format!(
                "complete -c pocketfox-cli -n '__fish_seen_subcommand_from workspace' -l {}",
                option.trim_start_matches("--")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "complete -c pocketfox-cli -f\ncomplete -c pocketfox-cli -n '__fish_use_subcommand' -a '{root}'\ncomplete -c pocketfox-cli -n '__fish_seen_subcommand_from workspace' -a '{workspace}'\ncomplete -c pocketfox-cli -n '__fish_seen_subcommand_from completions' -a 'bash zsh fish'\n{request_options}\n{workspace_options}\n"
    )
}

fn root_completions() -> String {
    let mut names = HTTP_METHODS.to_vec();
    names.extend(ROOT_COMMANDS.iter().filter_map(|command| {
        command
            .name
            .split_whitespace()
            .next()
            .filter(|name| !name.starts_with('<'))
    }));
    names.extend(["-h", "--help"]);
    names.extend(GLOBAL_OPTIONS);
    names.join(" ")
}

fn workspace_completions() -> String {
    WORKSPACE_COMMANDS
        .iter()
        .map(|command| command.name)
        .chain(["-h", "--help"])
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{completion, general, workspace, workspace_command};
    use crate::command_model::{ROOT_COMMANDS, WORKSPACE_COMMANDS};

    #[test]
    fn help_is_generated_from_the_versioned_command_model() {
        let general = general();
        let workspace = workspace();
        for command in ROOT_COMMANDS {
            assert!(general.contains(command.name));
            assert!(general.contains(command.summary));
        }
        for command in WORKSPACE_COMMANDS {
            assert!(workspace.contains(command.name));
            assert!(workspace.contains(command.summary));
        }
    }

    #[test]
    fn shell_completions_are_generated_from_model_commands() {
        for shell in ["bash", "zsh", "fish"] {
            let completion = completion(shell).unwrap();
            assert!(completion.contains("workspace"));
            assert!(completion.contains("run-collection"));
        }
        assert!(completion("powershell").is_err());
    }

    #[test]
    fn environment_variable_help_documents_secret_preflight() {
        let help = workspace_command("set-environment-variable");
        assert!(help.contains("--strict-write"));
        assert!(help.contains("Matched text is never printed"));
    }

    #[test]
    fn metadata_write_help_documents_strict_secret_preflight() {
        for action in [
            "set-collection-metadata",
            "edit-tags",
            "import-curl",
            "create-manual-example",
            "create-collection",
            "create-folder",
            "rename-folder",
            "rename-collection",
            "rename-request",
            "duplicate-request",
            "copy-example",
            "create-environment",
        ] {
            let help = workspace_command(action);
            assert!(help.contains("--strict-write"));
            assert!(help.contains("Matched text is never printed"));
        }
    }

    #[test]
    fn postman_collection_import_help_documents_secret_review() {
        let help = workspace_command("import-postman");
        assert!(help.contains("--accept-losses"));
        assert!(help.contains("possible secret patterns"));
        assert!(help.contains("after that review"));
    }
}
