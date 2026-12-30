pub const VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub summary: &'static str,
}

pub const ROOT_COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "<method> <url>",
        summary: "Send one HTTP request",
    },
    CommandSpec {
        name: "script <file.js>",
        summary: "Run JavaScript in the bundled runtime",
    },
    CommandSpec {
        name: "query <jsonpath|xpath>",
        summary: "Query a local response body",
    },
    CommandSpec {
        name: "codegen <target>",
        summary: "Generate a request snippet",
    },
    CommandSpec {
        name: "workspace <command>",
        summary: "Inspect and manage a local workspace",
    },
    CommandSpec {
        name: "completions <bash|zsh|fish>",
        summary: "Generate shell completions",
    },
];

pub const WORKSPACE_COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "list",
        summary: "List workspace collections and requests",
    },
    CommandSpec {
        name: "list-assets",
        summary: "List collection files, checksums, integrity, and usages",
    },
    CommandSpec {
        name: "restore-asset",
        summary: "Restore a missing collection file from a local source",
    },
    CommandSpec {
        name: "add-asset",
        summary: "Explicitly copy a local file into a collection",
    },
    CommandSpec {
        name: "move-asset",
        summary: "Move a request file within its collection and update references",
    },
    CommandSpec {
        name: "validate",
        summary: "Validate workspace storage without modifying it",
    },
    CommandSpec {
        name: "migrate",
        summary: "Preview or apply supported legacy schema migrations",
    },
    CommandSpec {
        name: "search",
        summary: "Search workspace metadata",
    },
    CommandSpec {
        name: "history",
        summary: "List or clear local execution history",
    },
    CommandSpec {
        name: "history-retention",
        summary: "View or configure local history retention",
    },
    CommandSpec {
        name: "preview-request",
        summary: "Preview a saved request without sending it",
    },
    CommandSpec {
        name: "create-collection",
        summary: "Create a collection",
    },
    CommandSpec {
        name: "link-collection",
        summary: "Register an existing collection",
    },
    CommandSpec {
        name: "rename-collection",
        summary: "Rename a collection",
    },
    CommandSpec {
        name: "create-folder",
        summary: "Create a collection folder",
    },
    CommandSpec {
        name: "rename-folder",
        summary: "Rename a collection folder",
    },
    CommandSpec {
        name: "move-folder",
        summary: "Move a collection folder",
    },
    CommandSpec {
        name: "delete-folder",
        summary: "Preview or delete a folder tree",
    },
    CommandSpec {
        name: "duplicate-folder",
        summary: "Duplicate a folder tree",
    },
    CommandSpec {
        name: "move-request-to-folder",
        summary: "Move a request into a folder",
    },
    CommandSpec {
        name: "reorder-item",
        summary: "Reorder a folder or request",
    },
    CommandSpec {
        name: "rename-request",
        summary: "Rename a saved request",
    },
    CommandSpec {
        name: "duplicate-request",
        summary: "Duplicate a saved request",
    },
    CommandSpec {
        name: "move-request",
        summary: "Move a saved request",
    },
    CommandSpec {
        name: "reorder-request",
        summary: "Reorder a saved request",
    },
    CommandSpec {
        name: "delete-request",
        summary: "Preview or delete a saved request",
    },
    CommandSpec {
        name: "set-request-metadata",
        summary: "Update request description, tags, and execution history setting",
    },
    CommandSpec {
        name: "set-collection-metadata",
        summary: "Update collection or folder description and tags",
    },
    CommandSpec {
        name: "edit-tags",
        summary: "Preview and apply tags to filtered workspace entities",
    },
    CommandSpec {
        name: "list-environments",
        summary: "List collection environments",
    },
    CommandSpec {
        name: "create-environment",
        summary: "Create a collection environment",
    },
    CommandSpec {
        name: "delete-environment",
        summary: "Delete a collection environment",
    },
    CommandSpec {
        name: "set-environment-variable",
        summary: "Set an environment variable",
    },
    CommandSpec {
        name: "set-collection-variable",
        summary: "Set a collection variable",
    },
    CommandSpec {
        name: "set-workspace-variable",
        summary: "Set a workspace variable",
    },
    CommandSpec {
        name: "preview-postman",
        summary: "Preview a Postman collection import",
    },
    CommandSpec {
        name: "import-postman",
        summary: "Import a Postman Collection Format v2.1 file",
    },
    CommandSpec {
        name: "preview-postman-environment",
        summary: "Preview a Postman environment import",
    },
    CommandSpec {
        name: "import-postman-environment",
        summary: "Import a Postman environment into a collection",
    },
    CommandSpec {
        name: "preview-curl",
        summary: "Preview a cURL command import",
    },
    CommandSpec {
        name: "import-curl",
        summary: "Import a cURL command into a collection",
    },
    CommandSpec {
        name: "list-examples",
        summary: "List saved response examples",
    },
    CommandSpec {
        name: "copy-example",
        summary: "Copy a saved response example",
    },
    CommandSpec {
        name: "edit-example",
        summary: "Edit response example metadata",
    },
    CommandSpec {
        name: "create-manual-example",
        summary: "Create a response example",
    },
    CommandSpec {
        name: "show-example",
        summary: "Print a saved response example",
    },
    CommandSpec {
        name: "default-example",
        summary: "Select the default response example",
    },
    CommandSpec {
        name: "delete-example",
        summary: "Delete a saved response example",
    },
    CommandSpec {
        name: "run-request",
        summary: "Run one saved request",
    },
    CommandSpec {
        name: "run-collection",
        summary: "Run selected collection requests",
    },
];

pub const REQUEST_OPTIONS: &[&str] = &[
    "--query",
    "--path-var",
    "--header",
    "--body",
    "--json",
    "--body-file",
    "--content-type",
    "--env-var",
    "--global-var",
    "--timeout-ms",
    "--insecure",
    "--no-follow-redirects",
    "--max-redirects",
    "--sensitive-header",
    "--allow-sensitive-redirect-headers",
    "--output",
    "--show-request-headers",
];

pub const WORKSPACE_OPTIONS: &[&str] = &[
    "--environment",
    "--path-var",
    "--env-var",
    "--global-var",
    "--request",
    "--request-path",
    "--folder",
    "--preview-selection",
    "--tag",
    "--on-error",
    "--insecure",
    "--show-request-headers",
    "--output",
    "--data-file",
    "--data-format",
    "--iteration",
    "--report-json",
    "--report-jsonl",
    "--report-junit",
    "--report-html",
    "--report-include-request-body",
    "--report-include-response-body",
    "--report-include-headers",
    "--report-exclude-header",
    "--report-include-variables",
    "--report-reveal-sensitive",
    "--large-file-preflight-json",
    "--events-stderr",
    "--events-jsonl",
    "--save-example",
    "--update-example",
    "--confirm-response-body-secrets",
    "--script-timeout-ms",
    "--script-memory-bytes",
    "--script-stack-bytes",
    "--script-output-bytes",
    "--description",
    "--clear-tags",
    "--workspace",
    "--collection",
    "--type",
    "--protocol",
    "--method",
    "--include-body-and-scripts",
    "--curl",
    "--reason",
    "--response-header",
    "--clear",
    "--yes",
];

pub fn is_workspace_command(name: &str) -> bool {
    WORKSPACE_COMMANDS
        .iter()
        .any(|command| command.name.eq_ignore_ascii_case(name))
}

pub const HTTP_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "trace", "connect",
];

pub const COMPLETION_SHELLS: &[&str] = &["bash", "zsh", "fish"];

#[cfg(test)]
mod tests {
    use super::{
        COMPLETION_SHELLS, ROOT_COMMANDS, VERSION, WORKSPACE_COMMANDS, is_workspace_command,
    };

    #[test]
    fn command_model_is_versioned_and_has_unique_names() {
        assert_eq!(VERSION, 1);
        for commands in [ROOT_COMMANDS, WORKSPACE_COMMANDS] {
            let mut names = commands
                .iter()
                .map(|command| command.name)
                .collect::<Vec<_>>();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), commands.len());
        }
    }

    #[test]
    fn completion_shells_are_explicitly_supported() {
        assert_eq!(COMPLETION_SHELLS, &["bash", "zsh", "fish"]);
    }

    #[test]
    fn workspace_command_lookup_uses_the_versioned_catalog() {
        assert!(is_workspace_command("run-request"));
        assert!(is_workspace_command("run-collection"));
        assert!(is_workspace_command("validate"));
        assert!(is_workspace_command("migrate"));
        assert!(is_workspace_command("LIST"));
        assert!(!is_workspace_command("run-unknown"));
    }
}
