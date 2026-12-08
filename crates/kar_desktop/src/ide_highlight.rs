//! Multi-language syntax highlighting engine for Kwork IDE.
//!
//! Two-tier hybrid architecture so virtually every source file in any repository
//! renders with crisp Atom One Dark (or active IDE theme) colors:
//! - **Tier 1 (Tree-Sitter AST, 34 languages)**: Full incremental AST parsing,
//!   structural code folding, and embedded language injections via `gpui-kit`
//!   (`LanguageRegistry`), plus fixed/complete queries for C++, TSX, JSX, C#, and K.
//! - **Tier 2 (TextMate / `syntect` + `two-face`, 200+ languages)**: Automatic
//!   fallback for Swift, CMake, GraphQL, Protobuf, XML/XAML/csproj/plist/SVG,
//!   Dockerfile, Vue, SCSS/Less/Sass, PowerShell, Batch, INI/Conf/dotenv,
//!   Objective-C/Obj-C++, Dart, Perl, R, Haskell, Erlang, OCaml, F#, VB.NET,
//!   Groovy/Gradle, Clojure, Nix, Terraform/HCL, LaTeX, BibTeX, Vim, Fish, Nginx,
//!   Assembly, GLSL/HLSL/WGSL, Solidity, CSV, and every other syntax shipped in
//!   `two-face`'s curated Sublime syntax set.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    path::Path,
    rc::Rc,
    sync::{LazyLock, Once},
    time::Duration,
};

use gpui::{Context, HighlightStyle, SharedString, Task, Window};
use gpui_kit::component::{
    highlighter::{GrammarConfig, LanguageRegistry, SyntaxHighlighter},
    input::{
        EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
        InputHighlighterFactory, Rope,
    },
};
use syntect::{
    parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

/// Extra JSX highlight rules appended to JavaScript and TSX grammars so React
/// tags, attributes, and JSX brackets color cleanly in Atom One Dark.
const JSX_HIGHLIGHTS_QUERY: &str = r#"
(jsx_opening_element (identifier) @tag (#match? @tag "^[a-z][^.]*$"))
(jsx_closing_element (identifier) @tag (#match? @tag "^[a-z][^.]*$"))
(jsx_self_closing_element (identifier) @tag (#match? @tag "^[a-z][^.]*$"))
(jsx_opening_element (identifier) @type (#match? @type "^[A-Z]"))
(jsx_closing_element (identifier) @type (#match? @type "^[A-Z]"))
(jsx_self_closing_element (identifier) @type (#match? @type "^[A-Z]"))
(jsx_attribute (property_identifier) @attribute)
(jsx_opening_element (["<" ">"]) @punctuation.bracket)
(jsx_closing_element (["</" ">"]) @punctuation.bracket)
(jsx_self_closing_element (["<" "/>"]) @punctuation.bracket)
"#;

static REGISTER_EXTRA: Once = Once::new();

/// Lazily deserialized `two-face` + `bat` TextMate syntax collection (~200 languages).
static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

const SYNTECT_SYNC_MAX_BYTES: usize = 64 * 1024;
const SYNTECT_PARSE_DEBOUNCE: Duration = Duration::from_millis(120);

type SyntectHighlights = Vec<(Range<usize>, &'static str)>;

/// Register custom & enhanced Tree-Sitter grammars once so both IDE editors and
/// Markdown/Chat code blocks have complete syntax highlighting.
pub fn ensure_grammars_registered() {
    REGISTER_EXTRA.call_once(|| {
        let registry = LanguageRegistry::singleton();

        // 1. C# with full highlights query (gpui-component's built-in entry uses "").
        registry.register(
            "csharp",
            &GrammarConfig::new(
                "csharp",
                tree_sitter_c_sharp::LANGUAGE.into(),
                Vec::new(),
                tree_sitter_c_sharp::HIGHLIGHTS_QUERY,
                "",
                "",
            ),
        );

        // 2. K (Klang) with full highlights query.
        registry.register(
            "klang",
            &GrammarConfig::new(
                "klang",
                tree_sitter_klang::LANGUAGE.into(),
                Vec::new(),
                tree_sitter_klang::HIGHLIGHTS,
                "",
                "",
            ),
        );

        // 3. C++: tree-sitter-cpp's HIGHLIGHTS_QUERY only covers C++ deltas on top of C
        // (it omits strings, comments, #include, if/for/return, primitive types, numbers).
        // Combining C + C++ queries restores complete C++ highlighting.
        if let (Some(c_cfg), Some(cpp_cfg)) = (registry.language("c"), registry.language("cpp"))
            && let Some(cpp_lang) = cpp_cfg.language.clone()
        {
            let combined = format!("{}\n{}", c_cfg.highlights, cpp_cfg.highlights);
            if tree_sitter::Query::new(&cpp_lang, &combined).is_ok() {
                registry.register(
                    "cpp",
                    &GrammarConfig::new(
                        "cpp",
                        cpp_lang,
                        cpp_cfg.injection_languages.clone(),
                        &combined,
                        &cpp_cfg.injections,
                        &cpp_cfg.locals,
                    ),
                );
            }
        }

        // 4. TSX: gpui-component passes only the 35-line TS delta query to `tsx`,
        // leaving keywords, strings, comments, and JSX tags uncolored. Combine
        // full TypeScript + TSX + JSX queries.
        if let (Some(ts_cfg), Some(tsx_cfg)) =
            (registry.language("typescript"), registry.language("tsx"))
            && let Some(tsx_lang) = tsx_cfg.language.clone()
        {
            let combined = format!(
                "{}\n{}\n{}",
                ts_cfg.highlights, tsx_cfg.highlights, JSX_HIGHLIGHTS_QUERY
            );
            if tree_sitter::Query::new(&tsx_lang, &combined).is_ok() {
                registry.register(
                    "tsx",
                    &GrammarConfig::new(
                        "tsx",
                        tsx_lang,
                        ts_cfg.injection_languages.clone(),
                        &combined,
                        &ts_cfg.injections,
                        &tsx_cfg.locals,
                    ),
                );
            }
        }

        // 5. JavaScript / JSX: append JSX tag & attribute rules so `.jsx` and React
        // `.js` files highlight JSX elements cleanly.
        if let Some(js_cfg) = registry.language("javascript")
            && let Some(js_lang) = js_cfg.language.clone()
        {
            let combined = format!("{}\n{}", js_cfg.highlights, JSX_HIGHLIGHTS_QUERY);
            if tree_sitter::Query::new(&js_lang, &combined).is_ok() {
                registry.register(
                    "javascript",
                    &GrammarConfig::new(
                        "javascript",
                        js_lang,
                        js_cfg.injection_languages.clone(),
                        &combined,
                        &js_cfg.injections,
                        &js_cfg.locals,
                    ),
                );
            }
        }
    });
}

/// Detect human-readable language display name from a file path (supports both
/// special extensionless filenames like `Dockerfile`/`Makefile`/`CMakeLists.txt`
/// and 90+ file extensions).
pub(crate) fn detect_language(path: &Path) -> String {
    if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
        let lower_name = file_name.to_ascii_lowercase();
        match lower_name.as_str() {
            "cmakelists.txt" => return "CMake".to_owned(),
            "makefile" | "gnumakefile" | "bsdmakefile" => return "Makefile".to_owned(),
            "dockerfile" | "containerfile" => return "Dockerfile".to_owned(),
            "cargo.lock" | "poetry.lock" | "pipfile" => return "TOML".to_owned(),
            "gemfile" | "rakefile" | "podfile" | "fastfile" | "vagrantfile" | "brewfile" => {
                return "Ruby".to_owned();
            }
            "jenkinsfile" => return "Groovy".to_owned(),
            "build" | "build.bazel" | "workspace" | "workspace.bazel" => {
                return "Python".to_owned();
            }
            ".bashrc" | ".bash_profile" | ".bash_logout" | ".zshrc" | ".zprofile" | ".zshenv"
            | ".profile" | ".envrc" => return "Shell".to_owned(),
            ".env" => return "Dotenv".to_owned(),
            ".gitignore" | ".gitattributes" | ".dockerignore" | ".ignore" | ".npmignore" => {
                return "Gitignore".to_owned();
            }
            ".editorconfig" | ".gitconfig" | ".npmrc" => return "INI".to_owned(),
            ".eslintrc" | ".prettierrc" | ".babelrc" | ".swcrc" => return "JSON".to_owned(),
            ".clang-format" | ".clang-tidy" => return "YAML".to_owned(),
            ".vimrc" | "_vimrc" => return "Vim".to_owned(),
            "nginx.conf" => return "Nginx".to_owned(),
            "go.mod" | "go.sum" => return "Go".to_owned(),
            _ => {
                if lower_name.starts_with("dockerfile.") || lower_name.starts_with("containerfile.")
                {
                    return "Dockerfile".to_owned();
                }
                if lower_name.starts_with(".env.") {
                    return "Dotenv".to_owned();
                }
            }
        }
    }

    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "rs" => "Rust",
        "k" => "K",
        "cs" | "csx" | "cake" => "C#",
        "c" | "h" => "C",
        "cpp" | "cxx" | "cc" | "c++" | "hpp" | "hxx" | "hh" | "h++" | "inl" | "ipp" | "tpp"
        | "cu" | "cuh" => "C++",
        "ts" | "mts" | "cts" => "TypeScript",
        "tsx" => "TSX",
        "js" | "mjs" | "cjs" => "JavaScript",
        "jsx" => "JSX",
        "py" | "pyi" | "pyw" | "pyx" | "pxd" | "bzl" => "Python",
        "go" => "Go",
        "java" => "Java",
        "kt" | "kts" | "ktm" => "Kotlin",
        "swift" => "Swift",
        "m" => "Objective-C",
        "mm" => "Objective-C++",
        "php" | "phtml" | "php3" | "php4" | "php5" => "PHP",
        "rb" | "rake" | "gemspec" => "Ruby",
        "lua" => "Lua",
        "scala" | "sc" | "sbt" => "Scala",
        "ex" | "exs" => "Elixir",
        "erl" | "hrl" => "Erlang",
        "zig" | "zon" => "Zig",
        "dart" => "Dart",
        "pl" | "pm" => "Perl",
        "r" => "R",
        "hs" | "lhs" => "Haskell",
        "ml" | "mli" => "OCaml",
        "fs" | "fsi" | "fsx" => "F#",
        "vb" => "VB.NET",
        "groovy" | "gradle" => "Groovy",
        "clj" | "cljs" | "cljc" | "edn" => "Clojure",
        "lisp" | "lsp" | "el" | "scm" => "Lisp",
        "html" | "htm" | "xhtml" => "HTML",
        "css" => "CSS",
        "scss" => "SCSS",
        "sass" => "Sass",
        "less" => "Less",
        "vue" => "Vue",
        "svelte" => "Svelte",
        "astro" => "Astro",
        "ejs" => "EJS",
        "erb" => "ERB",
        "xml" | "xsd" | "xsl" | "xslt" | "plist" | "csproj" | "vbproj" | "fsproj" | "props"
        | "targets" | "nuspec" | "resx" | "config" | "manifest" => "XML",
        "xaml" | "axaml" => "XAML",
        "svg" => "SVG",
        "json" | "jsonl" | "geojson" | "arb" => "JSON",
        "jsonc" | "json5" => "JSONC",
        "yaml" | "yml" => "YAML",
        "toml" => "TOML",
        "md" | "markdown" | "mdx" | "mdown" | "mkd" => "Markdown",
        "sql" | "ddl" | "dml" | "psql" | "pgsql" => "SQL",
        "graphql" | "gql" => "GraphQL",
        "proto" => "Protobuf",
        "cmake" => "CMake",
        "mk" | "mak" => "Makefile",
        "dockerfile" => "Dockerfile",
        "sh" | "zsh" | "bash" | "ksh" => "Shell",
        "fish" => "Fish",
        "ps1" | "psm1" | "psd1" => "PowerShell",
        "bat" | "cmd" => "Batch",
        "diff" | "patch" => "Diff",
        "ini" | "cfg" | "conf" | "properties" | "sln" => "INI",
        "nix" => "Nix",
        "tf" | "tfvars" | "hcl" => "Terraform",
        "tex" | "sty" | "cls" => "LaTeX",
        "bib" => "BibTeX",
        "vim" => "Vim",
        "nginx" => "Nginx",
        "asm" | "s" => "Assembly",
        "glsl" | "vert" | "frag" | "comp" | "geom" | "tesc" | "tese" => "GLSL",
        "hlsl" | "fx" => "HLSL",
        "wgsl" => "WGSL",
        "sol" => "Solidity",
        "dot" | "gv" => "Graphviz",
        "csv" | "tsv" => "CSV",
        "log" => "Log",
        "jl" => "Julia",
        "nim" => "Nim",
        "elm" => "Elm",
        "cr" => "Crystal",
        "d" => "D",
        "f90" | "f95" | "for" => "Fortran",
        "pas" => "Pascal",
        "qml" => "QML",
        "rst" => "reStructuredText",
        "adoc" | "asciidoc" => "AsciiDoc",
        "org" => "Org Mode",
        "sv" | "svh" => "SystemVerilog",
        "v" | "vh" => "Verilog",
        "ll" => "LLVM",
        "lean" => "Lean",
        "j2" | "jinja" | "jinja2" => "Jinja2",
        "coffee" => "CoffeeScript",
        "styl" => "Stylus",
        "awk" => "AWK",
        "tcl" => "Tcl",
        "rkt" => "Racket",
        "purs" => "PureScript",
        "rego" => "Rego",
        "ninja" => "Ninja",
        "pp" => "Puppet",
        "applescript" => "AppleScript",
        "jq" => "JQ",
        other if !other.is_empty() => return other.to_uppercase(),
        _ => "Text",
    }
    .to_owned()
}

/// Resolve the canonical highlighter grammar token for a display language name
/// (e.g. `"Shell"` -> `"bash"`, `"C#"` -> `"csharp"`, `"TSX"` -> `"tsx"`).
pub(crate) fn grammar_for_language(language: &str) -> String {
    ensure_grammars_registered();
    match language.trim() {
        "C#" | "c#" => "csharp".to_owned(),
        "C++" | "c++" => "cpp".to_owned(),
        "K" | "k" | "klang" => "klang".to_owned(),
        "TSX" | "tsx" => "tsx".to_owned(),
        "JSX" | "jsx" => "javascript".to_owned(),
        "Shell" | "shell" | "Bash" | "Zsh" | "zsh" => "bash".to_owned(),
        "Dotenv" | "dotenv" => "dotenv".to_owned(),
        "Makefile" | "makefile" => "make".to_owned(),
        "CMake" | "cmake" => "cmake".to_owned(),
        "Protobuf" | "protobuf" => "proto".to_owned(),
        "GraphQL" | "graphql" => "graphql".to_owned(),
        "Swift" | "swift" => "swift".to_owned(),
        "XML" | "XAML" | "SVG" | "xml" | "xaml" | "svg" => "xml".to_owned(),
        "JSONC" | "jsonc" => "json".to_owned(),
        "PowerShell" | "powershell" => "ps1".to_owned(),
        "Batch" | "batch" => "bat".to_owned(),
        "Objective-C" | "objective-c" => "objc".to_owned(),
        "Objective-C++" | "objective-c++" => "objc++".to_owned(),
        "F#" | "f#" => "fs".to_owned(),
        "VB.NET" | "vb.net" => "vb".to_owned(),
        "Terraform" | "terraform" => "tf".to_owned(),
        "LaTeX" | "latex" => "tex".to_owned(),
        "BibTeX" | "bibtex" => "bib".to_owned(),
        "Assembly" | "assembly" => "asm".to_owned(),
        "Gitignore" | "gitignore" => "gitignore".to_owned(),
        "Dockerfile" | "dockerfile" => "dockerfile".to_owned(),
        "Text" | "text" | "Plain" | "Plaintext" => "text".to_owned(),
        other => other.to_ascii_lowercase(),
    }
}

/// Whether `grammar` has a native Tree-Sitter parser in `LanguageRegistry`.
pub(crate) fn has_tree_sitter_grammar(grammar: &str) -> bool {
    ensure_grammars_registered();
    LanguageRegistry::singleton()
        .language(grammar)
        .is_some_and(|cfg| cfg.has_grammar())
}

/// Configure an `EditorState` with the optimal highlighter for `language`:
/// - Native `gpui-kit` Tree-Sitter factory for the 34 AST languages (full
///   incremental parsing + async background tree updates + AST folding + injections).
/// - Hybrid `Tree-Sitter + syntect/two-face` factory for the 200+ additional
///   languages (Swift, CMake, XML/XAML/csproj, Vue, Dockerfile, SCSS/Less,
///   PowerShell, Objective-C, Dart, Haskell, Terraform, LaTeX, etc.).
pub(crate) fn configure_new_editor_highlighter(
    input: &mut EditorState,
    language: &str,
    cx: &mut Context<EditorState>,
) {
    let grammar = grammar_for_language(language);
    if !has_tree_sitter_grammar(&grammar) && find_syntect_syntax(&grammar).is_some() {
        input.set_highlighter_factory(hybrid_highlighter_factory(), cx);
    }
    input.set_highlighter(grammar, cx);
}

/// Update an existing `EditorState` after a file rename/retarget.
pub(crate) fn update_editor_highlighter(
    input: &mut EditorState,
    language: &str,
    cx: &mut Context<EditorState>,
) {
    let grammar = grammar_for_language(language);
    if !has_tree_sitter_grammar(&grammar) && find_syntect_syntax(&grammar).is_some() {
        input.set_highlighter_factory(hybrid_highlighter_factory(), cx);
    }
    input.set_highlighter(grammar, cx);
}

/// Hybrid `InputHighlighterFactory` that prefers Tree-Sitter (`LanguageRegistry`)
/// when a parser is registered, and seamlessly falls back to `syntect` + `two-face`
/// (~200 TextMate languages) for everything else.
pub(crate) fn hybrid_highlighter_factory() -> InputHighlighterFactory {
    Rc::new(|language| {
        ensure_grammars_registered();
        if has_tree_sitter_grammar(language) {
            Some(Box::new(TreeSitterFallbackAdapter::new(language)) as Box<dyn InputHighlighter>)
        } else {
            find_syntect_syntax(language)
                .map(|syntax| Box::new(SyntectInputHighlighter::new(language, syntax)) as _)
        }
    })
}

/// Look up a `two-face` / `syntect` syntax definition for any grammar name or extension.
pub(crate) fn find_syntect_syntax(language: &str) -> Option<&'static SyntaxReference> {
    let syntaxes = &*SYNTAXES;
    let lower = language.trim().to_ascii_lowercase();
    if lower.is_empty() || matches!(lower.as_str(), "text" | "plain" | "plaintext") {
        return None;
    }

    let aliases: &[&str] = match lower.as_str() {
        "csharp" => &["cs", "C#"],
        "cpp" | "c++" => &["cpp", "C++"],
        "cmake" => &["CMakeLists.txt", "cmake", "CMake"],
        "dockerfile" => &["Dockerfile", "dockerfile"],
        "graphql" | "gql" => &["graphql", "gql", "GraphQL"],
        "proto" | "protobuf" => &["proto", "Protocol Buffer", "Protobuf"],
        "swift" => &["swift", "Swift"],
        "vue" => &["vue", "Vue", "html"],
        "xml" | "xaml" | "svg" => &["xml", "XML"],
        "dotenv" | "env" => &["DotENV", "env", "Bash"],
        "scss" => &["scss", "SCSS"],
        "sass" => &["sass", "Sass"],
        "less" => &["less", "LESS"],
        "ps1" | "powershell" => &["ps1", "PowerShell", "Bash"],
        "bat" | "batch" | "cmd" => &["bat", "Batch File"],
        "objc" | "objective-c" => &["m", "Objective-C"],
        "objc++" | "objective-c++" => &["mm", "Objective-C++"],
        "fs" | "fsharp" | "f#" => &["fs", "F#"],
        "vb" | "vb.net" => &["vb", "Visual Basic", "ASP", "C#"],
        "tf" | "terraform" | "hcl" => &["tf", "hcl", "Terraform"],
        "tex" | "latex" => &["tex", "LaTeX"],
        "bib" | "bibtex" => &["bib", "BibTeX"],
        "asm" | "assembly" => &["Assembly (x86_64)", "asm", "s"],
        "glsl" => &["glsl", "GLSL"],
        "hlsl" => &["hlsl", "GLSL", "C++"],
        "wgsl" => &["wgsl", "WGSL"],
        "solidity" | "sol" => &["sol", "Solidity"],
        "nginx" => &["nginx", "Nginx"],
        "vim" => &["vim", "VimL"],
        "fish" => &["fish", "Fish"],
        "nix" => &["nix", "Nix"],
        "dart" => &["dart", "Dart"],
        "perl" | "pl" => &["pl", "Perl"],
        "r" => &["r", "R"],
        "haskell" | "hs" => &["hs", "Haskell"],
        "erlang" | "erl" => &["erl", "Erlang"],
        "ocaml" | "ml" => &["ml", "OCaml"],
        "groovy" | "gradle" => &["groovy", "Groovy"],
        "clojure" | "clj" => &["clj", "Clojure"],
        "lisp" => &["lisp", "Lisp"],
        "gitignore" => &["gitignore", "Git Ignore", "Bash"],
        "ini" | "cfg" | "conf" => &["ini", "INI"],
        "csv" | "tsv" => &["csv", "CSV"],
        "graphviz" | "dot" => &["dot", "Graphviz (DOT)"],
        "log" => &["log", "LaTeX Log"],
        "restructuredtext" | "rst" => &["rst", "reStructuredText"],
        "asciidoc" | "adoc" => &["adoc", "AsciiDoc"],
        "org mode" | "org" => &["org", "Org Mode"],
        "systemverilog" | "sv" => &["sv", "SystemVerilog"],
        "verilog" => &["Verilog", "v"],
        "julia" | "jl" => &["jl", "Julia"],
        "nim" => &["nim", "Nim"],
        "elm" => &["elm", "Elm"],
        "crystal" | "cr" => &["cr", "Crystal"],
        "fortran" | "f90" => &["f90", "Fortran"],
        "pascal" | "pas" => &["pas", "Pascal"],
        "qml" => &["qml", "QML"],
        "llvm" | "ll" => &["ll", "LLVM"],
        "lean" => &["lean", "Lean"],
        "jinja2" | "j2" => &["j2", "Jinja2"],
        "coffeescript" | "coffee" => &["coffee", "CoffeeScript"],
        "stylus" | "styl" => &["styl", "Stylus"],
        "awk" => &["awk", "AWK"],
        "tcl" => &["tcl", "Tcl"],
        "racket" | "rkt" => &["rkt", "Racket"],
        "purescript" | "purs" => &["purs", "PureScript"],
        "rego" => &["rego", "Rego"],
        "ninja" => &["ninja", "Ninja"],
        "puppet" | "pp" => &["pp", "Puppet"],
        "applescript" => &["applescript", "AppleScript"],
        "jq" => &["jq", "JQ"],
        _ => &[],
    };

    aliases
        .iter()
        .copied()
        .chain([language, lower.as_str()])
        .find_map(|token| {
            syntaxes
                .find_syntax_by_token(token)
                .or_else(|| syntaxes.find_syntax_by_extension(token))
                .or_else(|| syntaxes.find_syntax_by_name(token))
        })
        .filter(|syntax| syntax.name != "Plain Text")
}

// ── Tier 1 Adapter (used if a Syntect editor is renamed to a Tree-Sitter file) ──

const TS_SYNC_MAX_BYTES: usize = 256 * 1024;
const TS_SYNC_TIMEOUT: Duration = Duration::from_millis(2);
const TS_PARSE_DEBOUNCE: Duration = Duration::from_millis(120);

struct TreeSitterFallbackAdapter {
    inner: Rc<RefCell<SyntaxHighlighter>>,
    generation: Rc<Cell<u64>>,
    parse_task: Option<Task<()>>,
}

impl TreeSitterFallbackAdapter {
    fn new(language: &str) -> Self {
        Self {
            inner: Rc::new(RefCell::new(SyntaxHighlighter::new(language))),
            generation: Rc::new(Cell::new(0)),
            parse_task: None,
        }
    }
}

impl InputHighlighter for TreeSitterFallbackAdapter {
    fn language(&self) -> SharedString {
        self.inner.borrow().language().clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        folding: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        let next_gen = self.generation.get().wrapping_add(1);
        self.generation.set(next_gen);

        let ts_edit = edit.map(|e| tree_sitter::InputEdit {
            start_byte: e.start_byte,
            old_end_byte: e.old_end_byte,
            new_end_byte: e.new_end_byte,
            start_position: tree_sitter::Point::new(e.start_position.row, e.start_position.column),
            old_end_position: tree_sitter::Point::new(
                e.old_end_position.row,
                e.old_end_position.column,
            ),
            new_end_position: tree_sitter::Point::new(
                e.new_end_position.row,
                e.new_end_position.column,
            ),
        });

        let completed = if text.len() <= TS_SYNC_MAX_BYTES {
            self.inner
                .borrow_mut()
                .update(ts_edit, text, Some(TS_SYNC_TIMEOUT))
        } else {
            self.inner.borrow_mut().edit_tree(ts_edit, text);
            false
        };

        if completed {
            self.parse_task = None;
            return;
        }

        let language = self.inner.borrow().language().clone();
        let inner = self.inner.clone();
        let generation = self.generation.clone();
        let text = text.clone();
        self.parse_task = Some(cx.spawn_in(window, async move |entity, cx| {
            cx.background_executor().timer(TS_PARSE_DEBOUNCE).await;
            if generation.get() != next_gen {
                return;
            }
            let (parsed, folds) = cx
                .background_executor()
                .spawn(async move {
                    let mut hl = SyntaxHighlighter::new(&language);
                    let _ = hl.update(None, &text, None);
                    let folds = if folding {
                        hl.tree().map(extract_tree_sitter_folds).unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    (hl, folds)
                })
                .await;
            if generation.get() != next_gen {
                return;
            }
            *inner.borrow_mut() = parsed;
            let _ = entity.update(cx, |state, cx| {
                state.apply_highlighter_fold_candidates(folds, cx);
            });
        }));
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.inner.borrow().styles(range, resolver)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        self.inner
            .borrow()
            .tree()
            .map(extract_tree_sitter_folds)
            .unwrap_or_default()
    }
}

fn extract_tree_sitter_folds(tree: &tree_sitter::Tree) -> Vec<FoldRange> {
    fn collect(node: tree_sitter::Node, ranges: &mut Vec<FoldRange>) {
        let start = node.start_position().row;
        let end = node.end_position().row;
        if end.saturating_sub(start) < 2 {
            return;
        }
        ranges.push(FoldRange::new(start, end));
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            collect(child, ranges);
        }
    }
    let mut ranges = Vec::new();
    let mut cursor = tree.root_node().walk();
    for child in tree.root_node().named_children(&mut cursor) {
        collect(child, &mut ranges);
    }
    ranges.sort_by_key(|r| r.start_line);
    ranges.dedup_by_key(|r| r.start_line);
    ranges
}

// ── Tier 2 Fallback: Syntect + Two-Face (200+ TextMate Languages) ──────────────

struct SyntectInputHighlighter {
    language: SharedString,
    syntax: &'static SyntaxReference,
    highlights: Rc<RefCell<SyntectHighlights>>,
    folds: Rc<RefCell<Vec<FoldRange>>>,
    generation: Rc<Cell<u64>>,
    parse_task: Option<Task<()>>,
}

impl SyntectInputHighlighter {
    fn new(language: &str, syntax: &'static SyntaxReference) -> Self {
        Self {
            language: language.to_owned().into(),
            syntax,
            highlights: Rc::default(),
            folds: Rc::default(),
            generation: Rc::new(Cell::new(0)),
            parse_task: None,
        }
    }
}

impl InputHighlighter for SyntectInputHighlighter {
    fn language(&self) -> SharedString {
        self.language.clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        folding: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        let next_gen = self.generation.get().wrapping_add(1);
        self.generation.set(next_gen);

        if let Some(edit) = edit {
            shift_highlights(&mut self.highlights.borrow_mut(), &edit);
        }

        if text.len() <= SYNTECT_SYNC_MAX_BYTES {
            self.parse_task = None;
            let source = text.to_string();
            *self.highlights.borrow_mut() = parse_syntect(self.syntax, &source);
            *self.folds.borrow_mut() = if folding {
                brace_fold_ranges(&source)
            } else {
                Vec::new()
            };
            return;
        }

        let syntax = self.syntax;
        let highlights = self.highlights.clone();
        let folds = self.folds.clone();
        let generation = self.generation.clone();
        let text = text.clone();
        self.parse_task = Some(cx.spawn_in(window, async move |entity, cx| {
            cx.background_executor().timer(SYNTECT_PARSE_DEBOUNCE).await;
            if generation.get() != next_gen {
                return;
            }
            let (parsed, folded) = cx
                .background_executor()
                .spawn(async move {
                    let source = text.to_string();
                    let folded = if folding {
                        brace_fold_ranges(&source)
                    } else {
                        Vec::new()
                    };
                    (parse_syntect(syntax, &source), folded)
                })
                .await;
            if generation.get() != next_gen {
                return;
            }
            *highlights.borrow_mut() = parsed;
            *folds.borrow_mut() = folded.clone();
            let _ = entity.update(cx, |state, cx| {
                state.apply_highlighter_fold_candidates(folded, cx);
            });
        }));
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        resolve_syntect_styles(&self.highlights.borrow(), range, resolver)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        self.folds.borrow().clone()
    }
}

/// Parse `text` with `syntect` and map TextMate scopes to the semantic token
/// names consumed by `ide_theme::IdeThemePlugin::to_highlight_theme`.
fn parse_syntect(syntax: &SyntaxReference, text: &str) -> SyntectHighlights {
    let syntaxes = &*SYNTAXES;
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut cache = HashMap::<Scope, Option<&'static str>>::new();
    let mut highlights = SyntectHighlights::new();
    let mut offset = 0usize;

    let mut push = |range: Range<usize>, scopes: &ScopeStack, out: &mut SyntectHighlights| {
        if range.is_empty() {
            return;
        }
        let name = scopes
            .scopes
            .iter()
            .rev()
            .find_map(|scope| *cache.entry(*scope).or_insert_with(|| map_tm_scope(*scope)));
        if let Some(name) = name {
            match out.last_mut() {
                Some((last, last_name)) if last.end == range.start && *last_name == name => {
                    last.end = range.end;
                }
                _ => out.push((range, name)),
            }
        }
    };

    for line in LinesWithEndings::from(text) {
        if let Ok(ops) = parser.parse_line(line, syntaxes) {
            let mut cursor = 0usize;
            for (index, op) in ops {
                let index = index.min(line.len());
                if index < cursor || !line.is_char_boundary(index) {
                    let _ = scopes.apply(&op);
                    continue;
                }
                push(offset + cursor..offset + index, &scopes, &mut highlights);
                let _ = scopes.apply(&op);
                cursor = index;
            }
            push(offset + cursor..offset + line.len(), &scopes, &mut highlights);
        }
        offset += line.len();
    }
    highlights
}

fn map_tm_scope(scope: Scope) -> Option<&'static str> {
    let scope = scope.build_string();
    let is = |prefix: &str| {
        scope == prefix
            || scope
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('.'))
    };

    let name = if is("punctuation.definition.string")
        || is("punctuation.definition.comment")
        || is("invalid")
        || is("meta")
        || is("source")
        || is("text")
    {
        return None;
    } else if is("comment.block.documentation") || is("comment.line.documentation") {
        "comment.doc"
    } else if is("comment") {
        "comment"
    } else if is("constant.character.escape") {
        "string.escape"
    } else if is("string.regexp") {
        "string.regex"
    } else if is("string") {
        "string"
    } else if is("constant.numeric") {
        "number"
    } else if is("constant.language.boolean") {
        "boolean"
    } else if is("constant") || is("support.constant") || is("entity.name.constant") {
        "constant"
    } else if is("keyword.operator") {
        "operator"
    } else if is("keyword.control.import") || is("meta.preprocessor") {
        "preproc"
    } else if is("keyword") || is("storage.modifier") {
        "keyword"
    } else if is("storage.type") {
        if [
            "class",
            "enum",
            "function",
            "func",
            "impl",
            "interface",
            "module",
            "namespace",
            "struct",
            "trait",
            "type",
            "let",
            "var",
            "const",
            "def",
            "protocol",
            "extension",
        ]
        .iter()
        .any(|word| scope.contains(word))
        {
            "keyword"
        } else {
            "type"
        }
    } else if is("entity.name.function")
        || is("support.function")
        || is("variable.function")
        || is("meta.function-call")
    {
        "function"
    } else if is("entity.name.type")
        || is("entity.name.class")
        || is("entity.name.struct")
        || is("entity.name.enum")
        || is("entity.name.trait")
        || is("entity.name.interface")
        || is("entity.other.inherited-class")
        || is("support.type")
        || is("support.class")
    {
        "type"
    } else if is("entity.name.tag") {
        "tag"
    } else if is("entity.other.attribute-name") {
        "attribute"
    } else if is("entity.name.label") {
        "label"
    } else if is("entity.name.section") || is("markup.heading") {
        "title"
    } else if is("variable.language") {
        "variable.special"
    } else if is("variable.other.member")
        || is("variable.other.property")
        || is("support.variable.property")
        || is("meta.mapping.key")
    {
        "property"
    } else if is("variable") {
        "variable"
    } else if is("markup.bold") {
        "emphasis.strong"
    } else if is("markup.italic") {
        "emphasis"
    } else if is("markup.underline.link") {
        "link_uri"
    } else if is("markup.raw") {
        "text.literal"
    } else if is("markup.list") {
        "punctuation.list_marker"
    } else if is("punctuation.section") || is("punctuation.definition.block") {
        "punctuation.bracket"
    } else if is("punctuation.separator") || is("punctuation.terminator") {
        "punctuation.delimiter"
    } else if is("punctuation") {
        "punctuation"
    } else {
        return None;
    };
    Some(name)
}

fn resolve_syntect_styles(
    highlights: &[(Range<usize>, &'static str)],
    range: &Range<usize>,
    resolver: &dyn HighlightStyleResolver,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let first = highlights.partition_point(|(h, _)| h.end <= range.start);
    let mut runs = Vec::new();
    let mut cursor = range.start;

    for (highlight, name) in &highlights[first..] {
        if highlight.start >= range.end {
            break;
        }
        let start = highlight.start.max(range.start);
        let end = highlight.end.min(range.end);
        if start >= end || end <= cursor {
            continue;
        }
        if cursor < start {
            runs.push((cursor..start, HighlightStyle::default()));
        }
        runs.push((start..end, resolver.style(name).unwrap_or_default()));
        cursor = end;
    }

    if cursor < range.end {
        runs.push((cursor..range.end, HighlightStyle::default()));
    }
    runs
}

fn shift_highlights(highlights: &mut SyntectHighlights, edit: &InputEdit) {
    let delta = edit.new_end_byte as isize - edit.old_end_byte as isize;
    highlights.retain_mut(|(range, _)| {
        if range.end <= edit.start_byte {
            true
        } else if range.start >= edit.old_end_byte {
            range.start = range.start.saturating_add_signed(delta);
            range.end = range.end.saturating_add_signed(delta);
            true
        } else {
            false
        }
    });
}

fn brace_fold_ranges(text: &str) -> Vec<FoldRange> {
    let mut starts = Vec::new();
    let mut ranges = Vec::new();
    let mut line = 0usize;
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut in_string: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_string {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_string = None;
            } else if b == b'\n' {
                line += 1;
            }
            i += 1;
            continue;
        }
        match b {
            b'\n' => line += 1,
            b'"' | b'\'' => in_string = Some(b),
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'{' => starts.push(line),
            b'}' => {
                if let Some(start) = starts.pop()
                    && line.saturating_sub(start) >= 2
                {
                    ranges.push(FoldRange::new(start, line));
                }
            }
            _ => {}
        }
        i += 1;
    }
    if ranges.is_empty() {
        // Indentation-based fold fallback for Python, YAML, Markdown, TOML sections, etc.
        let lines: Vec<&str> = text.lines().collect();
        for (start, &raw) in lines.iter().enumerate() {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let base_indent = raw.len() - raw.trim_start().len();
            let mut end = start;
            for (j, &next) in lines.iter().enumerate().skip(start + 1) {
                let nt = next.trim();
                if nt.is_empty() {
                    continue;
                }
                let indent = next.len() - next.trim_start().len();
                if indent > base_indent {
                    end = j;
                } else {
                    break;
                }
            }
            if end.saturating_sub(start) >= 2 {
                ranges.push(FoldRange::new(start, end));
            }
        }
    }
    ranges.sort_by_key(|r| r.start_line);
    ranges.dedup_by_key(|r| r.start_line);
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ide_theme::atom_one_dark;

    fn count_colored_tree_sitter_spans(grammar: &str, code: &str) -> usize {
        ensure_grammars_registered();
        assert!(
            has_tree_sitter_grammar(grammar),
            "expected Tree-Sitter parser for `{grammar}`"
        );
        let mut hl = SyntaxHighlighter::new(grammar);
        let rope = Rope::from(code);
        assert!(hl.update(None, &rope, None));
        let theme = atom_one_dark().to_highlight_theme();
        hl.styles(&(0..code.len()), &*theme)
            .into_iter()
            .filter(|(_, style)| style.color.is_some())
            .count()
    }

    fn count_colored_syntect_spans(grammar: &str, code: &str) -> usize {
        let syntax = find_syntect_syntax(grammar)
            .unwrap_or_else(|| panic!("expected syntect fallback syntax for `{grammar}`"));
        let parsed = parse_syntect(syntax, code);
        let theme = atom_one_dark().to_highlight_theme();
        resolve_syntect_styles(&parsed, &(0..code.len()), &*theme)
            .into_iter()
            .filter(|(_, style)| style.color.is_some())
            .count()
    }

    #[test]
    fn tree_sitter_highlights_all_major_languages_including_cpp_tsx_jsx_csharp_and_k() {
        let samples: &[(&str, &str)] = &[
            ("rust", "pub fn main() -> i32 { let s = \"hi\"; // ok\n 42 }\n"),
            ("c", "#include <stdio.h>\nint main() { const char *s = \"ok\"; return 0; }\n"),
            ("cpp", "#include <vector>\nnamespace app { class Foo { public: int run() { std::string s = \"ok\"; /* c */ return 42; } }; }\n"),
            ("csharp", "using System;\npublic class Program { public static void Main() { var s = \"hi\"; } }\n"),
            ("klang", "fn main() -> Int { let x = 42; return x; }\n"),
            ("python", "def greet(name: str) -> str:\n    # say hi\n    return f\"hello {name}\"\n"),
            ("typescript", "export interface User { id: number; name: string }\nconst fn1 = (u: User) => `hi ${u.name}`;\n"),
            ("tsx", "export const Card = ({ title }: { title: string }) => (\n  <div className=\"box\"><h1>{title}</h1></div>\n);\n"),
            ("javascript", "export function App() { const x = 1; return <button disabled>{x}</button>; }\n"),
            ("go", "package main\nimport \"fmt\"\nfunc main() { fmt.Println(\"hi\", 42) }\n"),
            ("java", "public class App { public static void main(String[] args) { System.out.println(\"hi\"); } }\n"),
            ("kotlin", "fun main() { val msg: String = \"hi\"; println(msg) }\n"),
            ("bash", "#!/usr/bin/env bash\nexport FOO=\"bar\"\nif [ -n \"$FOO\" ]; then echo $FOO; fi\n"),
            ("html", "<!DOCTYPE html><html><body><h1 class=\"title\">Hi</h1></body></html>\n"),
            ("css", ".card { color: #61afef; padding: 12px; }\n"),
            ("json", "{\"name\": \"kwork\", \"version\": 2, \"ok\": true}\n"),
            ("toml", "[package]\nname = \"kwork\"\nversion = \"0.1.0\"\n"),
            ("yaml", "name: kwork\nsteps:\n  - run: echo hi\n"),
            ("markdown", "# Title\n\nSome **bold** and `code` text.\n"),
            ("sql", "SELECT id, name FROM users WHERE active = TRUE ORDER BY id DESC;\n"),
            ("php", "<?php\nfunction hello(string $name): string { return \"Hi \" . $name; }\n"),
            ("ruby", "class Greeter\n  def hi(name)\n    puts \"Hello #{name}\"\n  end\nend\n"),
            ("lua", "local function add(a, b)\n  return a + b\nend\n"),
            ("scala", "object Main extends App { val msg: String = \"hi\"; println(msg) }\n"),
            ("elixir", "defmodule Greeter do\n  def hi(name), do: \"Hello #{name}\"\nend\n"),
            ("zig", "const std = @import(\"std\");\npub fn main() void { const x: i32 = 42; _ = x; }\n"),
            ("make", "all: build\nbuild:\n\tcargo build --release\n"),
            ("diff", "--- a/foo.rs\n+++ b/foo.rs\n@@ -1 +1 @@\n-old\n+new\n"),
            ("svelte", "<script>let count = 0;</script>\n<button>{count}</button>\n"),
            ("astro", "---\nconst title = \"Kwork\";\n---\n<h1>{title}</h1>\n"),
        ];

        for (grammar, code) in samples {
            let count = count_colored_tree_sitter_spans(grammar, code);
            assert!(
                count >= 2,
                "Tree-Sitter grammar `{grammar}` produced too few colored spans ({count}) for:\n{code}"
            );
        }
    }

    #[test]
    fn syntect_fallback_highlights_swift_cmake_xml_dockerfile_vue_powershell_and_more() {
        let samples: &[(&str, &str)] = &[
            ("swift", "import Foundation\nstruct User { let name: String }\nfunc hi() -> Int { return 42 }\n"),
            ("cmake", "cmake_minimum_required(VERSION 3.24)\nproject(Kwork LANGUAGES CXX)\nadd_executable(app main.cpp)\n"),
            ("graphql", "type User { id: ID! name: String! }\nquery GetUser { user(id: 1) { name } }\n"),
            ("proto", "syntax = \"proto3\";\nmessage User { int32 id = 1; string name = 2; }\n"),
            ("xml", "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>\n"),
            ("dockerfile", "FROM rust:1.85-alpine AS builder\nWORKDIR /app\nCOPY . .\nRUN cargo build --release\n"),
            ("vue", "<template><div class=\"app\">{{ msg }}</div></template>\n<script setup>const msg = 'hi'</script>\n"),
            ("scss", "$accent: #61afef;\n.btn { color: $accent; &:hover { opacity: 0.9; } }\n"),
            ("less", "@accent: #61afef;\n.btn { color: @accent; }\n"),
            ("ps1", "param([string]$Name = 'Kwork')\nWrite-Host \"Hello $Name\"\n"),
            ("bat", "@echo off\nset NAME=Kwork\necho Hello %NAME%\n"),
            ("ini", "[core]\nautocrlf = false\n[user]\nname = Kwork\n"),
            ("objc", "#import <Foundation/Foundation.h>\n@interface Foo : NSObject\n- (void)run;\n@end\n"),
            ("dart", "class App { final String title = 'Kwork'; void main() { print(title); } }\n"),
            ("perl", "sub greet { my ($name) = @_; print \"Hello $name\\n\"; }\n"),
            ("r", "greet <- function(x) { return(x + 1) }\n"),
            ("haskell", "module Main where\nmain :: IO ()\nmain = putStrLn \"hi\"\n"),
            ("erlang", "-module(app).\n-export([start/0]).\nstart() -> ok.\n"),
            ("ocaml", "let add x y = x + y\nlet () = print_int (add 1 2)\n"),
            ("fs", "let add x y = x + y\nprintfn \"%d\" (add 1 2)\n"),
            ("groovy", "def greet(String name) { println \"Hello ${name}\" }\n"),
            ("clojure", "(defn add [a b] (+ a b))\n(println (add 1 2))\n"),
            ("nix", "{ pkgs ? import <nixpkgs> {} }:\npkgs.mkShell { buildInputs = [ pkgs.rustc ]; }\n"),
            ("tf", "resource \"aws_s3_bucket\" \"data\" { bucket = \"kwork-data\" }\n"),
            ("tex", "\\documentclass{article}\n\\begin{document}\\section{Hello}\\end{document}\n"),
            ("vim", "function! Greet(name)\n  echo 'Hello ' . a:name\nendfunction\n"),
            ("fish", "function greet\n  set name $argv[1]\n  echo \"Hello $name\"\nend\n"),
            ("nginx", "server { listen 80; location / { proxy_pass http://127.0.0.1:8080; } }\n"),
            ("glsl", "#version 450\nvoid main() { gl_Position = vec4(1.0); }\n"),
            ("solidity", "pragma solidity ^0.8.20;\ncontract Vault { uint256 public balance; }\n"),
        ];

        for (grammar, code) in samples {
            let count = count_colored_syntect_spans(grammar, code);
            assert!(
                count >= 2,
                "Syntect fallback `{grammar}` produced too few colored spans ({count}) for:\n{code}"
            );
        }
    }

    #[test]
    fn detect_language_and_grammar_handle_filenames_and_extensions() {
        assert_eq!(detect_language(Path::new("Dockerfile")), "Dockerfile");
        assert_eq!(grammar_for_language(&detect_language(Path::new("Dockerfile"))), "dockerfile");

        assert_eq!(detect_language(Path::new("CMakeLists.txt")), "CMake");
        assert_eq!(grammar_for_language(&detect_language(Path::new("CMakeLists.txt"))), "cmake");

        assert_eq!(detect_language(Path::new("Makefile")), "Makefile");
        assert_eq!(grammar_for_language(&detect_language(Path::new("Makefile"))), "make");

        assert_eq!(detect_language(Path::new("Cargo.lock")), "TOML");
        assert_eq!(grammar_for_language(&detect_language(Path::new("Cargo.lock"))), "toml");

        assert_eq!(detect_language(Path::new("App.tsx")), "TSX");
        assert_eq!(grammar_for_language(&detect_language(Path::new("App.tsx"))), "tsx");

        assert_eq!(detect_language(Path::new("deploy.sh")), "Shell");
        assert_eq!(grammar_for_language(&detect_language(Path::new("deploy.sh"))), "bash");

        assert_eq!(detect_language(Path::new("App.csproj")), "XML");
        assert_eq!(grammar_for_language(&detect_language(Path::new("App.csproj"))), "xml");

        assert_eq!(detect_language(Path::new("MainWindow.xaml")), "XAML");
        assert_eq!(grammar_for_language(&detect_language(Path::new("MainWindow.xaml"))), "xml");

        assert_eq!(detect_language(Path::new(".zshrc")), "Shell");
        assert_eq!(grammar_for_language(&detect_language(Path::new(".zshrc"))), "bash");
    }

    #[test]
    fn syntect_multibyte_utf8_and_chinese_comments_stay_on_char_boundaries() {
        let samples: &[(&str, &str)] = &[
            (
                "swift",
                "// 中文注释 🚀\nlet 标题 = \"你好，KDE 工作台 🎉\"\nfunc 计算(值: Int) -> Int { return 值 + 42 }\n",
            ),
            (
                "dockerfile",
                "# 构建阶段 ✨\nFROM rust:1.85-alpine AS builder\nLABEL desc=\"中文标签\"\nRUN echo \"完成\"\n",
            ),
            (
                "xml",
                "<!-- 配置注释 -->\n<Project Name=\"中文项目\"><Item Value=\"🚀\" /></Project>\n",
            ),
        ];
        for (grammar, code) in samples {
            let syntax = find_syntect_syntax(grammar).expect("syntax");
            let spans = parse_syntect(syntax, code);
            assert!(!spans.is_empty(), "Expected spans for `{grammar}`");
            for (range, _) in &spans {
                assert!(range.start <= range.end && range.end <= code.len());
                assert!(
                    code.is_char_boundary(range.start) && code.is_char_boundary(range.end),
                    "Non-UTF8 boundary span {range:?} in `{grammar}`"
                );
            }
        }
    }

    #[test]
    fn indentation_folding_folds_python_and_yaml_blocks() {
        let py = "\
class Engine:
    def start(self):
        x = 1
        y = 2
        return x + y

    def stop(self):
        return None
";
        let ranges = brace_fold_ranges(py);
        assert!(
            ranges.iter().any(|r| r.start_line == 0 && r.end_line >= 6),
            "Expected outer class fold range, got {ranges:?}"
        );
        assert!(
            ranges.iter().any(|r| r.start_line == 1 && r.end_line >= 4),
            "Expected method fold range, got {ranges:?}"
        );
    }
}
