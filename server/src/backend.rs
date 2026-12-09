use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::RwLock;
use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use crate::css_modules::scss_index::ScssIndex;
use crate::css_modules::tsx_scanner::{
    find_all_css_module_accesses, find_css_module_access_at, find_css_module_imports,
    resolve_css_module,
};
use crate::css_vars::var_index::VarIndex;
use crate::css_vars::var_parser::{is_inside_string, var_token_at};
use crate::jsx::hangul::{is_valid_ascii_jsx_tag_name, JSX_TAG_WORD_PATTERN};
use crate::jsx::tag_scanner::{find_hangul_tag_issues, find_linked_tag_ranges};
use crate::line_index::LineIndex;

const HANGUL_DIAG_SOURCE: &str = "hearty-jsx-tags";
const HANGUL_DIAG_CODE: &str = "hangul-jsx-tag";
const CSS_MODULE_DIAG_SOURCE: &str = "hearty-css-modules";

#[derive(Clone)]
struct OpenDoc {
    language_id: String,
    version: i32,
    text: String,
    line_index: LineIndex,
}

impl OpenDoc {
    fn new(language_id: String, version: i32, text: String) -> Self {
        let line_index = LineIndex::new(&text);
        Self {
            language_id,
            version,
            text,
            line_index,
        }
    }

    fn is_react(&self) -> bool {
        self.language_id == "typescriptreact" || self.language_id == "javascriptreact"
    }

    fn is_style(&self) -> bool {
        self.language_id == "scss" || self.language_id == "css"
    }
}

#[derive(Default)]
struct State {
    docs: HashMap<Url, OpenDoc>,
    scss_index: ScssIndex,
    var_index: VarIndex,
}

impl State {
    fn open_docs_by_path(&self) -> HashMap<PathBuf, (i32, String)> {
        let mut map = HashMap::new();
        for (uri, doc) in &self.docs {
            if let Ok(path) = uri.to_file_path() {
                map.insert(path, (doc.version, doc.text.clone()));
            }
        }
        map
    }

    fn open_text_for_path(&self, path: &Path) -> Option<(i32, String)> {
        for (uri, doc) in &self.docs {
            if uri.to_file_path().ok().as_deref() == Some(path) {
                return Some((doc.version, doc.text.clone()));
            }
        }
        None
    }
}

pub struct Backend {
    client: Client,
    state: Arc<RwLock<State>>,
}

impl Backend {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            state: Arc::new(RwLock::new(State::default())),
        }
    }

    async fn publish_diagnostics_for(&self, uri: &Url) {
        let diagnostics = {
            let mut state = self.state.write().await;
            let Some(doc) = state.docs.get(uri).cloned() else {
                return;
            };
            if !doc.is_react() {
                Vec::new()
            } else {
                let mut diags = Vec::new();

                // 1. Hangul JSX tag typo warnings
                for issue in find_hangul_tag_issues(&doc.text) {
                    let suggestion = issue
                        .stripped_suggestion
                        .as_deref()
                        .filter(|s| is_valid_ascii_jsx_tag_name(s))
                        .or_else(|| {
                            issue
                                .qwerty_suggestion
                                .as_deref()
                                .filter(|s| is_valid_ascii_jsx_tag_name(s))
                        });
                    let hint = suggestion
                        .map(|s| format!(" (did you mean \"<{s}>\"?)"))
                        .unwrap_or_default();
                    diags.push(Diagnostic {
                        range: doc
                            .line_index
                            .span_to_range(&doc.text, issue.span.start, issue.span.end),
                        severity: Some(DiagnosticSeverity::WARNING),
                        code: Some(NumberOrString::String(HANGUL_DIAG_CODE.to_string())),
                        source: Some(HANGUL_DIAG_SOURCE.to_string()),
                        message: format!(
                            "JSX tag \"<{}>\" contains Hangul characters{hint}",
                            issue.name
                        ),
                        ..Default::default()
                    });
                }

                // 2. CSS Modules missing class warnings
                if let Ok(source_path) = uri.to_file_path() {
                    let imports = find_css_module_imports(&doc.text);
                    if !imports.is_empty() {
                        let accesses = find_all_css_module_accesses(&doc.text, &imports);
                        let mut resolved: HashMap<String, Option<PathBuf>> = HashMap::new();
                        for access in accesses {
                            let target = resolved
                                .entry(access.local_name.clone())
                                .or_insert_with(|| {
                                    imports
                                        .get(&access.local_name)
                                        .and_then(|spec| resolve_css_module(&source_path, spec))
                                })
                                .clone();
                            let Some(target_path) = target else {
                                continue;
                            };
                            let open_text = state.open_text_for_path(&target_path);
                            let open_ref = open_text.as_ref().map(|(v, t)| (*v, t.as_str()));
                            if state.scss_index.has_class(&target_path, &access.class_name, open_ref) {
                                continue;
                            }
                            let file_name = target_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("module");
                            diags.push(Diagnostic {
                                range: doc.line_index.span_to_range(
                                    &doc.text,
                                    access.name_start,
                                    access.name_end,
                                ),
                                severity: Some(DiagnosticSeverity::WARNING),
                                source: Some(CSS_MODULE_DIAG_SOURCE.to_string()),
                                message: format!(
                                    "CSS Module class \".{}\" not found in {file_name}",
                                    access.class_name
                                ),
                                ..Default::default()
                            });
                        }
                    }
                }

                diags
            }
        };

        self.client
            .publish_diagnostics(uri.clone(), diagnostics, None)
            .await;
    }

    async fn refresh_open_react_diagnostics(&self) {
        let uris: Vec<Url> = {
            let state = self.state.read().await;
            state
                .docs
                .iter()
                .filter(|(_, d)| d.is_react())
                .map(|(u, _)| u.clone())
                .collect()
        };
        for uri in uris {
            self.publish_diagnostics_for(&uri).await;
        }
    }

    async fn resolve_definition(
        &self,
        uri: &Url,
        position: Position,
    ) -> Option<GotoDefinitionResponse> {
        let mut state = self.state.write().await;
        let doc = state.docs.get(uri)?.clone();
        let source_path = uri.to_file_path().ok()?;
        let offset = doc.line_index.position_to_offset(&doc.text, position);

        // 1. CSS Modules definition in React files
        if doc.is_react() {
            let imports = find_css_module_imports(&doc.text);
            if let Some(access) = find_css_module_access_at(&doc.text, &imports, offset) {
                if let Some(spec) = imports.get(&access.local_name) {
                    if let Some(target_path) = resolve_css_module(&source_path, spec) {
                        let open_text = state.open_text_for_path(&target_path);
                        let open_ref = open_text.as_ref().map(|(v, t)| (*v, t.as_str()));
                        if let Some(loc) =
                            state
                                .scss_index
                                .find_class(&target_path, &access.class_name, open_ref)
                        {
                            return Some(GotoDefinitionResponse::Scalar(loc));
                        }
                    }
                }
            }
        }

        // 2. CSS custom properties (`--var`) in style or React files
        if doc.is_style() || doc.is_react() {
            let line = doc.line_index.line_text(&doc.text, position.line as usize);
            let line_start = doc
                .line_index
                .position_to_offset(&doc.text, Position::new(position.line, 0));
            let byte_col = offset.saturating_sub(line_start);

            let (var_name, token_start, token_end) = var_token_at(line, byte_col)?;
            if doc.is_react() {
                let before = &line[..token_start];
                if !before.contains("var(") && !is_inside_string(before) {
                    return None;
                }
            } else {
                let after = line[token_end..].trim_start();
                if after.starts_with(':') {
                    return None;
                }
            }

            let open_docs = state.open_docs_by_path();
            let locations = state
                .var_index
                .find(&var_name, Some(&source_path), &open_docs);
            if !locations.is_empty() {
                return Some(if locations.len() == 1 {
                    GotoDefinitionResponse::Scalar(locations.into_iter().next().unwrap())
                } else {
                    GotoDefinitionResponse::Array(locations)
                });
            }

            if let Some(dir) = source_path.parent() {
                let setters = state.var_index.find_setters(&var_name, dir, &open_docs);
                if !setters.is_empty() {
                    return Some(if setters.len() == 1 {
                        GotoDefinitionResponse::Scalar(setters.into_iter().next().unwrap())
                    } else {
                        GotoDefinitionResponse::Array(setters)
                    });
                }
            }
        }

        None
    }
}

fn is_css_module_path(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name.ends_with(".module.scss") || name.ends_with(".module.sass") || name.ends_with(".module.css")
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        let mut roots = Vec::new();
        if let Some(folders) = params.workspace_folders {
            for folder in folders {
                if let Ok(path) = folder.uri.to_file_path() {
                    roots.push(path);
                }
            }
        } else if let Some(root_uri) = params.root_uri {
            if let Ok(path) = root_uri.to_file_path() {
                roots.push(path);
            }
        }

        {
            let mut state = self.state.write().await;
            state.var_index.set_roots(roots);
        }

        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                linked_editing_range_provider: Some(
                    LinkedEditingRangeServerCapabilities::Simple(true),
                ),
                definition_provider: Some(OneOf::Left(true)),
                implementation_provider: Some(ImplementationProviderCapability::Simple(true)),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(
                        [".", "\"", "'", "[", "-", "(", "`"]
                            .into_iter()
                            .map(String::from)
                            .collect(),
                    ),
                    ..Default::default()
                }),
                code_action_provider: Some(CodeActionProviderCapability::Options(
                    CodeActionOptions {
                        code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
                        ..Default::default()
                    },
                )),
                ..Default::default()
            },
            server_info: Some(ServerInfo {
                name: "hearty-vs-utility-server".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            }),
        })
    }

    async fn initialized(&self, _: InitializedParams) {}

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri;
        let doc = OpenDoc::new(
            params.text_document.language_id,
            params.text_document.version,
            params.text_document.text,
        );
        {
            let mut state = self.state.write().await;
            state.docs.insert(uri.clone(), doc);
        }
        self.publish_diagnostics_for(&uri).await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let Some(change) = params.content_changes.into_iter().last() else {
            return;
        };
        let is_react = {
            let mut state = self.state.write().await;
            let Some(existing) = state.docs.get(&uri) else {
                return;
            };
            let lang = existing.language_id.clone();
            let updated = OpenDoc::new(lang, params.text_document.version, change.text);
            let react = updated.is_react();
            state.docs.insert(uri.clone(), updated);
            react
        };
        if is_react {
            self.publish_diagnostics_for(&uri).await;
        }
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        let uri = params.text_document.uri;
        let (is_react, is_css_module) = {
            let mut state = self.state.write().await;
            let is_react = state.docs.get(&uri).map(|d| d.is_react()).unwrap_or(false);
            let is_style = state.docs.get(&uri).map(|d| d.is_style()).unwrap_or(false);
            let mut css_module = false;
            if let Ok(path) = uri.to_file_path() {
                if is_style {
                    state.var_index.invalidate_file(&path);
                }
                if is_css_module_path(&path) {
                    state.scss_index.invalidate(&path);
                    css_module = true;
                }
            }
            (is_react, css_module)
        };

        if is_react {
            self.publish_diagnostics_for(&uri).await;
        } else if is_css_module {
            self.refresh_open_react_diagnostics().await;
        }
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        {
            let mut state = self.state.write().await;
            state.docs.remove(&uri);
        }
        self.client.publish_diagnostics(uri, Vec::new(), None).await;
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        let mut refresh_react = false;
        {
            let mut state = self.state.write().await;
            for change in params.changes {
                if let Ok(path) = change.uri.to_file_path() {
                    if is_css_module_path(&path) {
                        state.scss_index.invalidate(&path);
                        refresh_react = true;
                    }
                    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                    if ext.eq_ignore_ascii_case("scss") || ext.eq_ignore_ascii_case("css") {
                        state.var_index.invalidate_file(&path);
                        state.var_index.invalidate_list();
                    }
                }
            }
        }
        if refresh_react {
            self.refresh_open_react_diagnostics().await;
        }
    }

    async fn linked_editing_range(
        &self,
        params: LinkedEditingRangeParams,
    ) -> Result<Option<LinkedEditingRanges>> {
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        let state = self.state.read().await;
        let Some(doc) = state.docs.get(&uri) else {
            return Ok(None);
        };
        if !doc.is_react() {
            return Ok(None);
        }

        let offset = doc.line_index.position_to_offset(&doc.text, position);
        let Some(m) = find_linked_tag_ranges(&doc.text, offset) else {
            return Ok(None);
        };

        Ok(Some(LinkedEditingRanges {
            ranges: vec![
                doc.line_index.span_to_range(&doc.text, m.open.start, m.open.end),
                doc.line_index
                    .span_to_range(&doc.text, m.close.start, m.close.end),
            ],
            word_pattern: Some(JSX_TAG_WORD_PATTERN.to_string()),
        }))
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        Ok(self.resolve_definition(&uri, pos).await)
    }

    async fn goto_implementation(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = params.text_document_position_params.text_document.uri;
        let pos = params.text_document_position_params.position;
        Ok(self.resolve_definition(&uri, pos).await)
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        let mut state = self.state.write().await;
        let Some(doc) = state.docs.get(&uri).cloned() else {
            return Ok(None);
        };
        if !doc.is_react() {
            return Ok(None);
        }
        let Ok(source_path) = uri.to_file_path() else {
            return Ok(None);
        };

        let offset = doc.line_index.position_to_offset(&doc.text, position);
        let imports = find_css_module_imports(&doc.text);
        let Some(access) = find_css_module_access_at(&doc.text, &imports, offset) else {
            return Ok(None);
        };
        let Some(spec) = imports.get(&access.local_name) else {
            return Ok(None);
        };
        let Some(target_path) = resolve_css_module(&source_path, spec) else {
            return Ok(None);
        };

        let open_text = state.open_text_for_path(&target_path);
        let open_ref = open_text.as_ref().map(|(v, t)| (*v, t.as_str()));
        let Some(entry) =
            state
                .scss_index
                .find_class_entry(&target_path, &access.class_name, open_ref)
        else {
            return Ok(None);
        };

        let file_name = target_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("module");

        let value = format!(
            "**`.{}`** — `{}:{}`\n\n```scss\n{}\n```",
            access.class_name,
            file_name,
            entry.range.start.line + 1,
            entry.selector_line
        );

        Ok(Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value,
            }),
            range: Some(doc.line_index.span_to_range(
                &doc.text,
                access.name_start,
                access.name_end,
            )),
        }))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;

        let mut state = self.state.write().await;
        let Some(doc) = state.docs.get(&uri).cloned() else {
            return Ok(None);
        };

        let line = doc.line_index.line_text(&doc.text, position.line as usize);
        let line_start = doc
            .line_index
            .position_to_offset(&doc.text, Position::new(position.line, 0));
        let offset = doc.line_index.position_to_offset(&doc.text, position);
        let byte_col = offset.saturating_sub(line_start).min(line.len());
        let before = &line[..byte_col];

        // 1. CSS Modules completion in React files (`styles.`, `styles["...`, `styles[`)
        if doc.is_react() {
            if let Some((local_name, mode)) = parse_css_module_completion_context(before) {
                if let Ok(source_path) = uri.to_file_path() {
                    let imports = find_css_module_imports(&doc.text);
                    if let Some(spec) = imports.get(local_name) {
                        if let Some(target_path) = resolve_css_module(&source_path, spec) {
                            let open_text = state.open_text_for_path(&target_path);
                            let open_ref = open_text.as_ref().map(|(v, t)| (*v, t.as_str()));
                            let names = state.scss_index.list_class_names(&target_path, open_ref);
                            let file_name = target_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("module")
                                .to_string();

                            let items: Vec<CompletionItem> = names
                                .into_iter()
                                .map(|name| {
                                    let (replace_range, new_text) = match mode {
                                        ModuleCompletionMode::Dot { prefix_utf16 }
                                        | ModuleCompletionMode::QuotedBracket { prefix_utf16 } => {
                                            let start = Position::new(
                                                position.line,
                                                position.character.saturating_sub(prefix_utf16),
                                            );
                                            (Range::new(start, position), name.clone())
                                        }
                                        ModuleCompletionMode::BareBracket => {
                                            (Range::new(position, position), format!("\"{name}\""))
                                        }
                                    };
                                    CompletionItem {
                                        label: name,
                                        kind: Some(CompletionItemKind::FIELD),
                                        detail: Some(file_name.clone()),
                                        text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                                            range: replace_range,
                                            new_text,
                                        })),
                                        ..Default::default()
                                    }
                                })
                                .collect();

                            if !items.is_empty() {
                                return Ok(Some(CompletionResponse::Array(items)));
                            }
                        }
                    }
                }
            }
        }

        // 2. CSS custom properties (`--var`) completion
        if doc.is_style() || doc.is_react() {
            if let Some(token_start_in_line) = find_css_var_completion_start(before, doc.is_style()) {
                let token_slice = &before[token_start_in_line..];
                let token_utf16: u32 = token_slice.chars().map(|c| c.len_utf16() as u32).sum();
                let replace_range = Range::new(
                    Position::new(position.line, position.character.saturating_sub(token_utf16)),
                    position,
                );

                let open_docs = state.open_docs_by_path();
                let defs = state.var_index.all_definitions(&open_docs);
                let items: Vec<CompletionItem> = defs
                    .into_iter()
                    .map(|def| {
                        let file_name = def
                            .location
                            .uri
                            .to_file_path()
                            .ok()
                            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                            .unwrap_or_else(|| "style".to_string());
                        let label = format!("--{}", def.name);
                        let detail = if def.value.is_empty() {
                            file_name
                        } else {
                            format!("{file_name} · {}", def.value)
                        };
                        CompletionItem {
                            label: label.clone(),
                            kind: Some(CompletionItemKind::VARIABLE),
                            detail: Some(detail),
                            documentation: Some(Documentation::MarkupContent(MarkupContent {
                                kind: MarkupKind::Markdown,
                                value: format!("```scss\n{}: {}\n```", label, def.value),
                            })),
                            text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                                range: replace_range,
                                new_text: label,
                            })),
                            ..Default::default()
                        }
                    })
                    .collect();

                if !items.is_empty() {
                    return Ok(Some(CompletionResponse::Array(items)));
                }
            }
        }

        Ok(None)
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let uri = params.text_document.uri;
        let relevant: Vec<Diagnostic> = params
            .context
            .diagnostics
            .into_iter()
            .filter(|d| {
                d.source.as_deref() == Some(HANGUL_DIAG_SOURCE)
                    && d.code.as_ref()
                        == Some(&NumberOrString::String(HANGUL_DIAG_CODE.to_string()))
            })
            .collect();

        if relevant.is_empty() {
            return Ok(None);
        }

        let state = self.state.read().await;
        let Some(doc) = state.docs.get(&uri) else {
            return Ok(None);
        };

        let issues = find_hangul_tag_issues(&doc.text);
        let mut actions = Vec::new();

        for diag in relevant {
            let start = doc.line_index.position_to_offset(&doc.text, diag.range.start);
            let end = doc.line_index.position_to_offset(&doc.text, diag.range.end);
            let Some(issue) = issues
                .iter()
                .find(|it| it.span.start == start && it.span.end == end)
            else {
                continue;
            };

            let has_valid_stripped = issue
                .stripped_suggestion
                .as_deref()
                .map(is_valid_ascii_jsx_tag_name)
                .unwrap_or(false);

            if has_valid_stripped {
                let replacement = issue.stripped_suggestion.as_ref().unwrap();
                actions.push(CodeActionOrCommand::CodeAction(build_tag_replace_action(
                    &uri,
                    doc,
                    issue.span,
                    issue.counterpart,
                    replacement,
                    format!("Remove Hangul → <{replacement}>"),
                    diag.clone(),
                    true,
                )));
            }

            if let Some(qwerty) = issue.qwerty_suggestion.as_deref() {
                if is_valid_ascii_jsx_tag_name(qwerty) {
                    actions.push(CodeActionOrCommand::CodeAction(build_tag_replace_action(
                        &uri,
                        doc,
                        issue.span,
                        issue.counterpart,
                        qwerty,
                        format!("Convert Korean IME → <{qwerty}>"),
                        diag.clone(),
                        !has_valid_stripped,
                    )));
                }
            }
        }

        if actions.is_empty() {
            Ok(None)
        } else {
            Ok(Some(actions))
        }
    }
}

fn build_tag_replace_action(
    uri: &Url,
    doc: &OpenDoc,
    span: crate::jsx::tag_scanner::ByteSpan,
    counterpart: Option<crate::jsx::tag_scanner::ByteSpan>,
    replacement: &str,
    title: String,
    diagnostic: Diagnostic,
    is_preferred: bool,
) -> CodeAction {
    let mut edits = vec![TextEdit {
        range: doc.line_index.span_to_range(&doc.text, span.start, span.end),
        new_text: replacement.to_string(),
    }];
    if let Some(cp) = counterpart {
        edits.push(TextEdit {
            range: doc.line_index.span_to_range(&doc.text, cp.start, cp.end),
            new_text: replacement.to_string(),
        });
    }

    let mut changes = HashMap::new();
    changes.insert(uri.clone(), edits);

    CodeAction {
        title,
        kind: Some(CodeActionKind::QUICKFIX),
        diagnostics: Some(vec![diagnostic]),
        edit: Some(WorkspaceEdit {
            changes: Some(changes),
            ..Default::default()
        }),
        is_preferred: Some(is_preferred),
        ..Default::default()
    }
}

enum ModuleCompletionMode {
    Dot { prefix_utf16: u32 },
    QuotedBracket { prefix_utf16: u32 },
    BareBracket,
}

fn parse_css_module_completion_context(before: &str) -> Option<(&str, ModuleCompletionMode)> {
    // Dot access: `styles.Ro`
    if let Some(dot_pos) = before.rfind('.') {
        let prefix = &before[dot_pos + 1..];
        if prefix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            if let Some(ident) = trailing_ident(&before[..dot_pos]) {
                return Some((
                    ident,
                    ModuleCompletionMode::Dot {
                        prefix_utf16: prefix.chars().map(|c| c.len_utf16() as u32).sum(),
                    },
                ));
            }
        }
    }

    // Bracket access: `styles["Ro`, `styles['Ro`, `styles[`
    if let Some(bracket_pos) = before.rfind('[') {
        if let Some(ident) = trailing_ident(&before[..bracket_pos]) {
            let after = before[bracket_pos + 1..].trim_start();
            if after.is_empty() {
                return Some((ident, ModuleCompletionMode::BareBracket));
            }
            if let Some(rest) = after.strip_prefix('"').or_else(|| after.strip_prefix('\'')) {
                if !rest.contains('"') && !rest.contains('\'') {
                    return Some((
                        ident,
                        ModuleCompletionMode::QuotedBracket {
                            prefix_utf16: rest.chars().map(|c| c.len_utf16() as u32).sum(),
                        },
                    ));
                }
            }
        }
    }

    None
}

fn trailing_ident(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut start = bytes.len();
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    if start == bytes.len() {
        return None;
    }
    let ident = &s[start..];
    if ident.as_bytes()[0].is_ascii_alphabetic() || ident.as_bytes()[0] == b'_' {
        Some(ident)
    } else {
        None
    }
}

fn find_css_var_completion_start(before: &str, is_style: bool) -> Option<usize> {
    let bytes = before.as_bytes();
    let mut start = bytes.len();
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_' || bytes[start - 1] == b'-') {
        start -= 1;
    }
    let token = &before[start..];
    if !token.starts_with("--") {
        return None;
    }
    if !is_style {
        let prefix = &before[..start];
        let ok = prefix.ends_with("var(")
            || prefix.ends_with('"')
            || prefix.ends_with('\'')
            || prefix.ends_with('`');
        if !ok {
            return None;
        }
    }
    Some(start)
}
