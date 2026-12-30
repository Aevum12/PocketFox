use pocketfox_core::{
    CollectionItemSummary, PartialRequestPlan, RequestPreview, WorkspaceSearchCriteria,
    WorkspaceSearchEntityType, WorkspaceSearchResponse, WorkspaceSummary, WorkspaceTagEditTarget,
    add_workspace_asset, apply_workspace_migration, apply_workspace_tag_edit,
    clear_execution_history, copy_response_example, create_collection,
    create_collection_environment, create_collection_folder, default_workspace_path,
    delete_collection_environment, delete_collection_folder, delete_collection_request,
    duplicate_collection_folder, duplicate_collection_request, execution_history_retention,
    import_postman_collection, link_collection, list_collection_environments,
    list_execution_history, list_response_examples, list_workspace_assets,
    load_collection_entity_metadata, load_collection_environment, load_collection_request,
    load_collection_variable_values, load_response_example, load_workspace_variable_values,
    move_collection_folder, move_collection_request, move_collection_request_to_folder,
    move_workspace_asset, open_workspace, plan_workspace_migration,
    preview_collection_folder_deletion, preview_collection_request_deletion, preview_curl_import,
    preview_postman_collection, preview_postman_environment, preview_workspace_tag_edit,
    read_response_example_body, rename_collection, rename_collection_folder,
    rename_collection_request, reorder_collection_item, reorder_collection_request,
    restore_missing_workspace_asset, save_collection_entity_metadata, save_collection_environment,
    save_collection_request, save_collection_variable_values, save_workspace_variable_values,
    scan_curl_import_secret_leaks, scan_response_example_metadata_update_secret_leaks,
    scan_saved_request_secret_leaks, search_workspace, set_execution_history_retention,
    update_response_example_metadata, validate_workspace,
};
use std::{fmt::Write as _, path::PathBuf};

pub(super) fn run_workspace(
    action: &str,
    mut args: impl Iterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    match action.to_ascii_lowercase().as_str() {
        "list" => {
            let root = args
                .next()
                .map(PathBuf::from)
                .or_else(default_workspace_path)
                .ok_or("home directory is unavailable")?;
            let workspace = open_workspace(root)?;
            print!("{}", workspace_listing(&workspace));
            Ok(())
        }
        "list-assets" => {
            let root = workspace_root(args.next())?;
            if args.next().is_some() {
                return Err("usage: pocketfox-cli workspace list-assets [workspace-path]".into());
            }
            let assets = list_workspace_assets(root)?;
            println!("{}", workspace_assets_json(&assets)?);
            Ok(())
        }
        "restore-asset" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace restore-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]")?;
            let asset_path = args.next().ok_or("usage: pocketfox-cli workspace restore-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]")?;
            let source_path = args.next().ok_or("usage: pocketfox-cli workspace restore-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]")?;
            let mut remaining = args.collect::<Vec<_>>();
            let confirm_large_file = remaining.iter().any(|argument| argument == "--confirm-large-file");
            remaining.retain(|argument| argument != "--confirm-large-file");
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace restore-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]".into());
            }
            let root = workspace_root(remaining.into_iter().next())?;
            restore_missing_workspace_asset(
                root,
                &collection_id,
                &asset_path,
                source_path,
                confirm_large_file,
            )?;
            println!("Restored {asset_path} in collection {collection_id}");
            Ok(())
        }
        "add-asset" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace add-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]")?;
            let asset_path = args.next().ok_or("usage: pocketfox-cli workspace add-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]")?;
            let source_path = args.next().ok_or("usage: pocketfox-cli workspace add-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]")?;
            let mut remaining = args.collect::<Vec<_>>();
            let confirm_large_file = remaining.iter().any(|argument| argument == "--confirm-large-file");
            remaining.retain(|argument| argument != "--confirm-large-file");
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace add-asset <collection-id> <asset-relative-path> <source-file> [workspace-path] [--confirm-large-file]".into());
            }
            let root = workspace_root(remaining.into_iter().next())?;
            add_workspace_asset(
                root,
                &collection_id,
                &asset_path,
                source_path,
                confirm_large_file,
            )?;
            println!("Added {asset_path} to collection {collection_id}");
            Ok(())
        }
        "move-asset" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace move-asset <collection-id> <source-relative-path> <destination-relative-path> [workspace-path]")?;
            let source_path = args.next().ok_or("usage: pocketfox-cli workspace move-asset <collection-id> <source-relative-path> <destination-relative-path> [workspace-path]")?;
            let destination_path = args.next().ok_or("usage: pocketfox-cli workspace move-asset <collection-id> <source-relative-path> <destination-relative-path> [workspace-path]")?;
            let root = workspace_root(args.next())?;
            if args.next().is_some() {
                return Err("usage: pocketfox-cli workspace move-asset <collection-id> <source-relative-path> <destination-relative-path> [workspace-path]".into());
            }
            let updated = move_workspace_asset(root, &collection_id, &source_path, &destination_path)?;
            println!("Moved {source_path} to {destination_path}; updated {} reference owner(s)", updated.len());
            Ok(())
        }
        "validate" => {
            let root = workspace_root(args.next())?;
            if args.next().is_some() {
                return Err("usage: pocketfox-cli workspace validate [workspace-path]".into());
            }
            let report = validate_workspace(root);
            println!("{}", serde_json::to_string_pretty(&report)?);
            if report.valid {
                Ok(())
            } else {
                Err("workspace validation failed".into())
            }
        }
        "migrate" => {
            let root = workspace_root(args.next())?;
            let apply = match args.next().as_deref() {
                None => false,
                Some("--apply") => true,
                Some(_) => return Err("usage: pocketfox-cli workspace migrate [workspace-path] [--apply]".into()),
            };
            if args.next().is_some() {
                return Err("usage: pocketfox-cli workspace migrate [workspace-path] [--apply]".into());
            }
            let plan = plan_workspace_migration(&root)?;
            if apply {
                let result = apply_workspace_migration(&root, &plan)?;
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!("{}", serde_json::to_string_pretty(&plan)?);
            }
            Ok(())
        }
        "create-collection" => {
            let name = args
                .next()
                .ok_or("usage: pocketfox-cli workspace create-collection <name> [path] [--strict-write]")?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace create-collection <name> [path] [--strict-write]".into());
            }
            check_name_write_secret_findings(&name, strict_write, "collection name")?;
            let root = remaining.into_iter().next().map(PathBuf::from)
                .or_else(default_workspace_path)
                .ok_or("home directory is unavailable")?;
            let collection = create_collection(root, &name)?;
            println!("Created collection {} ({})", collection.name, collection.id);
            Ok(())
        }
        "create-folder" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace create-folder <collection-id> <name> <parent-folder-id|root> [workspace-path]",
            )?;
            let name = args.next().ok_or("folder name is required")?;
            let parent = args.next().ok_or("parent folder ID or `root` is required")?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace create-folder <collection-id> <name> <parent-folder-id|root> [workspace-path] [--strict-write]".into());
            }
            check_name_write_secret_findings(&name, strict_write, "folder name")?;
            let root = workspace_root(remaining.into_iter().next())?;
            let collection = collection_in_workspace(&root, &collection_id)?;
            let id = create_collection_folder(
                &collection.path,
                (parent != "root").then_some(parent.as_str()),
                &name,
            )?;
            println!("Created folder {name} ({id}) in {}", collection.name);
            Ok(())
        }
        "rename-folder" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace rename-folder <collection-id> <folder-id> <new-name> [workspace-path]")?;
            let folder_id = args.next().ok_or("folder ID is required")?;
            let name = args.next().ok_or("new folder name is required")?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace rename-folder <collection-id> <folder-id> <new-name> [workspace-path] [--strict-write]".into());
            }
            check_name_write_secret_findings(&name, strict_write, "folder name")?;
            let root = workspace_root(remaining.into_iter().next())?;
            let collection = collection_in_workspace(&root, &collection_id)?;
            rename_collection_folder(&collection.path, &folder_id, &name)?;
            println!("Renamed folder to {name}");
            Ok(())
        }
        "move-folder" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace move-folder <collection-id> <folder-id> <destination-folder-id|root> [workspace-path]")?;
            let folder_id = args.next().ok_or("folder ID is required")?;
            let destination = args.next().ok_or("destination folder ID or `root` is required")?;
            let root = workspace_root(args.next())?;
            let collection = collection_in_workspace(&root, &collection_id)?;
            move_collection_folder(
                &collection.path,
                &folder_id,
                (destination != "root").then_some(destination.as_str()),
            )?;
            println!("Moved folder {folder_id} in {}", collection.name);
            Ok(())
        }
        "move-request-to-folder" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace move-request-to-folder <collection-id> <request-id> <folder-id|root> [workspace-path]")?;
            let request_id = args.next().ok_or("request ID is required")?;
            let destination = args.next().ok_or("destination folder ID or `root` is required")?;
            let root = workspace_root(args.next())?;
            let collection = collection_in_workspace(&root, &collection_id)?;
            move_collection_request_to_folder(
                &collection.path,
                &request_id,
                (destination != "root").then_some(destination.as_str()),
            )?;
            println!("Moved request {request_id} in {}", collection.name);
            Ok(())
        }
        "reorder-item" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace reorder-item <collection-id> <parent-folder-id|root> <item-id> <position> [workspace-path]")?;
            let parent = args.next().ok_or("parent folder ID or `root` is required")?;
            let item_id = args.next().ok_or("item ID is required")?;
            let position = args.next().ok_or("item position is required")?
                .parse::<usize>()?.checked_sub(1).ok_or("item position starts at 1")?;
            let root = workspace_root(args.next())?;
            let collection = collection_in_workspace(&root, &collection_id)?;
            reorder_collection_item(
                &collection.path,
                (parent != "root").then_some(parent.as_str()),
                &item_id,
                position,
            )?;
            println!("Updated item order in {}", collection.name);
            Ok(())
        }
        "delete-folder" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace delete-folder <collection-id> <folder-id> [workspace-path] [--yes]")?;
            let folder_id = args.next().ok_or("folder ID is required")?;
            let remaining = args.collect::<Vec<_>>();
            let confirmed = remaining.iter().any(|argument| argument == "--yes");
            let root = workspace_root(remaining.into_iter().find(|argument| argument != "--yes"))?;
            let workspace = open_workspace(&root)?;
            let collection = workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
            let preview = preview_collection_folder_deletion(&root, &collection.path, &folder_id)?;
            eprintln!("Deleting folder `{}` also deletes these requests and their child elements:", preview.folder_name());
            for folder in preview.nested_folders() {
                eprintln!("  folder: {folder}");
            }
            for request in preview.requests() {
                eprintln!("  request: {} ({})", request.request.name, request.request.id);
                for child in &request.children {
                    eprintln!("    {}: {}", child.kind.label(), child.path.display());
                }
            }
            for path in preview.shared_asset_files() {
                eprintln!("    request file shared inside this folder: {}", path.display());
            }
            eprintln!("Request files still used by requests outside the folder are kept.");
            if !confirmed {
                eprintln!("No files were deleted. Re-run with --yes to confirm.");
                return Err("folder deletion requires explicit confirmation (--yes)".into());
            }
            delete_collection_folder(&collection.path, &preview)?;
            println!(
                "Deleted {} folders, {} requests, and {} child items",
                preview.folder_count(),
                preview.request_count(),
                preview.child_count()
            );
            Ok(())
        }
        "rename-collection" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace rename-collection <collection-id> <new-name> [path]",
            )?;
            let name = args.next().ok_or(
                "usage: pocketfox-cli workspace rename-collection <collection-id> <new-name> [path]",
            )?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace rename-collection <collection-id> <new-name> [path] [--strict-write]".into());
            }
            check_name_write_secret_findings(&name, strict_write, "collection name")?;
            let root = remaining.into_iter().next().map(PathBuf::from)
                .or_else(default_workspace_path)
                .ok_or("home directory is unavailable")?;
            let collection = rename_collection(root, &collection_id, &name)?;
            println!("Renamed collection {} ({})", collection.name, collection.id);
            Ok(())
        }
        "rename-request" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace rename-request <collection-id> <request-id> <new-name> [path]",
            )?;
            let request_id = args.next().ok_or(
                "usage: pocketfox-cli workspace rename-request <collection-id> <request-id> <new-name> [path]",
            )?;
            let name = args.next().ok_or(
                "usage: pocketfox-cli workspace rename-request <collection-id> <request-id> <new-name> [path]",
            )?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace rename-request <collection-id> <request-id> <new-name> [path] [--strict-write]".into());
            }
            let root = workspace_root(remaining.into_iter().next())?;
            let workspace = open_workspace(&root)?;
            let collection = workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
            let mut request_to_rename = load_collection_request(&collection.path, &request_id)?;
            request_to_rename.name.clone_from(&name);
            let findings = scan_saved_request_secret_leaks(&request_to_rename, &[]);
            check_write_secret_findings(&findings, strict_write, "saved request")?;
            let request = rename_collection_request(&collection.path, &request_id, &name)?;
            println!("Renamed request {} ({})", request.name, request.id);
            Ok(())
        }
        "duplicate-request" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace duplicate-request <collection-id> <request-id> <new-name> [path]",
            )?;
            let request_id = args.next().ok_or(
                "usage: pocketfox-cli workspace duplicate-request <collection-id> <request-id> <new-name> [path]",
            )?;
            let name = args.next().ok_or(
                "usage: pocketfox-cli workspace duplicate-request <collection-id> <request-id> <new-name> [path]",
            )?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace duplicate-request <collection-id> <request-id> <new-name> [path] [--strict-write]".into());
            }
            let root = workspace_root(remaining.into_iter().next())?;
            let workspace = open_workspace(root)?;
            let collection = workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
            let mut request_to_duplicate = load_collection_request(&collection.path, &request_id)?;
            request_to_duplicate.name.clone_from(&name);
            let findings = scan_saved_request_secret_leaks(&request_to_duplicate, &[]);
            check_write_secret_findings(&findings, strict_write, "duplicated saved request")?;
            let request = duplicate_collection_request(&collection.path, &request_id, &name)?;
            println!("Duplicated request {} ({})", request.name, request.id);
            Ok(())
        }
        "duplicate-folder" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace duplicate-folder <collection-id> <folder-id> [path]",
            )?;
            let folder_id = args.next().ok_or(
                "usage: pocketfox-cli workspace duplicate-folder <collection-id> <folder-id> [path]",
            )?;
            let root = workspace_root(args.next())?;
            let workspace = open_workspace(&root)?;
            let collection = workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
            let duplicate_id = duplicate_collection_folder(&collection.path, &folder_id)?;
            println!("Duplicated folder ({duplicate_id})");
            Ok(())
        }
        "move-request" => {
            let source_collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace move-request <source-collection-id> <request-id> <destination-collection-id> [path]",
            )?;
            let request_id = args.next().ok_or(
                "usage: pocketfox-cli workspace move-request <source-collection-id> <request-id> <destination-collection-id> [path]",
            )?;
            let destination_collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace move-request <source-collection-id> <request-id> <destination-collection-id> [path]",
            )?;
            let root = workspace_root(args.next())?;
            let workspace = open_workspace(root)?;
            let source = workspace
                .collections
                .iter()
                .find(|collection| collection.id == source_collection_id)
                .ok_or_else(|| format!("source collection `{source_collection_id}` is not in this workspace"))?;
            let destination = workspace
                .collections
                .iter()
                .find(|collection| collection.id == destination_collection_id)
                .ok_or_else(|| format!("destination collection `{destination_collection_id}` is not in this workspace"))?;
            let request = move_collection_request(&source.path, &destination.path, &request_id)?;
            println!("Moved request {} ({})", request.name, request.id);
            Ok(())
        }
        "reorder-request" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace reorder-request <collection-id> <request-id> <position> [path]",
            )?;
            let request_id = args.next().ok_or(
                "usage: pocketfox-cli workspace reorder-request <collection-id> <request-id> <position> [path]",
            )?;
            let position = args
                .next()
                .ok_or("request position is required")?
                .parse::<usize>()?
                .checked_sub(1)
                .ok_or("request position starts at 1")?;
            let root = workspace_root(args.next())?;
            let workspace = open_workspace(root)?;
            let collection = workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
            reorder_collection_request(&collection.path, &request_id, position)?;
            println!("Updated request order in {}", collection.name);
            Ok(())
        }
        "delete-request" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace delete-request <collection-id> <request-id> [workspace-path] [--yes]",
            )?;
            let request_id = args.next().ok_or(
                "usage: pocketfox-cli workspace delete-request <collection-id> <request-id> [workspace-path] [--yes]",
            )?;
            let remaining = args.collect::<Vec<_>>();
            let confirmed = remaining.iter().any(|argument| argument == "--yes");
            let root = workspace_root(remaining.into_iter().find(|argument| argument != "--yes"))?;
            let workspace = open_workspace(&root)?;
            let collection = workspace
                .collections
                .iter()
                .find(|collection| collection.id == collection_id)
                .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
            let preview = preview_collection_request_deletion(&root, &collection.path, &request_id)?;
            eprintln!("Deleting request `{}` also deletes its child elements; files still used by another request are kept:", preview.request.name);
            for child in &preview.children {
                eprintln!("  {}: {}", child.kind.label(), child.path.display());
            }
            if !confirmed {
                eprintln!("No files were deleted. Re-run with --yes to confirm.");
                return Err("request deletion requires explicit confirmation (--yes)".into());
            }
            delete_collection_request(&collection.path, &preview)?;
            println!("Deleted request {} and {} child items", preview.request.name, preview.child_count());
            Ok(())
        }
        "history" => run_history(args),
        "history-retention" => run_history_retention(args),
        "list-examples" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace list-examples <collection-id> <request-id> [workspace-path]",
            )?;
            let request_id = args.next().ok_or("request ID is required")?;
            let root = workspace_root(args.next())?;
            let collection = collection_path(&root, &collection_id)?;
            for example in list_response_examples(&collection, &request_id)? {
                println!(
                    "{}{} · {:?}{}",
                    example.name,
                    if example.is_default { " [default]" } else { "" },
                    example.variant,
                    example.environment_id.as_deref().map(|id| format!(" · {id}")).unwrap_or_default()
                );
                println!("  id: {}", example.id);
            }
            Ok(())
        }
        "copy-example" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace copy-example <collection-id> <request-id> <example-id> <new-name> [workspace-path]",
            )?;
            let request_id = args.next().ok_or("request ID is required")?;
            let example_id = args.next().ok_or("example ID is required")?;
            let new_name = args.next().ok_or("new example name is required")?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace copy-example <collection-id> <request-id> <example-id> <new-name> [workspace-path] [--strict-write]".into());
            }
            let root = workspace_root(remaining.into_iter().next())?;
            let collection = collection_path(&root, &collection_id)?;
            let existing = load_response_example(&collection, &request_id, &example_id)?;
            let draft = pocketfox_core::ResponseExampleMetadataDraft {
                name: new_name.clone(),
                description: existing.description,
                tags: existing.tags,
                variant: existing.variant,
                environment_id: existing.environment_id,
            };
            let findings = scan_response_example_metadata_update_secret_leaks(
                &collection,
                &request_id,
                &example_id,
                &draft,
                &[],
            )?;
            check_write_secret_findings(&findings, strict_write, "copied response example")?;
            let example = copy_response_example(
                &collection,
                &request_id,
                &example_id,
                &new_name,
            )?;
            println!("Copied response example `{}` ({})", example.name, example.id);
            Ok(())
        }
        "edit-example" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace edit-example <collection-id> <request-id> <example-id> <name> <success|error> <environment-id|none> <description> [workspace-path] [--tag tag ... | --clear-tags] [--strict-write]",
            )?;
            let request_id = args.next().ok_or("request ID is required")?;
            let example_id = args.next().ok_or("example ID is required")?;
            let name = args.next().ok_or("new example name is required")?;
            let variant = match args.next().as_deref() {
                Some(value) if value.eq_ignore_ascii_case("success") => {
                    pocketfox_core::ResponseExampleVariant::Success
                }
                Some(value) if value.eq_ignore_ascii_case("error") => {
                    pocketfox_core::ResponseExampleVariant::Error
                }
                Some(_) => return Err("example variant must be `success` or `error`".into()),
                None => return Err("example variant is required".into()),
            };
            let environment_id = match args.next().as_deref() {
                Some(value) if value.eq_ignore_ascii_case("none") => None,
                Some(value) => Some(value.to_owned()),
                None => return Err("environment ID or `none` is required".into()),
            };
            let description = args.next().ok_or("example description is required")?;
            let remaining = args.collect::<Vec<_>>();
            let (workspace_path, options) = match remaining.first() {
                Some(first) if !first.starts_with("--") => (
                    Some(first.clone()),
                    remaining.into_iter().skip(1).collect::<Vec<_>>(),
                ),
                _ => (None, remaining),
            };
            let mut tags = Vec::new();
            let mut tags_provided = false;
            let mut clear_tags = false;
            let mut strict_write = false;
            let mut options = options.into_iter();
            while let Some(option) = options.next() {
                match option.as_str() {
                    "--tag" if !clear_tags => {
                        let tag = options.next().ok_or("--tag requires a value")?;
                        if tag.trim().is_empty() {
                            return Err("tag must not be empty".into());
                        }
                        tags_provided = true;
                        tags.push(tag);
                    }
                    "--clear-tags" if !tags_provided && !clear_tags => clear_tags = true,
                    "--strict-write" if !strict_write => strict_write = true,
                    _ => return Err(format!("unknown or conflicting example metadata option `{option}`").into()),
                }
            }
            let root = workspace_root(workspace_path)?;
            let collection = collection_path(&root, &collection_id)?;
            let existing = load_response_example(&collection, &request_id, &example_id)?;
            let draft = pocketfox_core::ResponseExampleMetadataDraft {
                name,
                description,
                tags: if tags_provided {
                    tags
                } else if clear_tags {
                    Vec::new()
                } else {
                    existing.tags
                },
                variant,
                environment_id,
            };
            let findings = scan_response_example_metadata_update_secret_leaks(
                &collection,
                &request_id,
                &example_id,
                &draft,
                &[],
            )?;
            if !findings.is_empty() {
                let locations = findings
                    .iter()
                    .map(|finding| {
                        format!(
                            "{} {} bytes {}–{}",
                            finding.rule_id, finding.path, finding.start, finding.end
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                if strict_write {
                    return Err(format!(
                        "strict write blocked by possible secret findings: {locations}"
                    )
                    .into());
                }
                eprintln!("warning: possible secret findings in response example: {locations}");
            }
            let example = update_response_example_metadata(&collection, &request_id, &example_id, &draft)?;
            println!("Updated response example details `{}`", example.name);
            Ok(())
        }
        "create-manual-example" => create_manual_response_example_from_args(args),
        "show-example" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace show-example <collection-id> <request-id> <example-id> [workspace-path]",
            )?;
            let request_id = args.next().ok_or("request ID is required")?;
            let example_id = args.next().ok_or("example ID is required")?;
            let root = workspace_root(args.next())?;
            let collection = collection_path(&root, &collection_id)?;
            let example = load_response_example(&collection, &request_id, &example_id)?;
            let body = read_response_example_body(&collection, &request_id, &example_id)?;
            eprintln!("{}", serde_json::to_string_pretty(&example)?);
            std::io::Write::write_all(&mut std::io::stdout(), &body)?;
            Ok(())
        }
        "default-example" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace default-example <collection-id> <request-id> <example-id> [workspace-path]",
            )?;
            let request_id = args.next().ok_or("request ID is required")?;
            let example_id = args.next().ok_or("example ID is required")?;
            let root = workspace_root(args.next())?;
            let collection = collection_path(&root, &collection_id)?;
            pocketfox_core::set_response_example_default(
                collection,
                &request_id,
                Some(&example_id),
            )?;
            println!("Set default response example {example_id}");
            Ok(())
        }
        "delete-example" => {
            let collection_id = args.next().ok_or(
                "usage: pocketfox-cli workspace delete-example <collection-id> <request-id> <example-id> [workspace-path] --yes",
            )?;
            let request_id = args.next().ok_or("request ID is required")?;
            let example_id = args.next().ok_or("example ID is required")?;
            let remaining = args.collect::<Vec<_>>();
            let confirmed = remaining.iter().any(|argument| argument == "--yes");
            let root = workspace_root(remaining.into_iter().find(|argument| argument != "--yes"))?;
            let collection = collection_path(&root, &collection_id)?;
            let example = load_response_example(&collection, &request_id, &example_id)?;
            if !confirmed {
                eprintln!(
                    "Deleting `{}` also removes its saved response body. Re-run with --yes to confirm.",
                    example.name
                );
                return Err("response example deletion requires explicit confirmation (--yes)".into());
            }
            pocketfox_core::delete_response_example(&collection, &request_id, &example_id)?;
            println!("Deleted response example `{}`", example.name);
            Ok(())
        }
        "link-collection" => {
            let collection_path = args.next().ok_or(
                "usage: pocketfox-cli workspace link-collection <collection-path> [workspace-path]",
            )?;
            let root = workspace_root(args.next())?;
            let collection = link_collection(root, collection_path)?;
            println!(
                "Linked collection {} ({}) at {}",
                collection.name,
                collection.id,
                collection.path.display()
            );
            Ok(())
        }
        "list-environments" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace list-environments <collection-id> [path]")?;
            let root = workspace_root(args.next())?;
            let collection = collection_path(&root, &collection_id)?;
            for environment in list_collection_environments(collection)? {
                println!("{} ({})", environment.name, environment.id);
            }
            Ok(())
        }
        "create-environment" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace create-environment <collection-id> <name> [path]")?;
            let name = args.next().ok_or("usage: pocketfox-cli workspace create-environment <collection-id> <name> [path]")?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace create-environment <collection-id> <name> [path] [--strict-write]".into());
            }
            check_name_write_secret_findings(&name, strict_write, "environment name")?;
            let root = workspace_root(remaining.into_iter().next())?;
            let collection = collection_path(&root, &collection_id)?;
            let environment = create_collection_environment(collection, &name)?;
            println!("Created environment {} ({})", environment.profile.name, environment.profile.id);
            Ok(())
        }
        "preview-postman" => {
            let path = args.next().ok_or("usage: pocketfox-cli workspace preview-postman <collection.json>")?;
            if args.next().is_some() {
                return Err("usage: pocketfox-cli workspace preview-postman <collection.json>".into());
            }
            let source = std::fs::read_to_string(&path)?;
            let preview = preview_postman_collection(&source)?;
            println!("{}", serde_json::to_string_pretty(&preview)?);
            Ok(())
        }
        "preview-curl" => {
            let path = args.next().ok_or("usage: pocketfox-cli workspace preview-curl <command-file|->")?;
            if args.next().is_some() {
                return Err("usage: pocketfox-cli workspace preview-curl <command-file|->".into());
            }
            let source = read_curl_source(&path)?;
            let preview = preview_curl_import(&source)?;
            println!("{}", serde_json::to_string_pretty(&preview)?);
            Ok(())
        }
        "import-curl" => {
            let usage = "usage: pocketfox-cli workspace import-curl <command-file|-> <collection-id> [workspace-path] [--accept-losses] [--strict-write]";
            let path = args.next().ok_or(usage)?;
            let collection_id = args.next().ok_or(usage)?;
            let mut remaining = args.collect::<Vec<_>>();
            let accept_losses = take_flag(&mut remaining, "--accept-losses")?;
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err(usage.into());
            }
            let root = remaining.first().map(PathBuf::from).or_else(default_workspace_path).ok_or("home directory is unavailable")?;
            let source = read_curl_source(&path)?;
            let preview = preview_curl_import(&source)?;
            let secret_findings = scan_curl_import_secret_leaks(&source, &[])?;
            check_write_secret_findings(&secret_findings, strict_write, "cURL import")?;
            if !preview.issues.is_empty() && !accept_losses {
                println!("{}", serde_json::to_string_pretty(&preview)?);
                return Err("cURL import has excluded or unsupported data; review preview and repeat with --accept-losses".into());
            }
            let collection = collection_path(&root, &collection_id)?;
            let result = pocketfox_core::import_curl_command(&root, &collection, &source)?;
            println!("Imported {} as {} into collection {}", result.request.name, result.request.id, collection_id);
            for issue in result.issues {
                eprintln!("- {}: {}", issue.path, issue.message);
            }
            Ok(())
        }
        "preview-postman-environment" => {
            let path = args.next().ok_or("usage: pocketfox-cli workspace preview-postman-environment <environment.json>")?;
            if args.next().is_some() {
                return Err("usage: pocketfox-cli workspace preview-postman-environment <environment.json>".into());
            }
            let source = std::fs::read_to_string(&path)?;
            let preview = preview_postman_environment(&source)?;
            println!("{}", serde_json::to_string_pretty(&preview)?);
            Ok(())
        }
        "import-postman" => {
            let path = args.next().ok_or("usage: pocketfox-cli workspace import-postman <collection.json> [workspace-path] [--accept-losses]")?;
            let mut remaining = args.collect::<Vec<_>>();
            let accept_losses = take_flag(&mut remaining, "--accept-losses")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace import-postman <collection.json> [workspace-path] [--accept-losses]".into());
            }
            let workspace_path = remaining.first().map(PathBuf::from).or_else(default_workspace_path).ok_or("home directory is unavailable")?;
            let source = std::fs::read_to_string(&path)?;
            let preview = preview_postman_collection(&source)?;
            if !preview.unsupported.is_empty() && !accept_losses {
                println!("{}", serde_json::to_string_pretty(&preview)?);
                return Err("import has unsupported data or possible secrets; review preview and repeat with --accept-losses".into());
            }
            let result = import_postman_collection(workspace_path, &source, accept_losses)?;
            println!("Imported {} requests, {} folders, and {} collection variables into {} ({})", result.imported_requests, result.imported_folders, result.imported_collection_variables, result.collection.name, result.collection.id);
            if !result.issues.is_empty() {
                eprintln!("Import report:");
                for issue in result.issues {
                    eprintln!("- {}: {}", issue.path, issue.message);
                }
            }
            Ok(())
        }
        "import-postman-environment" => {
            let path = args.next().ok_or("usage: pocketfox-cli workspace import-postman-environment <environment.json> <collection-id> [workspace-path] [--accept-losses]")?;
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace import-postman-environment <environment.json> <collection-id> [workspace-path] [--accept-losses]")?;
            let mut remaining = args.collect::<Vec<_>>();
            let accept_losses = take_flag(&mut remaining, "--accept-losses")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace import-postman-environment <environment.json> <collection-id> [workspace-path] [--accept-losses]".into());
            }
            let root = remaining.first().map(PathBuf::from).or_else(default_workspace_path).ok_or("home directory is unavailable")?;
            let source = std::fs::read_to_string(&path)?;
            let preview = preview_postman_environment(&source)?;
            if !preview.unsupported.is_empty() && !accept_losses {
                println!("{}", serde_json::to_string_pretty(&preview)?);
                return Err("environment import has excluded data; review preview and repeat with --accept-losses".into());
            }
            let collection = collection_path(&root, &collection_id)?;
            let result = pocketfox_core::import_postman_environment(&collection, &source)?;
            println!("Imported environment {} with {} variables into collection {}", result.environment.name, result.imported_variable_count, collection_id);
            for issue in result.issues {
                eprintln!("- {}: {}", issue.path, issue.message);
            }
            Ok(())
        }
        "delete-environment" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace delete-environment <collection-id> <environment-id> [path]")?;
            let environment_id = args.next().ok_or("usage: pocketfox-cli workspace delete-environment <collection-id> <environment-id> [path]")?;
            let root = workspace_root(args.next())?;
            let collection = collection_path(&root, &collection_id)?;
            let environment = load_collection_environment(&collection, &environment_id)?;
            delete_collection_environment(&collection, &environment_id, &environment.snapshot)?;
            println!("Deleted environment {}", environment.profile.name);
            Ok(())
        }
        "set-environment-variable" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace set-environment-variable <collection-id> <environment-id> <name> <value> [path]")?;
            let environment_id = args.next().ok_or("usage: pocketfox-cli workspace set-environment-variable <collection-id> <environment-id> <name> <value> [path]")?;
            let name = args.next().ok_or("usage: pocketfox-cli workspace set-environment-variable <collection-id> <environment-id> <name> <value> [path]")?;
            let value = args.next().ok_or("usage: pocketfox-cli workspace set-environment-variable <collection-id> <environment-id> <name> <value> [path]")?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace set-environment-variable <collection-id> <environment-id> <name> <value> [path] [--strict-write]".into());
            }
            let root = workspace_root(remaining.pop())?;
            let collection = collection_path(&root, &collection_id)?;
            let mut environment = load_collection_environment(&collection, &environment_id)?;
            if let Some(variable) = environment.profile.variables.iter_mut().find(|item| item.name == name) {
                variable.value = value;
                variable.enabled = true;
            } else {
                environment.profile.variables.push(pocketfox_core::NameValue::new(name.clone(), value));
            }
            let findings = pocketfox_core::scan_collection_environment_secret_leaks(
                &environment.profile,
                &[],
            );
            if !findings.is_empty() {
                let locations = findings.iter().map(|finding| format!("{} {} bytes {}–{}", finding.rule_id, finding.path, finding.start, finding.end)).collect::<Vec<_>>().join(", ");
                if strict_write {
                    return Err(format!("strict write blocked by possible secret findings: {locations}").into());
                }
                eprintln!("warning: possible secret findings in environment: {locations}");
            }
            save_collection_environment(&collection, &environment.profile, &environment.snapshot)?;
            println!("Saved variable `{}` in {}", name, environment.profile.name);
            Ok(())
        }
        "set-collection-variable" => {
            let collection_id = args.next().ok_or("usage: pocketfox-cli workspace set-collection-variable <collection-id> <name> <value> [path]")?;
            let name = args.next().ok_or("usage: pocketfox-cli workspace set-collection-variable <collection-id> <name> <value> [path]")?;
            let value = args.next().ok_or("usage: pocketfox-cli workspace set-collection-variable <collection-id> <name> <value> [path]")?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace set-collection-variable <collection-id> <name> <value> [path] [--strict-write]".into());
            }
            let root = workspace_root(remaining.pop())?;
            let collection = collection_path(&root, &collection_id)?;
            let mut saved = load_collection_variable_values(&collection)?;
            update_variable_value(&mut saved.variables, &name, &value)?;
            review_variable_write(&saved.variables, strict_write, "collection")?;
            save_collection_variable_values(&collection, &saved.variables, &saved.snapshot)?;
            println!("Saved variable `{name}` in collection {collection_id}");
            Ok(())
        }
        "set-workspace-variable" => {
            let name = args.next().ok_or("usage: pocketfox-cli workspace set-workspace-variable <name> <value> [path]")?;
            let value = args.next().ok_or("usage: pocketfox-cli workspace set-workspace-variable <name> <value> [path]")?;
            let mut remaining = args.collect::<Vec<_>>();
            let strict_write = take_flag(&mut remaining, "--strict-write")?;
            if remaining.len() > 1 {
                return Err("usage: pocketfox-cli workspace set-workspace-variable <name> <value> [path] [--strict-write]".into());
            }
            let root = workspace_root(remaining.pop())?;
            let mut saved = load_workspace_variable_values(&root)?;
            update_variable_value(&mut saved.variables, &name, &value)?;
            review_variable_write(&saved.variables, strict_write, "workspace")?;
            save_workspace_variable_values(&root, &saved.variables, &saved.snapshot)?;
            println!("Saved variable `{name}` in workspace");
            Ok(())
        }
        "set-request-metadata" => set_request_metadata(args),
        "set-collection-metadata" => set_collection_metadata(args),
        "search" => run_search(args),
        "edit-tags" => edit_tags(args),
        "preview-request" => run_preview_request(args),
        _ => Err("usage: pocketfox-cli workspace <list|list-assets|add-asset|restore-asset|validate|search|edit-tags|history|history-retention|preview-request|preview-postman|preview-curl|import-curl|preview-postman-environment|import-postman-environment|create-collection|create-folder|rename-folder|move-folder|move-request-to-folder|reorder-item|delete-folder [--yes]|link-collection|rename-collection|duplicate-request|duplicate-folder|move-request|reorder-request|delete-request|list-examples|copy-example|edit-example|create-manual-example|show-example|default-example|delete-example|list-environments|create-environment|delete-environment|set-environment-variable|set-collection-variable|set-workspace-variable|set-request-metadata|set-collection-metadata|run-request|run-collection> [args]".into()),
    }
}

fn update_variable_value(
    variables: &mut Vec<pocketfox_core::NameValue>,
    name: &str,
    value: &str,
) -> Result<(), String> {
    if name.trim().is_empty() || name.trim() != name {
        return Err("variable name must not be empty or have surrounding whitespace".into());
    }
    if let Some(variable) = variables.iter_mut().find(|variable| variable.name == name) {
        variable.value = value.to_owned();
        variable.enabled = true;
    } else {
        variables.push(pocketfox_core::NameValue::new(name, value));
    }
    Ok(())
}

fn review_variable_write(
    variables: &[pocketfox_core::NameValue],
    strict_write: bool,
    scope: &str,
) -> Result<(), String> {
    let findings = pocketfox_core::scan_secret_leaks(
        &serde_json::json!({ "variables": variables.iter().map(|variable| serde_json::json!({
            "name": variable.name,
            "value": variable.value,
            "description": variable.description,
            "enabled": variable.enabled,
        })).collect::<Vec<_>>() }),
        &[],
    );
    if findings.is_empty() {
        return Ok(());
    }
    let locations = findings
        .iter()
        .map(|finding| {
            format!(
                "{} {} bytes {}–{}",
                finding.rule_id, finding.path, finding.start, finding.end
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    if strict_write {
        return Err(format!(
            "strict write blocked by possible secret findings: {locations}"
        ));
    }
    eprintln!("warning: possible secret findings in {scope} variables: {locations}");
    Ok(())
}

fn workspace_assets_json(
    assets: &[pocketfox_core::WorkspaceAsset],
) -> Result<String, serde_json::Error> {
    let kind = |kind| match kind {
        pocketfox_core::WorkspaceAssetKind::RequestFile => "request_file",
        pocketfox_core::WorkspaceAssetKind::ResponseExampleBody => "response_example_body",
    };
    let status = |status| match status {
        pocketfox_core::WorkspaceAssetStatus::Available => "available",
        pocketfox_core::WorkspaceAssetStatus::Missing => "missing",
        pocketfox_core::WorkspaceAssetStatus::Unsafe => "unsafe",
        pocketfox_core::WorkspaceAssetStatus::IntegrityMismatch => "integrity_mismatch",
        pocketfox_core::WorkspaceAssetStatus::Unreadable => "unreadable",
    };
    let value = serde_json::json!({
        "schema_version": 1,
        "assets": assets.iter().map(|asset| serde_json::json!({
            "collection_id": asset.collection_id,
            "collection_name": asset.collection_name,
            "path": asset.path,
            "kind": kind(asset.kind),
            "status": status(asset.status),
            "size_bytes": asset.size_bytes,
            "sha256": asset.sha256,
            "usages": asset.usages.iter().map(|usage| serde_json::json!({
                "request_id": usage.request_id,
                "request_name": usage.request_name,
                "description": usage.description,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    serde_json::to_string_pretty(&value)
}

fn collection_in_workspace(
    root: &PathBuf,
    collection_id: &str,
) -> Result<pocketfox_core::CollectionSummary, Box<dyn std::error::Error>> {
    open_workspace(root)?
        .collections
        .into_iter()
        .find(|collection| collection.id == collection_id)
        .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace").into())
}

fn run_history(args: impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: pocketfox-cli workspace history [--collection id] [--request id] [--workspace path] [--clear --yes]";
    let mut collection_id = None;
    let mut request_id = None;
    let mut workspace_path = None;
    let mut clear = false;
    let mut confirmed = false;
    let mut args = args;
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--collection" => set_history_option(
                &mut collection_id,
                args.next().ok_or(usage)?,
                "--collection",
            )?,
            "--request" => {
                set_history_option(&mut request_id, args.next().ok_or(usage)?, "--request")?
            }
            "--workspace" => set_history_option(
                &mut workspace_path,
                PathBuf::from(args.next().ok_or(usage)?),
                "--workspace",
            )?,
            "--clear" if !clear => clear = true,
            "--yes" if !confirmed => confirmed = true,
            _ => {
                return Err(
                    format!("{usage}; unexpected or repeated argument `{argument}`").into(),
                );
            }
        }
    }
    if confirmed && !clear {
        return Err(format!("{usage}; --yes requires --clear").into());
    }
    let root = workspace_path
        .or_else(default_workspace_path)
        .ok_or("home directory is unavailable")?;
    open_workspace(&root)?;
    if clear {
        if !confirmed {
            let entries =
                list_execution_history(&root, collection_id.as_deref(), request_id.as_deref())?;
            println!("{} history entries would be removed.", entries.len());
            return Err(format!("history cleanup requires explicit confirmation: {usage}").into());
        }
        let removed =
            clear_execution_history(&root, collection_id.as_deref(), request_id.as_deref())?;
        println!("Removed {removed} history entries.");
        return Ok(());
    }
    let entries = list_execution_history(&root, collection_id.as_deref(), request_id.as_deref())?;
    print_execution_history(&entries);
    Ok(())
}

fn run_history_retention(
    args: impl Iterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: pocketfox-cli workspace history-retention [--enabled true|false] [--max-entries n] [--max-age-days n|none] [--max-bytes n|none] [--workspace path]";
    let mut workspace_path = None;
    let mut max_entries = None;
    let mut max_age_days = None;
    let mut max_bytes = None;
    let mut enabled = None;
    let mut seen_entries = false;
    let mut seen_age = false;
    let mut seen_bytes = false;
    let mut args = args;
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--enabled" if enabled.is_none() => {
                enabled = Some(match args.next().as_deref() {
                    Some("true") => true,
                    Some("false") => false,
                    _ => return Err(format!("{usage}; --enabled must be `true` or `false`").into()),
                });
            }
            "--workspace" => set_history_option(
                &mut workspace_path,
                PathBuf::from(args.next().ok_or(usage)?),
                "--workspace",
            )?,
            "--max-entries" if !seen_entries => {
                seen_entries = true;
                let value = args.next().ok_or(usage)?;
                let value = value
                    .parse::<usize>()
                    .map_err(|_| format!("{usage}; --max-entries must be a positive integer"))?;
                if value == 0 {
                    return Err(format!("{usage}; --max-entries must be greater than zero").into());
                }
                max_entries = Some(value);
            }
            "--max-age-days" if !seen_age => {
                seen_age = true;
                let value = parse_optional_positive_u64(
                    args.next().ok_or(usage)?,
                    "--max-age-days",
                    usage,
                )?;
                max_age_days = Some(value);
            }
            "--max-bytes" if !seen_bytes => {
                seen_bytes = true;
                let value =
                    parse_optional_positive_u64(args.next().ok_or(usage)?, "--max-bytes", usage)?;
                max_bytes = Some(value);
            }
            _ => {
                return Err(
                    format!("{usage}; unexpected or repeated argument `{argument}`").into(),
                );
            }
        }
    }
    let root = workspace_path
        .or_else(default_workspace_path)
        .ok_or("home directory is unavailable")?;
    open_workspace(&root)?;
    let mut retention = execution_history_retention(&root)?;
    if enabled.is_some() || max_entries.is_some() || max_age_days.is_some() || max_bytes.is_some() {
        if let Some(value) = enabled {
            retention.enabled = value;
        }
        if let Some(value) = max_entries {
            retention.max_entries_per_request = value;
        }
        if let Some(value) = max_age_days {
            retention.max_age_days = value;
        }
        if let Some(value) = max_bytes {
            retention.max_bytes = value;
        }
        let before = list_execution_history(&root, None, None)?.len();
        set_execution_history_retention(&root, &retention)?;
        let after = list_execution_history(&root, None, None)?.len();
        println!(
            "Updated history retention; removed {} entries.",
            before.saturating_sub(after)
        );
    }
    println!("{}", format_history_retention(&retention));
    Ok(())
}

fn parse_optional_positive_u64(
    value: String,
    option: &str,
    usage: &str,
) -> Result<Option<u64>, Box<dyn std::error::Error>> {
    if value.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let value = value
        .parse::<u64>()
        .map_err(|_| format!("{usage}; {option} must be a positive integer or `none`"))?;
    if value == 0 {
        return Err(format!("{usage}; {option} must be greater than zero or `none`").into());
    }
    Ok(Some(value))
}

fn format_history_retention(policy: &pocketfox_core::ExecutionHistoryRetention) -> String {
    format!(
        "History retention: enabled={}, max entries/request={}, max age days={}, max metadata bytes={}",
        policy.enabled,
        policy.max_entries_per_request,
        policy
            .max_age_days
            .map_or_else(|| "unlimited".into(), |value| value.to_string()),
        policy
            .max_bytes
            .map_or_else(|| "unlimited".into(), |value| value.to_string()),
    )
}

fn set_history_option<T>(slot: &mut Option<T>, value: T, name: &str) -> Result<(), String> {
    if slot.replace(value).is_some() {
        Err(format!("{name} may be provided only once"))
    } else {
        Ok(())
    }
}

fn print_execution_history(entries: &[pocketfox_core::ExecutionHistoryEntry]) {
    if entries.is_empty() {
        println!("No execution history.");
        return;
    }
    println!("Executed at | Collection / request | Result | Status | Duration | Response bytes");
    for entry in entries {
        let result = match entry.result {
            pocketfox_core::ExecutionHistoryResult::Response => "response",
            pocketfox_core::ExecutionHistoryResult::TransportError => "transport error",
            pocketfox_core::ExecutionHistoryResult::ValidationError => "validation error",
            pocketfox_core::ExecutionHistoryResult::ScriptError => "script error",
        };
        let status = entry
            .status_code
            .map_or_else(|| "—".into(), |code| code.to_string());
        let duration = entry
            .duration_ms
            .map_or_else(|| "—".into(), |ms| format!("{ms} ms"));
        println!(
            "{} | {} / {} | {} | {} | {} | {}",
            entry.executed_at,
            entry.collection_id,
            entry.request_id,
            result,
            status,
            duration,
            entry.size_bytes
        );
    }
}

fn run_preview_request(
    args: impl Iterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: pocketfox-cli workspace preview-request <collection-id> <request-id> [workspace-path] [--environment <id|name|path>] [--path-var name=value] [--env-var name=value] [--global-var name=value] [--json] [--curl]";
    let mut args = args.collect::<Vec<_>>();
    let json = take_flag(&mut args, "--json")?;
    let curl = take_flag(&mut args, "--curl")?;
    let collection_id = args.first().ok_or(usage)?.clone();
    let request_id = args.get(1).ok_or(usage)?.clone();
    let crate::SavedRequestOptions {
        workspace_path,
        environment_id,
        mut scopes,
        transport,
        path_parameters,
    } = crate::parse_saved_request_options(args.into_iter().skip(2))?;
    let root = workspace_path
        .or_else(default_workspace_path)
        .ok_or("home directory is unavailable")?;
    let workspace = open_workspace(root)?;
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
    crate::apply_persisted_variable_values(
        &mut scopes,
        load_workspace_variable_values(&workspace.root)?.variables,
        pocketfox_core::VariableScope::Workspace,
        "workspace",
    );
    crate::apply_persisted_variable_values(
        &mut scopes,
        load_collection_variable_values(&collection.path)?.variables,
        pocketfox_core::VariableScope::Collection,
        &format!("collection {}", collection.name),
    );
    if let Some(environment_id) = environment_id {
        let environment = crate::load_selected_environment(&collection.path, &environment_id)?;
        crate::apply_environment_profile(&mut scopes, &environment.profile);
    }
    let mut saved = load_collection_request(&collection.path, &request_id)?;
    crate::apply_saved_path_parameter_overrides(&mut saved, &path_parameters)?;
    let draft = saved.to_http_request_draft();
    let prepared = match saved.prepare_http_request_with_file_context(
        &scopes,
        &workspace.root,
        &collection.path,
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            let partial =
                PartialRequestPlan::from_draft(&draft, &saved.additional_sensitive_headers, false)
                    .with_file_checksums(&workspace.root, &collection.path);
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "schema_version": 1,
                        "prepared": false,
                        "error": error,
                        "partial_request": partial,
                    }))?
                );
            } else {
                println!("Partial request plan (not sent):\n{partial}");
            }
            return Err(crate::CliFailure::preparation(error).into());
        }
    };
    let mut prepared = prepared;
    transport.apply(&mut prepared.request);
    let preview = RequestPreview::from_prepared(&prepared).with_file_checksums();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&request_preview_json(&preview, curl))?
        );
    } else {
        print!("{preview}");
        if curl {
            let curl = preview.curl_command();
            println!("\ncURL:\n{}", curl.command);
            for warning in curl.warnings {
                println!("Warning: {warning}");
            }
        }
    }
    Ok(())
}

fn take_flag(args: &mut Vec<String>, flag: &str) -> Result<bool, String> {
    let indexes = args
        .iter()
        .enumerate()
        .filter_map(|(index, argument)| (argument == flag).then_some(index))
        .collect::<Vec<_>>();
    if indexes.len() > 1 {
        return Err(format!("{flag} may be provided only once"));
    }
    if let Some(index) = indexes.first() {
        args.remove(*index);
        Ok(true)
    } else {
        Ok(false)
    }
}

fn request_preview_json(preview: &RequestPreview, include_curl: bool) -> serde_json::Value {
    use pocketfox_core::{PreviewBody, PreviewContentLength};
    let content_length = match preview.content_length {
        PreviewContentLength::NotSent => serde_json::json!({"kind": "not_sent"}),
        PreviewContentLength::Known(bytes) => serde_json::json!({"kind": "known", "bytes": bytes}),
        PreviewContentLength::MultipartTransportManaged => {
            serde_json::json!({"kind": "multipart_transport_managed"})
        }
    };
    let body = match &preview.body {
        PreviewBody::Empty => serde_json::json!({"kind": "empty"}),
        PreviewBody::Redacted { size_bytes } => {
            serde_json::json!({"kind": "redacted", "size_bytes": size_bytes})
        }
        PreviewBody::Visible { text, .. } => {
            serde_json::json!({"kind": "redacted", "size_bytes": text.len()})
        }
        PreviewBody::File {
            path,
            size_bytes,
            content_type,
            sha256,
        } => {
            serde_json::json!({"kind": "file", "path": path, "size_bytes": size_bytes, "content_type": content_type, "sha256": sha256})
        }
        PreviewBody::Multipart { parts } => {
            serde_json::json!({"kind": "multipart", "parts": parts.iter().map(|part| serde_json::json!({"name": part.name, "description": part.description, "file_path": part.file_path, "file_name": part.file_name, "file_size_bytes": part.file_size_bytes, "sha256": part.sha256, "content_type": part.content_type})).collect::<Vec<_>>() })
        }
    };
    let mut result = serde_json::json!({
        "method": preview.method,
        "url": preview.url,
        "query": preview.query.iter().map(|item| serde_json::json!({"name": item.name, "value": "••••••", "redacted": true})).collect::<Vec<_>>(),
        "headers": preview.headers.iter().map(|item| serde_json::json!({"name": item.name, "value": if item.redacted { "••••••" } else { item.value.as_str() }, "redacted": item.redacted, "origin": item.origin.as_str(), "transport_generated": item.transport_generated})).collect::<Vec<_>>(),
        "body": body,
        "content_length": content_length,
        "warnings": preview.warnings,
    });
    if include_curl {
        let curl = preview.curl_command();
        result["curl"] = serde_json::json!({
            "command": curl.command,
            "warnings": curl.warnings,
        });
    }
    result
}

#[derive(Debug)]
struct WorkspaceSearchCommand {
    criteria: WorkspaceSearchCriteria,
    workspace_path: Option<PathBuf>,
    json: bool,
}

fn edit_tags(arguments: impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: pocketfox-cli workspace edit-tags [workspace-path] [--query text] [--collection id] [--type collection|folder|request|response-example] [--where-tag tag] [--add tag ...] [--remove tag ...] [--yes] [--strict-write]";
    let mut args = arguments.collect::<Vec<_>>();
    let workspace_path = if args.first().is_some_and(|value| !value.starts_with("--")) {
        Some(args.remove(0))
    } else {
        None
    };
    let mut query = None;
    let mut collection_id = None;
    let mut entity_type = None;
    let mut where_tag = None;
    let mut add_tags = Vec::new();
    let mut remove_tags = Vec::new();
    let mut apply = false;
    let mut strict_write = false;
    let mut args = args.into_iter();
    while let Some(option) = args.next() {
        match option.as_str() {
            "--query" if query.is_none() => query = Some(args.next().ok_or(usage)?),
            "--collection" if collection_id.is_none() => {
                collection_id = Some(args.next().ok_or(usage)?);
            }
            "--type" if entity_type.is_none() => {
                entity_type = Some(parse_search_entity_type(&args.next().ok_or(usage)?)?);
            }
            "--where-tag" if where_tag.is_none() => where_tag = Some(args.next().ok_or(usage)?),
            "--add" => add_tags.push(args.next().ok_or(usage)?),
            "--remove" => remove_tags.push(args.next().ok_or(usage)?),
            "--yes" if !apply => apply = true,
            "--yes" => return Err("--yes may be provided only once".into()),
            "--strict-write" if !strict_write => strict_write = true,
            "--strict-write" => return Err("--strict-write may be provided only once".into()),
            _ => return Err(format!("unknown or repeated edit-tags option `{option}`").into()),
        }
    }
    if query.is_none() && collection_id.is_none() && entity_type.is_none() && where_tag.is_none() {
        return Err("select entities with --query, --collection, --type, or --where-tag".into());
    }
    if add_tags.is_empty() && remove_tags.is_empty() {
        return Err("provide at least one --add or --remove tag".into());
    }
    let root = workspace_root(workspace_path)?;
    let search = search_workspace(
        &root,
        &WorkspaceSearchCriteria {
            text: query.unwrap_or_default(),
            collection_id,
            entity_type,
            tag: where_tag,
            ..Default::default()
        },
    )?;
    for warning in &search.warnings {
        eprintln!("warning: {warning}");
    }
    let targets = search
        .results
        .iter()
        .filter(|result| result.entity_type != WorkspaceSearchEntityType::Environment)
        .map(|result| WorkspaceTagEditTarget {
            entity_type: result.entity_type,
            collection_id: result.collection_id.clone().unwrap_or_default(),
            id: result.id.clone(),
            owner_request_id: result.owner_request_id.clone(),
        })
        .collect::<Vec<_>>();
    let preview = preview_workspace_tag_edit(&root, &targets, &add_tags, &remove_tags)?;
    if preview.changes.is_empty() {
        println!("No selected entities would change tags.");
        return Ok(());
    }
    println!("Tag edit preview: {} entity(s)", preview.changes.len());
    for item in &preview.changes {
        println!(
            "- {} [{}]: {:?} → {:?}",
            item.name, item.target.collection_id, item.previous_tags, item.updated_tags
        );
    }
    if !apply {
        println!("Preview only. Repeat with --yes to apply these changes.");
        return Ok(());
    }
    let candidate = serde_json::json!({
        "changes": preview.changes.iter().map(|change| {
            serde_json::json!({"tags": change.updated_tags})
        }).collect::<Vec<_>>()
    });
    let findings = pocketfox_core::scan_secret_leaks(&candidate, &[]);
    check_write_secret_findings(&findings, strict_write, "tag edit")?;
    let updated = apply_workspace_tag_edit(&root, &preview)?;
    println!("Updated tags on {} entity(s).", updated.len());
    Ok(())
}

fn run_search(args: impl Iterator<Item = String>) -> Result<(), Box<dyn std::error::Error>> {
    let command = parse_workspace_search_args(args)?;
    let root = command
        .workspace_path
        .or_else(default_workspace_path)
        .ok_or("home directory is unavailable")?;
    if command.criteria.include_body_and_scripts {
        eprintln!(
            "Warning: search results may expose secrets stored in request bodies or scripts."
        );
    }
    let response = search_workspace(root, &command.criteria)?;
    if command.json {
        println!("{}", workspace_search_json(&response));
    } else {
        print!("{}", workspace_search_text(&response));
    }
    Ok(())
}

fn parse_workspace_search_args(
    args: impl Iterator<Item = String>,
) -> Result<WorkspaceSearchCommand, Box<dyn std::error::Error>> {
    let usage = "usage: pocketfox-cli workspace search [text] [--workspace path] [--type collection|folder|request|environment|response-example] [--collection id] [--protocol protocol] [--method method] [--tag tag] [--include-body-and-scripts] [--json]";
    let mut query = None;
    let mut workspace_path = None;
    let mut collection_id = None;
    let mut entity_type = None;
    let mut protocol = None;
    let mut method = None;
    let mut tag = None;
    let mut include_body_and_scripts = false;
    let mut json = false;
    let mut args = args;
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--workspace" => set_once(
                &mut workspace_path,
                PathBuf::from(args.next().ok_or(usage)?),
                "--workspace",
            )?,
            "--collection" => set_once(
                &mut collection_id,
                args.next().ok_or(usage)?,
                "--collection",
            )?,
            "--type" => set_once(
                &mut entity_type,
                parse_search_entity_type(&args.next().ok_or(usage)?)?,
                "--type",
            )?,
            "--protocol" => set_once(&mut protocol, args.next().ok_or(usage)?, "--protocol")?,
            "--method" => set_once(&mut method, args.next().ok_or(usage)?, "--method")?,
            "--tag" => set_once(&mut tag, args.next().ok_or(usage)?, "--tag")?,
            "--include-body-and-scripts" if !include_body_and_scripts => {
                include_body_and_scripts = true;
            }
            "--include-body-and-scripts" => {
                return Err("--include-body-and-scripts may be provided only once".into());
            }
            "--json" if !json => json = true,
            "--json" => return Err("--json may be provided only once".into()),
            value if value.starts_with("--") => {
                return Err(format!("unknown search option `{value}`").into());
            }
            value => set_once(&mut query, value.to_owned(), "search text")?,
        }
    }
    Ok(WorkspaceSearchCommand {
        criteria: WorkspaceSearchCriteria {
            text: query.unwrap_or_default(),
            include_body_and_scripts,
            collection_id,
            entity_type,
            protocol,
            method,
            tag,
        },
        workspace_path,
        json,
    })
}

fn parse_search_entity_type(
    value: &str,
) -> Result<WorkspaceSearchEntityType, Box<dyn std::error::Error>> {
    match value.to_ascii_lowercase().as_str() {
        "collection" => Ok(WorkspaceSearchEntityType::Collection),
        "folder" => Ok(WorkspaceSearchEntityType::Folder),
        "request" => Ok(WorkspaceSearchEntityType::Request),
        "environment" => Ok(WorkspaceSearchEntityType::Environment),
        "response-example" => Ok(WorkspaceSearchEntityType::ResponseExample),
        _ => Err(format!(
            "unsupported search type `{value}`; expected collection, folder, request, environment, or response-example"
        )
        .into()),
    }
}

fn set_once<T>(
    slot: &mut Option<T>,
    value: T,
    name: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    if slot.replace(value).is_some() {
        return Err(format!("{name} may be provided only once").into());
    }
    Ok(())
}

fn workspace_search_text(response: &WorkspaceSearchResponse) -> String {
    let mut output = String::new();
    for result in &response.results {
        let entity_type = match result.entity_type {
            WorkspaceSearchEntityType::Collection => "Collection",
            WorkspaceSearchEntityType::Folder => "Folder",
            WorkspaceSearchEntityType::Request => "Request",
            WorkspaceSearchEntityType::Environment => "Environment",
            WorkspaceSearchEntityType::ResponseExample => "Response example",
        };
        let _ = writeln!(output, "{entity_type}: {} ({})", result.name, result.id);
        if let Some(collection_id) = &result.collection_id {
            let _ = writeln!(output, "  collection: {collection_id}");
        }
        if let Some(request_id) = &result.owner_request_id {
            let _ = writeln!(output, "  request: {request_id}");
        }
        let _ = writeln!(output, "  path: {}", result.path.display());
        for matched in &result.matches {
            let _ = writeln!(output, "  {}: {}", matched.field, matched.fragment);
        }
    }
    for warning in &response.warnings {
        let _ = writeln!(output, "Warning: {warning}");
    }
    if output.is_empty() {
        output.push_str("No matches.\n");
    }
    output
}

fn workspace_search_json(response: &WorkspaceSearchResponse) -> String {
    let mut output = String::from("{\"results\":[");
    for (index, result) in response.results.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        output.push_str("{\"entity_type\":");
        let entity_type = match result.entity_type {
            WorkspaceSearchEntityType::Collection => "collection",
            WorkspaceSearchEntityType::Folder => "folder",
            WorkspaceSearchEntityType::Request => "request",
            WorkspaceSearchEntityType::Environment => "environment",
            WorkspaceSearchEntityType::ResponseExample => "response_example",
        };
        push_json_string(&mut output, entity_type);
        output.push_str(",\"collection_id\":");
        if let Some(collection_id) = &result.collection_id {
            push_json_string(&mut output, collection_id);
        } else {
            output.push_str("null");
        }
        output.push_str(",\"id\":");
        push_json_string(&mut output, &result.id);
        output.push_str(",\"owner_request_id\":");
        if let Some(request_id) = &result.owner_request_id {
            push_json_string(&mut output, request_id);
        } else {
            output.push_str("null");
        }
        output.push_str(",\"name\":");
        push_json_string(&mut output, &result.name);
        output.push_str(",\"path\":");
        push_json_string(&mut output, &result.path.display().to_string());
        output.push_str(",\"matches\":[");
        for (match_index, matched) in result.matches.iter().enumerate() {
            if match_index > 0 {
                output.push(',');
            }
            output.push_str("{\"field\":");
            push_json_string(&mut output, &matched.field);
            output.push_str(",\"fragment\":");
            push_json_string(&mut output, &matched.fragment);
            output.push('}');
        }
        output.push_str("]}");
    }
    output.push_str("],\"warnings\":[");
    for (index, warning) in response.warnings.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        push_json_string(&mut output, warning);
    }
    output.push_str("]}");
    output
}

fn push_json_string(output: &mut String, value: &str) {
    output.push('"');
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character <= '\u{1f}' => {
                let _ = write!(output, "\\u{:04x}", character as u32);
            }
            character => output.push(character),
        }
    }
    output.push('"');
}

fn set_request_metadata(
    mut args: impl Iterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: pocketfox-cli workspace set-request-metadata <collection-id> <request-id> [workspace-path] [--description markdown] [--tag tag ... | --clear-tags] [--record-history true|false] [--strict-write]";
    let collection_id = args.next().ok_or(usage)?;
    let request_id = args.next().ok_or(usage)?;
    let remaining = args.collect::<Vec<_>>();
    let (workspace_path, options) = match remaining.first() {
        Some(first) if !first.starts_with("--") => (
            Some(first.clone()),
            remaining.into_iter().skip(1).collect::<Vec<_>>(),
        ),
        _ => (None, remaining),
    };
    let mut description = None;
    let mut tags = Vec::new();
    let mut tags_provided = false;
    let mut clear_tags = false;
    let mut record_history = None;
    let mut strict_write = false;
    let mut options = options.into_iter();
    while let Some(option) = options.next() {
        match option.as_str() {
            "--description" => {
                if description.is_some() {
                    return Err("--description may be provided only once".into());
                }
                description = Some(options.next().ok_or(usage)?);
            }
            "--tag" => {
                if clear_tags {
                    return Err("--tag cannot be combined with --clear-tags".into());
                }
                let tag = options.next().ok_or(usage)?;
                if tag.trim().is_empty() {
                    return Err("tag must not be empty".into());
                }
                tags_provided = true;
                tags.push(tag);
            }
            "--clear-tags" => {
                if tags_provided || clear_tags {
                    return Err("--clear-tags cannot be repeated or combined with --tag".into());
                }
                clear_tags = true;
            }
            "--record-history" if record_history.is_none() => {
                record_history = Some(match options.next().as_deref() {
                    Some("true") => true,
                    Some("false") => false,
                    _ => return Err("--record-history must be `true` or `false`".into()),
                });
            }
            "--strict-write" if !strict_write => strict_write = true,
            _ => return Err(format!("unknown request metadata option `{option}`").into()),
        }
    }
    if description.is_none() && !tags_provided && !clear_tags && record_history.is_none() {
        return Err(usage.into());
    }

    let root = workspace_root(workspace_path)?;
    let collection = collection_path(&root, &collection_id)?;
    let mut request = load_collection_request(&collection, &request_id)?;
    if let Some(description) = description {
        request.description = description;
    }
    if tags_provided {
        request.tags = tags;
    } else if clear_tags {
        request.tags.clear();
    }
    if let Some(record_history) = record_history {
        request.record_history = record_history;
    }
    let expected_snapshot = request.snapshot.clone();
    if strict_write {
        let findings = scan_saved_request_secret_leaks(&request, &[]);
        if !findings.is_empty() {
            let locations = findings
                .iter()
                .map(|finding| {
                    format!(
                        "{} {} bytes {}–{}",
                        finding.rule_id, finding.path, finding.start, finding.end
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(
                format!("strict write blocked by possible secret findings: {locations}").into(),
            );
        }
    }
    save_collection_request(&collection, &request, Some(&expected_snapshot))?;
    println!(
        "Updated request metadata for `{}` ({} tags, history recording {})",
        request.name,
        request.tags.len(),
        if request.record_history {
            "enabled"
        } else {
            "disabled"
        }
    );
    Ok(())
}

fn set_collection_metadata(
    mut args: impl Iterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: pocketfox-cli workspace set-collection-metadata <collection-id> [workspace-path] [--folder folder-id] [--description markdown] [--tag tag ... | --clear-tags] [--strict-write]";
    let collection_id = args.next().ok_or(usage)?;
    let remaining = args.collect::<Vec<_>>();
    let (workspace_path, options) = match remaining.first() {
        Some(first) if !first.starts_with("--") => (
            Some(first.clone()),
            remaining.into_iter().skip(1).collect::<Vec<_>>(),
        ),
        _ => (None, remaining),
    };
    let mut folder_id = None;
    let mut description = None;
    let mut tags = Vec::new();
    let mut tags_provided = false;
    let mut clear_tags = false;
    let mut strict_write = false;
    let mut options = options.into_iter();
    while let Some(option) = options.next() {
        match option.as_str() {
            "--folder" if folder_id.is_none() => {
                folder_id = Some(options.next().ok_or(usage)?);
            }
            "--description" if description.is_none() => {
                description = Some(options.next().ok_or(usage)?);
            }
            "--tag" if !clear_tags => {
                let tag = options.next().ok_or(usage)?;
                if tag.trim().is_empty() {
                    return Err("tag must not be empty".into());
                }
                tags_provided = true;
                tags.push(tag);
            }
            "--clear-tags" if !tags_provided && !clear_tags => clear_tags = true,
            "--strict-write" if !strict_write => strict_write = true,
            _ => return Err(format!("unknown or conflicting metadata option `{option}`").into()),
        }
    }
    if description.is_none() && !tags_provided && !clear_tags {
        return Err(usage.into());
    }
    let root = workspace_root(workspace_path)?;
    let collection = collection_path(&root, &collection_id)?;
    let current = load_collection_entity_metadata(&collection, folder_id.as_deref())?;
    let description = description.unwrap_or(current.description);
    let tags = if tags_provided {
        tags
    } else if clear_tags {
        Vec::new()
    } else {
        current.tags
    };
    let candidate = serde_json::json!({"description": description, "tags": tags});
    let findings = pocketfox_core::scan_secret_leaks(&candidate, &[]);
    check_write_secret_findings(&findings, strict_write, "collection metadata")?;
    save_collection_entity_metadata(&collection, folder_id.as_deref(), &description, &tags)?;
    println!(
        "Updated documentation metadata for {}",
        folder_id.as_deref().unwrap_or("collection")
    );
    Ok(())
}

fn check_write_secret_findings(
    findings: &[pocketfox_core::SecretLeakFinding],
    strict_write: bool,
    subject: &str,
) -> Result<(), String> {
    if findings.is_empty() {
        return Ok(());
    }
    let locations = findings
        .iter()
        .map(|finding| {
            format!(
                "{} {} bytes {}–{}",
                finding.rule_id, finding.path, finding.start, finding.end
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    if strict_write {
        return Err(format!(
            "strict write blocked by possible secret findings: {locations}"
        ));
    }
    eprintln!("warning: possible secret findings in {subject}: {locations}");
    Ok(())
}

fn check_name_write_secret_findings(
    name: &str,
    strict_write: bool,
    subject: &str,
) -> Result<(), String> {
    let candidate = serde_json::json!({"name": name});
    let findings = pocketfox_core::scan_secret_leaks(&candidate, &[]);
    check_write_secret_findings(&findings, strict_write, subject)
}

fn create_manual_response_example_from_args(
    arguments: impl Iterator<Item = String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let usage = "usage: pocketfox-cli workspace create-manual-example <collection-id> <request-id> <name> <status> <body-file> [workspace-path] --confirm-response-body-secrets [--strict-write] [--reason text] [--http-version value] [--response-header 'name: value'] [--example-description text] [--example-variant success|error] [--example-default] [--environment <id|name|path>] [--env-var name=value] [--global-var name=value]";
    let mut args = arguments.collect::<Vec<_>>();
    let strict_write = take_flag(&mut args, "--strict-write")?;
    let acknowledge_response_body_secrets =
        take_flag(&mut args, "--confirm-response-body-secrets")?;
    if !acknowledge_response_body_secrets {
        return Err(
            "manual response example creation requires --confirm-response-body-secrets".into(),
        );
    }
    let make_default = take_flag(&mut args, "--example-default")?;
    let reason = crate::take_option_value(&mut args, "--reason")?;
    let version =
        crate::take_option_value(&mut args, "--http-version")?.unwrap_or_else(|| "HTTP/1.1".into());
    let description =
        crate::take_option_value(&mut args, "--example-description")?.unwrap_or_default();
    let variant = match crate::take_option_value(&mut args, "--example-variant")?.as_deref() {
        Some("success") => pocketfox_core::ResponseExampleVariant::Success,
        Some("error") => pocketfox_core::ResponseExampleVariant::Error,
        Some(_) => return Err("--example-variant must be `success` or `error`".into()),
        None => pocketfox_core::ResponseExampleVariant::Success,
    };
    let response_headers = crate::take_repeated_option_values(&mut args, "--response-header")?
        .into_iter()
        .map(|header| {
            let (name, value) = header
                .split_once(':')
                .ok_or("--response-header requires `name: value`")?;
            if name.trim().is_empty() {
                return Err("--response-header name cannot be empty".to_owned());
            }
            Ok(pocketfox_core::HttpHeader::new(
                name.trim(),
                value.trim().as_bytes().to_vec(),
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if args.len() < 5 {
        return Err(usage.into());
    }
    let collection_id = args[0].clone();
    let request_id = args[1].clone();
    let name = args[2].clone();
    let status = args[3]
        .parse::<u16>()
        .map_err(|_| "response status must be an integer between 100 and 599")?;
    let body_path = PathBuf::from(&args[4]);
    let crate::SavedRequestOptions {
        workspace_path,
        environment_id: environment_selector,
        mut scopes,
        path_parameters,
        ..
    } = crate::parse_saved_request_options(args.into_iter().skip(5))?;
    let root = workspace_path
        .or_else(default_workspace_path)
        .ok_or("home directory is unavailable")?;
    let workspace = open_workspace(root)?;
    let collection = workspace
        .collections
        .iter()
        .find(|collection| collection.id == collection_id)
        .ok_or_else(|| format!("collection `{collection_id}` is not in this workspace"))?;
    crate::apply_persisted_variable_values(
        &mut scopes,
        load_workspace_variable_values(&workspace.root)?.variables,
        pocketfox_core::VariableScope::Workspace,
        "workspace",
    );
    crate::apply_persisted_variable_values(
        &mut scopes,
        load_collection_variable_values(&collection.path)?.variables,
        pocketfox_core::VariableScope::Collection,
        &format!("collection {}", collection.name),
    );
    let environment = environment_selector
        .as_deref()
        .map(|selector| crate::load_selected_environment(&collection.path, selector))
        .transpose()?;
    if let Some(environment) = &environment {
        crate::apply_environment_profile(&mut scopes, &environment.profile);
    }
    let mut saved = load_collection_request(&collection.path, &request_id)?;
    crate::apply_saved_path_parameter_overrides(&mut saved, &path_parameters)?;
    let prepared =
        saved.prepare_http_request_with_file_context(&scopes, &workspace.root, &collection.path)?;
    let body_size = std::fs::metadata(&body_path)
        .map_err(|error| format!("{}: {error}", body_path.display()))?
        .len();
    if let Some(warning) = pocketfox_core::response_example_size_warning(
        &workspace.root,
        &request_id,
        &saved.name,
        body_size,
    )? {
        eprintln!("warning: {warning}");
    }
    let body =
        std::fs::read(&body_path).map_err(|error| format!("{}: {error}", body_path.display()))?;
    let draft = pocketfox_core::ResponseExampleDraft {
        name,
        description,
        tags: Vec::new(),
        variant,
        environment_id: environment.map(|environment| environment.profile.id),
        make_default,
        acknowledge_response_body_secrets,
    };
    let response = pocketfox_core::ManualExampleResponseDraft {
        status,
        reason,
        version,
        headers: response_headers,
        body,
    };
    let findings = pocketfox_core::scan_manual_response_example_secret_leaks(
        &draft,
        &prepared.request,
        &response,
        &[],
    )?;
    check_write_secret_findings(&findings, strict_write, "manual response example")?;
    let example = pocketfox_core::create_manual_response_example(
        &collection.path,
        &request_id,
        &draft,
        &prepared.request,
        &response,
    )?;
    println!(
        "Created manual response example `{}` ({})",
        example.name, example.id
    );
    Ok(())
}

fn workspace_root(path: Option<String>) -> Result<PathBuf, Box<dyn std::error::Error>> {
    path.map(PathBuf::from)
        .or_else(default_workspace_path)
        .ok_or_else(|| "home directory is unavailable".into())
}

fn read_curl_source(path: &str) -> Result<String, Box<dyn std::error::Error>> {
    if path == "-" {
        let mut source = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut source)?;
        Ok(source)
    } else {
        Ok(std::fs::read_to_string(path)?)
    }
}

fn collection_path(
    root: &std::path::Path,
    id: &str,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let workspace = open_workspace(root)?;
    workspace
        .collections
        .iter()
        .find(|collection| collection.id == id)
        .map(|collection| collection.path.clone())
        .ok_or_else(|| format!("collection `{id}` is not in this workspace").into())
}

pub(super) fn workspace_listing(workspace: &WorkspaceSummary) -> String {
    let mut output = format!("{}\n{}\n", workspace.name, workspace.root.display());
    for collection in &workspace.collections {
        let availability = match collection.availability {
            pocketfox_core::CollectionAvailability::Available => "",
            pocketfox_core::CollectionAvailability::Missing => " · Missing",
            pocketfox_core::CollectionAvailability::Invalid => " · Invalid",
        };
        let _ = writeln!(
            output,
            "\n{}{} ({} requests)",
            collection.name,
            availability,
            collection.requests.len()
        );
        if let Some(error) = &collection.error {
            let _ = writeln!(output, "  {error}");
        }
        render_collection_items(&mut output, &collection.items, 2);
    }
    output
}

fn render_collection_items(output: &mut String, items: &[CollectionItemSummary], indent: usize) {
    for item in items {
        match item {
            CollectionItemSummary::Request(request) => {
                let method = request.method.as_deref().unwrap_or("");
                let _ = writeln!(output, "{}{method:<8}{}", " ".repeat(indent), request.name);
            }
            CollectionItemSummary::Folder(folder) => {
                let _ = writeln!(output, "{}{}/", " ".repeat(indent), folder.name);
                render_collection_items(output, &folder.items, indent + 2);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        parse_workspace_search_args, request_preview_json, run_workspace, take_flag,
        workspace_search_json, workspace_search_text,
    };
    use pocketfox_core::{
        HttpHeader, HttpMethod, HttpRequest, HttpRequestDraft, HttpResponse, NameValue,
        RequestBodyDraft, RequestPreview, ResponseExampleDraft, ResponseExampleVariant,
        SavedRequest, SavedRequestBody, WorkspaceSearchCriteria, WorkspaceSearchEntityType,
        WorkspaceSearchMatch, WorkspaceSearchResponse, WorkspaceSearchResult, create_collection,
        create_collection_environment, execution_history_retention, list_execution_history,
        load_collection_environment, load_collection_variable_values,
        load_workspace_variable_values, prepare_http_request, record_execution_history,
        save_collection_environment, save_collection_request, save_response_example,
    };
    use serde_json::Value;
    use std::{fs, path::PathBuf};

    #[test]
    fn strict_environment_variable_write_blocks_secret_pattern_before_persisting() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-environment-secret-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Environment Secret Scan").unwrap();
        let environment = create_collection_environment(&collection.path, "Local").unwrap();
        let original = environment.profile.clone();
        let secret = "mongodb://admin:long-password@db.example.test/app";
        let error = run_workspace(
            "set-environment-variable",
            [
                collection.id.clone(),
                environment.profile.id.clone(),
                "DATABASE_URL".into(),
                secret.into(),
                root.to_string_lossy().into_owned(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();

        assert!(error.contains("strict write blocked"));
        assert!(!error.contains("long-password"));
        let saved = load_collection_environment(&collection.path, &environment.profile.id).unwrap();
        assert_eq!(saved.profile, original);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn variable_commands_save_distinct_collection_and_workspace_scopes() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-variable-scopes-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Variable scopes").unwrap();

        run_workspace(
            "set-workspace-variable",
            [
                "api_root".into(),
                "https://workspace.example.test".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        run_workspace(
            "set-collection-variable",
            [
                collection.id.clone(),
                "api_root".into(),
                "https://collection.example.test".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();

        let workspace_values = load_workspace_variable_values(&root).unwrap();
        let collection_values = load_collection_variable_values(&collection.path).unwrap();
        assert_eq!(
            workspace_values.variables[0].value,
            "https://workspace.example.test"
        );
        assert_eq!(
            collection_values.variables[0].value,
            "https://collection.example.test"
        );

        let current = load_collection_variable_values(&collection.path).unwrap();
        let error = run_workspace(
            "set-collection-variable",
            [
                collection.id.clone(),
                "DATABASE_URL".into(),
                "mongodb://admin:long-password@db.example.test/app".into(),
                root.to_string_lossy().into_owned(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("strict write blocked"));
        assert!(!error.contains("long-password"));
        assert_eq!(
            load_collection_variable_values(&collection.path)
                .unwrap()
                .variables,
            current.variables
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn strict_metadata_writes_block_secret_patterns_without_persisting_values() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-metadata-secret-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Metadata Secret Scan").unwrap();
        let original_manifest = fs::read(collection.path.join("collection.json")).unwrap();
        let secret = "mongodb://admin:long-password@db.example.test/app";
        let description_error = run_workspace(
            "set-collection-metadata",
            [
                collection.id.clone(),
                root.to_string_lossy().into_owned(),
                "--description".into(),
                secret.into(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(description_error.contains("strict write blocked"));
        assert!(!description_error.contains("long-password"));
        assert_eq!(
            fs::read(collection.path.join("collection.json")).unwrap(),
            original_manifest
        );

        let tag_error = run_workspace(
            "edit-tags",
            [
                root.to_string_lossy().into_owned(),
                "--collection".into(),
                collection.id.clone(),
                "--add".into(),
                secret.into(),
                "--yes".into(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(tag_error.contains("strict write blocked"));
        assert!(!tag_error.contains("long-password"));
        assert_eq!(
            fs::read(collection.path.join("collection.json")).unwrap(),
            original_manifest
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn strict_entity_name_writes_block_before_workspace_mutation() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-name-secret-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let secret = "mongodb://admin:long-password@db.example.test/app";
        let create_error = run_workspace(
            "create-collection",
            [
                secret.into(),
                root.to_string_lossy().into_owned(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(create_error.contains("strict write blocked"));
        assert!(!create_error.contains("long-password"));
        assert!(!root.exists());

        let collection = create_collection(&root, "Safe names").unwrap();
        let folder_id =
            pocketfox_core::create_collection_folder(&collection.path, None, "Original").unwrap();
        let original_manifest = fs::read(collection.path.join("collection.json")).unwrap();
        let folder_error = run_workspace(
            "rename-folder",
            [
                collection.id.clone(),
                folder_id,
                secret.into(),
                root.to_string_lossy().into_owned(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(folder_error.contains("strict write blocked"));
        assert!(!folder_error.contains("long-password"));
        assert_eq!(
            fs::read(collection.path.join("collection.json")).unwrap(),
            original_manifest
        );
        let environment_error = run_workspace(
            "create-environment",
            [
                collection.id.clone(),
                secret.into(),
                root.to_string_lossy().into_owned(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(environment_error.contains("strict write blocked"));
        assert!(!environment_error.contains("long-password"));
        assert!(
            pocketfox_core::list_collection_environments(&collection.path)
                .unwrap()
                .is_empty()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn strict_copy_writes_scan_the_existing_request_and_example_content() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-copy-secret-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Copy Secret Scan").unwrap();
        let request = SavedRequest {
            id: "source-request".into(),
            name: "Source request".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "POST".into(),
            url: "https://example.test".into(),
            path_params: Vec::new(),
            query_params: Vec::new(),
            headers: Vec::new(),
            authorization: Default::default(),
            body: SavedRequestBody::Raw {
                text: "mongodb://admin:long-password@db.example.test/app".into(),
                content_type: "text/plain".into(),
            },
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        let request_bytes = fs::read(collection.path.join("requests/source-request.json")).unwrap();
        let duplicate_error = run_workspace(
            "duplicate-request",
            [
                collection.id.clone(),
                request.id.clone(),
                "Safe copy".into(),
                root.to_string_lossy().into_owned(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(duplicate_error.contains("strict write blocked"));
        assert!(!duplicate_error.contains("long-password"));
        assert_eq!(
            fs::read(collection.path.join("requests/source-request.json")).unwrap(),
            request_bytes
        );
        assert_eq!(
            pocketfox_core::open_workspace(&root).unwrap().collections[0]
                .requests
                .len(),
            1
        );

        let http_request = HttpRequest::new(HttpMethod::Get, "https://example.test");
        let response = HttpResponse {
            status: 200,
            reason: None,
            version: "HTTP/1.1".into(),
            headers: Vec::new(),
            request_headers: Vec::new(),
            body: b"mongodb://admin:long-password@db.example.test/app"
                .to_vec()
                .into(),
            elapsed: std::time::Duration::ZERO,
            timing: Default::default(),
            final_url: "https://example.test".into(),
            redirect_chain: vec!["https://example.test".into()],
            warnings: Vec::new(),
        };
        let example = save_response_example(
            &collection.path,
            &request.id,
            &ResponseExampleDraft {
                name: "Source example".into(),
                description: String::new(),
                tags: Vec::new(),
                variant: ResponseExampleVariant::Success,
                environment_id: None,
                make_default: false,
                acknowledge_response_body_secrets: true,
            },
            &http_request,
            &response,
        )
        .unwrap();
        let copy_error = run_workspace(
            "copy-example",
            [
                collection.id.clone(),
                request.id.clone(),
                example.id.clone(),
                "Safe example copy".into(),
                root.to_string_lossy().into_owned(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(copy_error.contains("strict write blocked"));
        assert!(!copy_error.contains("long-password"));
        assert_eq!(
            pocketfox_core::list_response_examples(&collection.path, &request.id)
                .unwrap()
                .len(),
            1
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn postman_import_requires_accepting_loss_report_before_workspace_changes() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-postman-import-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        create_collection(&root, "Existing").unwrap();
        let source_path = root.join("postman.json");
        fs::write(
            &source_path,
            r#"{"info":{"name":"Imported","schema":"https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},"item":[{"name":"List","request":{"method":"POST","url":"https://{{host}}/items","body":{"mode":"raw","raw":"mongodb://admin:long-password@db.example.test/app"},"auth":{"type":"bearer","bearer":[{"key":"token","value":"never-persist-me"}]}}}]}"#,
        )
        .unwrap();
        let source = source_path.to_string_lossy().into_owned();
        let workspace = root.to_string_lossy().into_owned();

        run_workspace("preview-postman", [source.clone()].into_iter()).unwrap();
        let preview =
            pocketfox_core::preview_postman_collection(&fs::read_to_string(&source_path).unwrap())
                .unwrap();
        let secret_issue = preview
            .unsupported
            .iter()
            .find(|issue| issue.message.contains("database-connection-password"))
            .unwrap();
        assert!(!secret_issue.message.contains("long-password"));
        assert_eq!(
            pocketfox_core::open_workspace(&root)
                .unwrap()
                .collections
                .len(),
            1
        );

        let refused = run_workspace(
            "import-postman",
            [source.clone(), workspace.clone()].into_iter(),
        )
        .unwrap_err();
        assert!(refused.to_string().contains("--accept-losses"));
        assert_eq!(
            pocketfox_core::open_workspace(&root)
                .unwrap()
                .collections
                .len(),
            1
        );

        run_workspace(
            "import-postman",
            [source, workspace, "--accept-losses".into()].into_iter(),
        )
        .unwrap();
        let collections = pocketfox_core::open_workspace(&root).unwrap().collections;
        assert_eq!(collections.len(), 2);
        let imported = collections
            .iter()
            .find(|collection| collection.name == "Imported")
            .unwrap();
        let request =
            pocketfox_core::load_collection_request(&imported.path, &imported.requests[0].id)
                .unwrap();
        assert_eq!(
            request.authorization,
            pocketfox_core::AuthorizationDraft::None
        );
        assert!(
            !fs::read_to_string(imported.path.join(format!("requests/{}.json", request.id)))
                .unwrap()
                .contains("never-persist-me")
        );
        assert!(
            matches!(request.body, pocketfox_core::SavedRequestBody::Raw { ref text, .. } if text.contains("long-password"))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn postman_environment_import_requires_review_and_targets_a_collection() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-postman-environment-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Existing").unwrap();
        let source_path = root.join("staging.postman_environment.json");
        fs::write(
            &source_path,
            r#"{"name":"Staging","values":[{"key":"baseUrl","value":"https://staging.example.test"},{"key":"token","value":"omit-me","type":"secret"},{"key":"database","value":"mongodb://admin:long-password@db.example.test/app"}],"_postman_variable_scope":"environment"}"#,
        )
        .unwrap();
        let source = source_path.to_string_lossy().into_owned();
        let workspace = root.to_string_lossy().into_owned();

        run_workspace("preview-postman-environment", [source.clone()].into_iter()).unwrap();
        let refused = run_workspace(
            "import-postman-environment",
            [source.clone(), collection.id.clone(), workspace.clone()].into_iter(),
        )
        .unwrap_err();
        assert!(refused.to_string().contains("--accept-losses"));
        assert!(!refused.to_string().contains("long-password"));
        assert!(
            pocketfox_core::list_collection_environments(&collection.path)
                .unwrap()
                .is_empty()
        );

        run_workspace(
            "import-postman-environment",
            [source, collection.id, workspace, "--accept-losses".into()].into_iter(),
        )
        .unwrap();
        let environments = pocketfox_core::list_collection_environments(&collection.path).unwrap();
        assert_eq!(environments.len(), 1);
        let imported =
            pocketfox_core::load_collection_environment(&collection.path, &environments[0].id)
                .unwrap();
        assert_eq!(imported.profile.name, "Staging");
        assert_eq!(imported.profile.variables.len(), 1);
        assert_eq!(imported.profile.variables[0].name, "baseUrl");
        let saved_environment = fs::read_to_string(
            collection
                .path
                .join(format!("environments/{}.json", imported.profile.id)),
        )
        .unwrap();
        assert!(!saved_environment.contains("long-password"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn curl_import_requires_review_before_creating_the_saved_request() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-curl-import-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "Existing").unwrap();
        let source_path = root.join("request.curl");
        fs::write(
            &source_path,
            "curl -H 'X-API-Key: omit-me' 'https://api.example.test/items?active=1'",
        )
        .unwrap();
        let source = source_path.to_string_lossy().into_owned();
        let workspace = root.to_string_lossy().into_owned();

        run_workspace("preview-curl", [source.clone()].into_iter()).unwrap();
        let refused = run_workspace(
            "import-curl",
            [source.clone(), collection.id.clone(), workspace.clone()].into_iter(),
        )
        .unwrap_err();
        assert!(refused.to_string().contains("--accept-losses"));
        assert!(collection.requests.is_empty());
        assert!(
            pocketfox_core::open_workspace(&root).unwrap().collections[0]
                .requests
                .is_empty()
        );

        run_workspace(
            "import-curl",
            [source, collection.id, workspace, "--accept-losses".into()].into_iter(),
        )
        .unwrap();
        let imported = pocketfox_core::open_workspace(&root)
            .unwrap()
            .collections
            .remove(0);
        assert_eq!(imported.requests.len(), 1);
        let request =
            pocketfox_core::load_collection_request(&imported.path, &imported.requests[0].id)
                .unwrap();
        assert_eq!(request.method, "GET");
        assert_eq!(request.query_params[0].name, "active");
        assert!(request.headers.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn strict_curl_import_blocks_secret_before_copying_files_or_saving_request() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-curl-secret-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "cURL Secret Scan").unwrap();
        let upload = root.join("upload.txt");
        fs::write(&upload, "upload body").unwrap();
        let source_path = root.join("request.curl");
        fs::write(
            &source_path,
            format!(
                "curl -F 'upload=@{}' -F 'value=mongodb://admin:long-password@db.example.test/app' https://example.test",
                upload.display()
            ),
        )
        .unwrap();
        let error = run_workspace(
            "import-curl",
            [
                source_path.to_string_lossy().into_owned(),
                collection.id.clone(),
                root.to_string_lossy().into_owned(),
                "--accept-losses".into(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();

        assert!(error.contains("strict write blocked"));
        assert!(!error.contains("long-password"));
        let saved = pocketfox_core::open_workspace(&root)
            .unwrap()
            .collections
            .remove(0);
        assert!(saved.requests.is_empty());
        assert!(!root.join("runtime/request-file-references.json").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workspace_migrate_previews_without_writing_then_applies_explicitly() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-migrate-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        create_collection(&root, "Legacy").unwrap();
        let manifest_path = root.join("workspace.json");
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest.as_object_mut().unwrap().remove("schema_version");
        fs::write(
            &manifest_path,
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        let before = fs::read(&manifest_path).unwrap();

        run_workspace("migrate", [root.to_string_lossy().into_owned()].into_iter()).unwrap();
        assert_eq!(fs::read(&manifest_path).unwrap(), before);

        run_workspace(
            "migrate",
            [root.to_string_lossy().into_owned(), "--apply".into()].into_iter(),
        )
        .unwrap();
        let migrated: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        assert_eq!(migrated["schema_version"], 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn workspace_list_does_not_create_a_missing_workspace() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-list-read-only-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));

        assert!(run_workspace("list", [root.to_string_lossy().into_owned()].into_iter()).is_err());
        assert!(!root.exists());
    }

    #[test]
    fn workspace_commands_manage_saved_response_examples() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-examples-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "CLI Examples").unwrap();
        let mut environment =
            create_collection_environment(&collection.path, "Manual Example Environment").unwrap();
        environment
            .profile
            .variables
            .push(NameValue::new("host", "environment.example.test"));
        environment.snapshot = save_collection_environment(
            &collection.path,
            &environment.profile,
            &environment.snapshot,
        )
        .unwrap();
        let request = SavedRequest {
            id: "saved-one".into(),
            name: "Example source".into(),
            description: String::new(),
            tags: Vec::new(),
            method: "GET".into(),
            url: "https://{{host}}/items".into(),
            query_params: Vec::new(),
            path_params: Vec::new(),
            headers: Vec::new(),
            body: SavedRequestBody::Empty,
            pre_request_script: String::new(),
            post_response_script: String::new(),
            timeout_ms: None,
            follow_redirects: None,
            max_redirects: None,
            verify_tls_certificates: None,
            strip_sensitive_headers_on_cross_origin: None,
            additional_sensitive_headers: Vec::new(),
            authorization: Default::default(),
            record_history: true,
            snapshot: String::new(),
        };
        save_collection_request(&collection.path, &request, None).unwrap();
        let response = HttpResponse {
            status: 200,
            reason: Some("OK".into()),
            version: "HTTP/1.1".into(),
            headers: vec![HttpHeader::new("Content-Type", b"text/plain".to_vec())],
            request_headers: Vec::new(),
            body: b"example body".to_vec().into(),
            elapsed: std::time::Duration::from_millis(3),
            timing: Default::default(),
            final_url: "https://example.test/items".into(),
            redirect_chain: Vec::new(),
            warnings: Vec::new(),
        };
        let example = save_response_example(
            &collection.path,
            &request.id,
            &ResponseExampleDraft {
                name: "Example".into(),
                description: String::new(),
                tags: Vec::new(),
                variant: ResponseExampleVariant::Success,
                environment_id: None,
                make_default: false,
                acknowledge_response_body_secrets: true,
            },
            &HttpRequest::new(HttpMethod::Get, "https://example.test/items"),
            &response,
        )
        .unwrap();

        run_workspace(
            "copy-example",
            [
                collection.id.clone(),
                request.id.clone(),
                example.id.clone(),
                "Example copy".into(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter(),
        )
        .unwrap();
        let examples =
            pocketfox_core::list_response_examples(&collection.path, "saved-one").unwrap();
        assert_eq!(examples.len(), 2);
        let copied = examples
            .iter()
            .find(|item| item.name == "Example copy")
            .unwrap();
        assert_ne!(copied.id, example.id);
        assert!(!copied.is_default);
        assert_eq!(
            pocketfox_core::read_response_example_body(&collection.path, "saved-one", &copied.id)
                .unwrap(),
            b"example body"
        );
        assert!(
            run_workspace(
                "copy-example",
                [
                    collection.id.clone(),
                    request.id.clone(),
                    example.id.clone(),
                    "Example copy".into(),
                    root.to_string_lossy().into_owned(),
                ]
                .into_iter(),
            )
            .is_err()
        );
        assert!(
            run_workspace(
                "copy-example",
                [
                    collection.id.clone(),
                    request.id.clone(),
                    example.id.clone()
                ]
                .into_iter(),
            )
            .is_err()
        );
        assert_eq!(
            pocketfox_core::list_response_examples(&collection.path, "saved-one")
                .unwrap()
                .len(),
            2
        );

        let root_arg = root.to_string_lossy().into_owned();
        run_workspace(
            "list-examples",
            [collection.id.clone(), request.id.clone(), root_arg.clone()].into_iter(),
        )
        .unwrap();
        run_workspace(
            "default-example",
            [
                collection.id.clone(),
                request.id.clone(),
                example.id.clone(),
                root_arg.clone(),
            ]
            .into_iter(),
        )
        .unwrap();
        let strict_error = run_workspace(
            "edit-example",
            [
                collection.id.clone(),
                request.id.clone(),
                copied.id.clone(),
                "Must stay unchanged".into(),
                "error".into(),
                "test-env".into(),
                "mongodb://pocketfox:long-password@db.example.test/app".into(),
                root_arg.clone(),
                "--strict-write".into(),
            ]
            .into_iter(),
        )
        .unwrap_err()
        .to_string();
        assert!(strict_error.contains("strict write blocked"));
        assert!(strict_error.contains("$/description"));
        assert!(!strict_error.contains("long-password"));
        assert_eq!(
            pocketfox_core::load_response_example(&collection.path, "saved-one", &copied.id)
                .unwrap()
                .name,
            "Example copy"
        );
        run_workspace(
            "edit-example",
            [
                collection.id.clone(),
                request.id.clone(),
                copied.id.clone(),
                "Edited copy".into(),
                "error".into(),
                "test-env".into(),
                "Returned an expected error".into(),
                root_arg.clone(),
                "--tag".into(),
                " security ".into(),
                "--tag".into(),
                "Security".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        let edited =
            pocketfox_core::load_response_example(&collection.path, "saved-one", &copied.id)
                .unwrap();
        assert_eq!(edited.id, copied.id);
        assert_eq!(edited.name, "Edited copy");
        assert_eq!(edited.description, "Returned an expected error");
        assert_eq!(edited.tags, ["security"]);
        assert_eq!(edited.variant, ResponseExampleVariant::Error);
        assert_eq!(edited.environment_id.as_deref(), Some("test-env"));
        assert!(!edited.is_default);
        assert_eq!(
            pocketfox_core::read_response_example_body(&collection.path, "saved-one", &edited.id)
                .unwrap(),
            b"example body"
        );
        assert!(
            pocketfox_core::load_response_example(&collection.path, "saved-one", &example.id)
                .unwrap()
                .is_default
        );
        assert!(
            run_workspace(
                "edit-example",
                [
                    collection.id.clone(),
                    request.id.clone(),
                    copied.id.clone(),
                    "Should not save".into(),
                    "invalid".into(),
                    "none".into(),
                    "Invalid variant must not change metadata".into(),
                    root_arg.clone(),
                ]
                .into_iter(),
            )
            .is_err()
        );
        assert_eq!(
            pocketfox_core::load_response_example(&collection.path, "saved-one", &copied.id)
                .unwrap()
                .name,
            "Edited copy"
        );
        let manual_body_path = root.join("manual-response.json");
        std::fs::write(&manual_body_path, br#"{"error":"invalid input"}"#).unwrap();
        let manual_args = [
            collection.id.clone(),
            request.id.clone(),
            "Manual validation error".into(),
            "422".into(),
            manual_body_path.to_string_lossy().into_owned(),
            root_arg.clone(),
            "--reason".into(),
            "Unprocessable Entity".into(),
            "--http-version".into(),
            "HTTP/2".into(),
            "--response-header".into(),
            "Content-Type: application/json".into(),
            "--response-header".into(),
            "X-Trace: trace-123".into(),
            "--example-description".into(),
            "Manual validation failure response".into(),
            "--example-variant".into(),
            "error".into(),
            "--environment".into(),
            environment.profile.id.clone(),
            "--env-var".into(),
            "host=override.example.test".into(),
        ];
        std::fs::write(
            &manual_body_path,
            b"mongodb://admin:long-password@db.example.test/app",
        )
        .unwrap();
        let manual_error = run_workspace(
            "create-manual-example",
            manual_args.clone().into_iter().chain([
                "--confirm-response-body-secrets".into(),
                "--strict-write".into(),
            ]),
        )
        .unwrap_err()
        .to_string();
        assert!(manual_error.contains("strict write blocked"));
        assert!(!manual_error.contains("long-password"));
        assert!(
            pocketfox_core::list_response_examples(&collection.path, "saved-one")
                .unwrap()
                .iter()
                .all(|example| example.name != "Manual validation error")
        );
        std::fs::write(&manual_body_path, br#"{"error":"invalid input"}"#).unwrap();
        assert!(run_workspace("create-manual-example", manual_args.clone().into_iter()).is_err());
        run_workspace(
            "create-manual-example",
            manual_args
                .into_iter()
                .chain(["--confirm-response-body-secrets".into()]),
        )
        .unwrap();
        let manual = pocketfox_core::list_response_examples(&collection.path, "saved-one")
            .unwrap()
            .into_iter()
            .find(|item| item.name == "Manual validation error")
            .unwrap();
        assert_eq!(manual.request.method, "GET");
        assert_eq!(manual.request.url, "https://override.example.test/items");
        assert_eq!(
            manual.environment_id.as_deref(),
            Some(environment.profile.id.as_str())
        );
        assert_eq!(manual.variant, ResponseExampleVariant::Error);
        assert_eq!(manual.response.status, 422);
        assert_eq!(
            manual.response.reason.as_deref(),
            Some("Unprocessable Entity")
        );
        assert_eq!(manual.response.version, "HTTP/2");
        assert_eq!(manual.response.elapsed_ms, 0);
        assert!(manual.response.headers.iter().any(|header| {
            header.name.eq_ignore_ascii_case("x-trace") && header.value == "trace-123"
        }));
        assert_eq!(
            pocketfox_core::read_response_example_body(&collection.path, "saved-one", &manual.id)
                .unwrap(),
            br#"{"error":"invalid input"}"#
        );
        assert!(
            run_workspace(
                "delete-example",
                [
                    collection.id.clone(),
                    request.id.clone(),
                    example.id.clone(),
                    root_arg.clone(),
                ]
                .into_iter(),
            )
            .is_err()
        );
        run_workspace(
            "delete-example",
            [
                collection.id.clone(),
                request.id.clone(),
                copied.id.clone(),
                root_arg,
                "--yes".into(),
            ]
            .into_iter(),
        )
        .unwrap();
        assert_eq!(
            pocketfox_core::list_response_examples(&collection.path, "saved-one")
                .unwrap()
                .len(),
            2
        );
        pocketfox_core::delete_response_example(&collection.path, "saved-one", &example.id)
            .unwrap();
        pocketfox_core::delete_response_example(&collection.path, "saved-one", &manual.id).unwrap();
        assert!(
            pocketfox_core::list_response_examples(&collection.path, "saved-one")
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parses_search_text_workspace_filters_and_json_output() {
        let command = parse_workspace_search_args(
            [
                "health",
                "--workspace",
                "/tmp/workspace",
                "--collection",
                "demo",
                "--protocol",
                "rest",
                "--method",
                "GET",
                "--tag",
                "smoke",
                "--include-body-and-scripts",
                "--json",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap();

        assert_eq!(command.criteria.text, "health");
        assert_eq!(command.criteria.collection_id.as_deref(), Some("demo"));
        assert_eq!(command.criteria.entity_type, None);
        assert_eq!(command.criteria.protocol.as_deref(), Some("rest"));
        assert_eq!(command.criteria.method.as_deref(), Some("GET"));
        assert_eq!(command.criteria.tag.as_deref(), Some("smoke"));
        assert!(command.criteria.include_body_and_scripts);
        assert_eq!(
            command.workspace_path,
            Some(PathBuf::from("/tmp/workspace"))
        );
        assert!(command.json);
    }

    #[test]
    fn permits_filter_only_search_and_rejects_duplicate_or_unknown_options() {
        let command =
            parse_workspace_search_args(["--collection", "demo"].map(str::to_owned).into_iter())
                .unwrap();
        assert_eq!(
            command.criteria,
            WorkspaceSearchCriteria {
                collection_id: Some("demo".into()),
                ..Default::default()
            }
        );

        let typed = parse_workspace_search_args(
            ["--type", "response-example"]
                .map(str::to_owned)
                .into_iter(),
        )
        .unwrap();
        assert_eq!(
            typed.criteria.entity_type,
            Some(WorkspaceSearchEntityType::ResponseExample)
        );

        let duplicate = parse_workspace_search_args(
            ["--tag", "one", "--tag", "two"]
                .map(str::to_owned)
                .into_iter(),
        )
        .unwrap_err();
        assert!(
            duplicate
                .to_string()
                .contains("--tag may be provided only once")
        );

        let duplicate_type = parse_workspace_search_args(
            ["--type", "request", "--type", "folder"]
                .map(str::to_owned)
                .into_iter(),
        )
        .unwrap_err();
        assert!(
            duplicate_type
                .to_string()
                .contains("--type may be provided only once")
        );

        let invalid_type =
            parse_workspace_search_args(["--type", "script"].map(str::to_owned).into_iter())
                .unwrap_err();
        assert!(invalid_type.to_string().contains("unsupported search type"));

        let duplicate_sensitive = parse_workspace_search_args(
            ["--include-body-and-scripts", "--include-body-and-scripts"]
                .map(str::to_owned)
                .into_iter(),
        )
        .unwrap_err();
        assert!(
            duplicate_sensitive
                .to_string()
                .contains("--include-body-and-scripts may be provided only once")
        );

        let unknown =
            parse_workspace_search_args(["--unknown"].map(str::to_owned).into_iter()).unwrap_err();
        assert!(unknown.to_string().contains("unknown search option"));
    }

    #[test]
    fn text_and_json_output_include_typed_paths_matches_and_warnings() {
        let response = WorkspaceSearchResponse {
            results: vec![WorkspaceSearchResult {
                entity_type: WorkspaceSearchEntityType::ResponseExample,
                collection_id: Some("demo".into()),
                id: "example-123".into(),
                owner_request_id: Some("health".into()),
                name: "Needs second factor".into(),
                path: PathBuf::from("/tmp/example.json"),
                matches: vec![WorkspaceSearchMatch {
                    field: "tag".into(),
                    fragment: "smoke".into(),
                }],
            }],
            warnings: vec!["missing\nfile".into()],
        };

        let text = workspace_search_text(&response);
        assert!(text.contains("Response example: Needs second factor (example-123)"));
        assert!(text.contains("request: health"));
        assert!(text.contains("tag: smoke"));
        assert!(text.contains("Warning: missing\nfile"));

        assert_eq!(
            workspace_search_json(&response),
            r#"{"results":[{"entity_type":"response_example","collection_id":"demo","id":"example-123","owner_request_id":"health","name":"Needs second factor","path":"/tmp/example.json","matches":[{"field":"tag","fragment":"smoke"}]}],"warnings":["missing\nfile"]}"#
        );
    }

    #[test]
    fn request_preview_json_never_exposes_protected_values() {
        let prepared = prepare_http_request(HttpRequestDraft {
            method: "POST".into(),
            url: "https://example.test".into(),
            query_params: vec![NameValue::new("key", "secret-query")],
            path_params: Vec::new(),
            headers: vec![NameValue::new("Authorization", "secret-header")],
            authorization: pocketfox_core::AuthorizationDraft::None,
            body: RequestBodyDraft::Text("secret-body".into()),
        })
        .unwrap();
        let preview = RequestPreview::from_prepared(&prepared);
        let json = request_preview_json(&preview, true).to_string();
        assert!(!json.contains("secret-query"));
        assert!(!json.contains("secret-header"));
        assert!(!json.contains("secret-body"));
        assert!(json.contains("••••••"));
        assert!(json.contains("\"content_length\":{\"bytes\":11,\"kind\":\"known\"}"));
        assert!(json.contains(
            "\"name\":\"Accept\",\"origin\":\"transport\",\"redacted\":false,\"transport_generated\":true,\"value\":\"*/*\""
        ));
        let mut file_preview = preview;
        file_preview.body = pocketfox_core::PreviewBody::File {
            path: "/tmp/upload.bin".into(),
            size_bytes: 3,
            content_type: "application/octet-stream".into(),
            sha256: Some("abc123".into()),
        };
        let json = request_preview_json(&file_preview, false).to_string();
        assert!(json.contains("\"path\":\"/tmp/upload.bin\""));
        assert!(json.contains("\"size_bytes\":3"));
        assert!(json.contains("\"sha256\":\"abc123\""));
        assert!(!json.contains("secret-query"));
        assert!(!json.contains("secret-header"));
    }

    #[test]
    fn preview_flags_are_optional_but_cannot_repeat() {
        let mut args = vec!["--curl".to_owned(), "--json".to_owned()];
        assert!(take_flag(&mut args, "--curl").unwrap());
        assert_eq!(args, vec!["--json"]);
        assert!(!take_flag(&mut args, "--curl").unwrap());

        let mut repeated = vec!["--json".to_owned(), "--json".to_owned()];
        assert!(
            take_flag(&mut repeated, "--json")
                .unwrap_err()
                .contains("only once")
        );
    }

    #[test]
    fn history_command_lists_and_requires_confirmation_before_clearing() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-history-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let collection = create_collection(&root, "History").unwrap();
        pocketfox_core::set_execution_history_retention(
            &root,
            &pocketfox_core::ExecutionHistoryRetention {
                max_age_days: None,
                ..Default::default()
            },
        )
        .unwrap();
        record_execution_history(
            &root,
            &collection.id,
            "request-one",
            pocketfox_core::ExecutionHistorySummary {
                execution_id: "run-one".into(),
                executed_at: "2026-11-24T00:00:00.000Z".into(),
                environment_id: None,
                duration_ms: Some(7),
                result: pocketfox_core::ExecutionHistoryResult::Response,
                status_code: Some(200),
                size_bytes: 12,
            },
        )
        .unwrap();
        let args = || {
            [
                "--collection".to_owned(),
                collection.id.clone(),
                "--request".to_owned(),
                "request-one".to_owned(),
                "--workspace".to_owned(),
                root.to_string_lossy().into_owned(),
            ]
            .into_iter()
        };

        run_workspace("history", args()).unwrap();
        assert!(run_workspace("history", args().chain(["--clear".into()])).is_err());
        assert_eq!(list_execution_history(&root, None, None).unwrap().len(), 1);
        let corrupt = root
            .join("runtime/history")
            .join(&collection.id)
            .join("request-one/damaged.json");
        std::fs::write(corrupt, "not json").unwrap();
        run_workspace("history", args().chain(["--clear".into(), "--yes".into()])).unwrap();
        assert!(
            list_execution_history(&root, None, None)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn history_retention_command_reads_updates_and_preserves_unspecified_values() {
        let root = std::env::temp_dir().join(format!(
            "pocketfox-cli-history-retention-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        create_collection(&root, "History retention").unwrap();
        run_workspace(
            "history-retention",
            [
                "--workspace",
                root.to_str().unwrap(),
                "--max-entries",
                "12",
                "--max-age-days",
                "30",
                "--max-bytes",
                "4096",
            ]
            .map(str::to_owned)
            .into_iter(),
        )
        .unwrap();
        run_workspace(
            "history-retention",
            [
                "--workspace",
                root.to_str().unwrap(),
                "--max-age-days",
                "none",
            ]
            .map(str::to_owned)
            .into_iter(),
        )
        .unwrap();

        let policy = execution_history_retention(&root).unwrap();
        assert_eq!(policy.max_entries_per_request, 12);
        assert_eq!(policy.max_age_days, None);
        assert_eq!(policy.max_bytes, Some(4096));
        run_workspace(
            "history-retention",
            ["--workspace", root.to_str().unwrap(), "--enabled", "false"]
                .map(str::to_owned)
                .into_iter(),
        )
        .unwrap();
        assert!(!execution_history_retention(&root).unwrap().enabled);
        let zero = run_workspace(
            "history-retention",
            ["--workspace", root.to_str().unwrap(), "--max-entries", "0"]
                .map(str::to_owned)
                .into_iter(),
        )
        .unwrap_err();
        assert!(zero.to_string().contains("greater than zero"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
