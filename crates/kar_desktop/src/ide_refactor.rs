//! Validate language-server renames against editable project snapshots.

use std::{
    collections::BTreeMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context, Result, anyhow, ensure};
use lsp_types::{
    DocumentChangeOperation, DocumentChanges, OneOf, Position, TextEdit, WorkspaceEdit,
};
use serde_json::{Value, json};
use url::Url;

use crate::{
    engine::Engine,
    ide_language::LanguageClient,
    ide_navigation::local_path,
    studio_hub::{MAX_EDITABLE_SOURCE_BYTES, WorkspaceFilePreview},
    workbench::editor_text,
};

const MAX_FILES: usize = 128;
const MAX_SNAPSHOT_BYTES: usize = 16 * MAX_EDITABLE_SOURCE_BYTES;
const MAX_RENAME_EDITS: usize = 10_000;

#[derive(Debug)]
pub struct RenameRequest {
    pub(crate) workspace: PathBuf,
    pub(crate) client: LanguageClient,
    pub(crate) uri: Url,
    pub(crate) position: Position,
    pub(crate) name: String,
    pub(crate) open: BTreeMap<PathBuf, Arc<str>>,
}

#[derive(Debug)]
pub struct RenameFile {
    pub(crate) path: PathBuf,
    pub(crate) before: Arc<str>,
    pub(crate) after: String,
    pub(crate) snapshot: Option<WorkspaceFilePreview>,
    pub(crate) rows: Vec<RenameRow>,
}

#[derive(Debug)]
pub(crate) struct RenameRow {
    pub(crate) line: u32,
    pub(crate) from: String,
    pub(crate) to: String,
}

type Edits = BTreeMap<PathBuf, Vec<TextEdit>>;

pub(crate) async fn prepare_rename(
    engine: &Engine,
    mut request: RenameRequest,
) -> Result<Vec<RenameFile>> {
    let mut closed = BTreeMap::new();
    let mut snapshot_bytes = request.open.values().map(|text| text.len()).sum::<usize>();
    for _ in 0..3 {
        ensure!(
            snapshot_bytes <= MAX_SNAPSHOT_BYTES,
            "Too much source text for one rename"
        );
        let edits = request_rename(&request, &closed).await?;
        let missing: Vec<_> = edits
            .keys()
            .filter(|path| !request.open.contains_key(*path))
            .cloned()
            .collect();
        if missing.is_empty() {
            return edits
                .into_iter()
                .map(|(path, edits)| {
                    let before = request
                        .open
                        .remove(&path)
                        .context("Rename snapshot disappeared")?;
                    plan_file(path.clone(), before, closed.remove(&path), edits)
                })
                .collect();
        }
        ensure!(
            closed.len() + missing.len() <= MAX_FILES,
            "Too many source files for one rename"
        );
        for path in missing {
            let file = engine
                .read_file(&path)
                .await
                .with_context(|| format!("Could not read {}", path.display()))?;
            ensure!(
                file.editable && file.rel_path == path,
                "Cannot edit {}",
                path.display()
            );
            let text = editor_text(&file.content);
            snapshot_bytes += text.len();
            ensure!(
                snapshot_bytes <= MAX_SNAPSHOT_BYTES,
                "Too much source text for one rename"
            );
            closed.insert(path.clone(), file);
            request.open.insert(path, Arc::from(text));
        }
        // Repeat against those exact source snapshots before accepting their ranges.
    }
    Err(anyhow!(
        "The language server changed the rename targets. Preview again."
    ))
}

async fn request_rename(
    request: &RenameRequest,
    closed: &BTreeMap<PathBuf, WorkspaceFilePreview>,
) -> Result<Edits> {
    let mut documents = Vec::new();
    let mut temporary = Vec::new();
    for (path, text) in &request.open {
        let uri = Url::from_file_path(request.workspace.join(path))
            .map_err(|()| anyhow!("Invalid source path: {}", path.display()))?;
        if closed.contains_key(path) {
            temporary.push((uri, Arc::clone(text)));
        } else {
            documents.push((uri, Arc::clone(text)));
        }
    }
    let response = request
        .client
        .request_with_temporary_documents(
            documents,
            temporary,
            "textDocument/rename",
            json!({
                "textDocument": {"uri": request.uri.as_str()},
                "position": request.position,
                "newName": request.name,
            }),
        )
        .await?;
    read_edits(&request.workspace, response)
}

fn read_edits(workspace: &Path, response: Value) -> Result<Edits> {
    let edit = serde_json::from_value::<Option<WorkspaceEdit>>(response)?
        .context("No symbol rename is available at this position")?;
    let mut edits = Edits::new();
    let mut add_edits = |uri: lsp_types::Uri, changes: Vec<TextEdit>| -> Result<()> {
        let path = local_path(workspace, &Url::parse(uri.as_str())?)
            .context("Rename includes locations outside this project")?;
        ensure!(
            edits.insert(path, changes).is_none(),
            "The server repeated a file in the rename"
        );
        Ok(())
    };
    match (edit.changes, edit.document_changes) {
        (Some(changes), None) => {
            for (uri, changes) in changes {
                add_edits(uri, changes)?;
            }
        }
        (None, Some(changes)) => {
            let changes = match changes {
                DocumentChanges::Edits(changes) => changes,
                DocumentChanges::Operations(operations) => operations
                    .into_iter()
                    .map(|op| match op {
                        DocumentChangeOperation::Edit(edit) => Ok(edit),
                        _ => Err(anyhow!(
                            "This rename requires file operations. The preview supports text edits."
                        )),
                    })
                    .collect::<Result<_>>()?,
            };
            for change in changes {
                let edits = change
                    .edits
                    .into_iter()
                    .map(|edit| match edit {
                        OneOf::Left(edit) => edit,
                        OneOf::Right(edit) => edit.text_edit,
                    })
                    .collect();
                add_edits(change.text_document.uri, edits)?;
            }
        }
        (None, None) => {}
        _ => {
            return Err(anyhow!(
                "The server returned two forms of the same workspace edit"
            ));
        }
    }
    edits.retain(|_, changes| !changes.is_empty());
    ensure!(
        !edits.is_empty(),
        "No source changes were returned for this name"
    );
    ensure!(
        edits.len() <= MAX_FILES && edits.values().map(Vec::len).sum::<usize>() <= MAX_RENAME_EDITS,
        "This rename exceeds the preview limit"
    );
    Ok(edits)
}

fn plan_file(
    path: PathBuf,
    before: Arc<str>,
    snapshot: Option<WorkspaceFilePreview>,
    edits: Vec<TextEdit>,
) -> Result<RenameFile> {
    let (after, changes) = apply_text_edits(&path, &before, edits)?;
    let rows = changes
        .into_iter()
        .map(|(range, line, to)| RenameRow {
            line,
            from: preview_text(&before[range]),
            to: preview_text(&to),
        })
        .collect();
    Ok(RenameFile {
        path,
        before,
        after,
        snapshot,
        rows,
    })
}

type TextReplacement = (Range<usize>, u32, String);

fn apply_text_edits(
    path: &Path,
    before: &str,
    edits: Vec<TextEdit>,
) -> Result<(String, Vec<TextReplacement>)> {
    let offsets: Vec<_> = std::iter::once(0)
        .chain(before.match_indices('\n').map(|(index, _)| index + 1))
        .collect();
    let mut changes = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = byte_offset(before, &offsets, edit.range.start);
        let end = byte_offset(before, &offsets, edit.range.end);
        let range = match (start, end) {
            (Some(start), Some(end)) if start <= end => start..end,
            _ => return Err(anyhow!("Invalid text edit range in {}", path.display())),
        };
        changes.push((
            range,
            edit.range.start.line + 1,
            editor_text(&edit.new_text),
        ));
    }
    changes.sort_by_key(|(range, _, _)| (range.start, range.end));
    ensure!(
        changes
            .windows(2)
            .all(|pair| { pair[0].0.end <= pair[1].0.start && pair[0].0.start != pair[1].0.start }),
        "Overlapping text edits in {}",
        path.display()
    );
    let mut after = before.to_string();
    for (range, _, replacement) in changes.iter().rev() {
        after.replace_range(range.clone(), replacement);
    }
    ensure!(
        after.len() <= MAX_EDITABLE_SOURCE_BYTES && !after.contains('\0'),
        "The text edits would make {} unavailable in the editor",
        path.display()
    );
    Ok((after, changes))
}

pub(crate) async fn format_document(
    client: LanguageClient,
    path: &Path,
    uri: Url,
    text: Arc<str>,
) -> Result<String> {
    let params = json!({
        "textDocument": {"uri": uri.as_str()},
        "options": {"tabSize": 4, "insertSpaces": true},
    });
    let response = client
        .request(uri, text.clone(), "textDocument/formatting", params)
        .await?;
    let edits = serde_json::from_value::<Option<Vec<TextEdit>>>(response)?.unwrap_or_default();
    apply_text_edits(path, &text, edits).map(|(formatted, _)| formatted)
}

fn byte_offset(text: &str, starts: &[usize], position: Position) -> Option<usize> {
    let row = position.line as usize;
    let start = *starts.get(row)?;
    let end = starts.get(row + 1).copied().unwrap_or(text.len());
    let line = text[start..end]
        .trim_end_matches('\n')
        .trim_end_matches('\r');
    utf16_offset(line, position.character).map(|offset| start + offset)
}

fn utf16_offset(text: &str, mut units: u32) -> Option<usize> {
    for (index, ch) in text.char_indices() {
        if units == 0 {
            return Some(index);
        }
        units = units.checked_sub(ch.len_utf16() as u32)?;
    }
    (units == 0).then_some(text.len())
}

fn preview_text(text: &str) -> String {
    let one_line = text.replace(['\n', '\r'], " ");
    let end = one_line.char_indices().nth(100).map(|(i, _)| i);
    match end {
        Some(i) => format!("{}…", &one_line[..i]),
        None => one_line,
    }
}

pub(crate) fn verify_unopened(workspace: &Path, files: &[RenameFile]) -> Result<()> {
    let root = workspace.canonicalize()?;
    for file in files {
        if let Some(snapshot) = &file.snapshot {
            let path = root.join(&file.path).canonicalize()?;
            ensure!(
                path.starts_with(&root)
                    && crate::ide_search::read_text(&path).as_deref()
                        == Some(snapshot.content.as_str()),
                "{} changed on disk. Preview the rename again.",
                file.path.display()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ide_language::{Language, LanguageEvent, start},
        kar_bridge::KarBridgeEvent,
    };

    #[test]
    fn rename_plans_require_exact_utf16_ranges_and_nonoverlapping_edits() {
        let before = Arc::<str>::from("😀 answer\r\n");
        let edit = |start, end| TextEdit {
            range: lsp_types::Range::new(Position::new(0, start), Position::new(0, end)),
            new_text: "result".to_owned(),
        };
        let plan = |edits| plan_file("main.k".into(), before.clone(), None, edits);
        assert_eq!(plan(vec![edit(3, 9)]).unwrap().after, "😀 result\r\n");
        assert!(plan(vec![edit(1, 9)]).is_err());
        assert!(plan(vec![edit(3, 9), edit(6, 9)]).is_err());
    }

    #[tokio::test]
    #[ignore = "requires the Kense Labs K toolchain"]
    async fn live_k_rename_previews_a_closed_file_and_keeps_open_unsaved_content() -> Result<()> {
        use std::time::Duration;

        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let workspace = root.join("workspace");
        std::fs::create_dir(&workspace)?;
        let main = Arc::<str>::from("import helper;\nfn main() { let n = helper::answer(); }\n");
        let helper = "namespace helper;\nfn answer() -> i32 { 42 }\n";
        std::fs::write(workspace.join("main.k"), &*main)?;
        std::fs::write(workspace.join("helper.k"), helper)?;
        let store = kar::chat::ChatStore::open(root.join("chats"))?;
        let engine = Engine::open(store, &workspace)?;
        let (events, receive) = async_channel::unbounded();
        start(workspace.clone(), Language::K, events);
        let client = match tokio::time::timeout(Duration::from_secs(10), receive.recv()).await?? {
            KarBridgeEvent::Language(LanguageEvent::Ready { client, .. }) => client,
            other => return Err(anyhow!("Unexpected language event: {other:?}")),
        };
        assert!(client.rename);
        let request = |open| RenameRequest {
            workspace: workspace.clone(),
            client: client.clone(),
            uri: Url::from_file_path(workspace.join("main.k")).unwrap(),
            position: Position::new(1, 30),
            name: "resolved_answer".into(),
            open,
        };
        let open = BTreeMap::from([("main.k".into(), main.clone())]);
        let files = prepare_rename(&engine, request(open.clone())).await?;
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, Path::new("helper.k"));
        assert!(files[0].snapshot.is_some());
        assert!(files[0].after.contains("fn resolved_answer()"));
        assert!(files[1].after.contains("helper::resolved_answer()"));
        verify_unopened(&workspace, &files)?;
        assert_eq!(std::fs::read_to_string(workspace.join("helper.k"))?, helper);
        let changed = "// external edit\n".to_owned() + helper;
        std::fs::write(workspace.join("helper.k"), &changed)?;
        assert!(verify_unopened(&workspace, &files).is_err());
        let refreshed = prepare_rename(&engine, request(open.clone())).await?;
        assert_eq!(refreshed[0].rows[0].line, 3);
        let mut open = open;
        let unsaved = "// unsaved draft\n".to_owned() + &changed;
        open.insert("helper.k".into(), Arc::from(unsaved));
        let renamed = prepare_rename(&engine, request(open)).await?;
        assert!(renamed[0].snapshot.is_none());
        assert!(
            renamed[0]
                .after
                .starts_with("// unsaved draft\n// external edit\n")
        );
        assert_eq!(renamed[0].rows[0].line, 4);
        assert!(client.formatting);
        let source = Arc::<str>::from("import std;\nfn  main( )  {print( \"hi\" );}\n");
        let uri = Url::from_file_path(workspace.join("main.k")).unwrap();
        let formatted =
            format_document(client.clone(), Path::new("main.k"), uri.clone(), source).await?;
        assert_eq!(formatted, "import std;\nfn main() { print(\"hi\"); }\n");
        assert_eq!(
            format_document(
                client.clone(),
                Path::new("main.k"),
                uri,
                Arc::from(formatted.as_str())
            )
            .await?,
            formatted
        );
        assert_eq!(std::fs::read_to_string(workspace.join("main.k"))?, &*main);
        client.stop();
        Ok(())
    }
}
