//! Подсветка кода: блоки в просмотре и файлы исходного текста целиком.
//!
//! Разбор медленный, поэтому выполняется по мере показа и с ограничением времени:
//! непоказанные строки не разбираются, недоделанные выводятся без цвета.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

use crate::preview::{CodeBlock, Doc};
use crate::scripts;
use crate::style::Tone;

/// Более длинные строки и дальнейший текст блока не подсвечиваются.
const MAX_LINE: usize = 2000;

struct Syntaxes {
    set: SyntaxSet,
    /// Начала имён областей и их роли, от более точных.
    tones: Vec<(Scope, Tone)>,
}

const TONES: &[(&str, Tone)] = &[
    ("comment", Tone::Comment),
    ("string", Tone::String),
    ("constant", Tone::Number),
    ("markup.inserted", Tone::String),
    ("markup.deleted", Tone::Keyword),
    ("keyword", Tone::Keyword),
    ("storage", Tone::Keyword),
    ("entity.name.function", Tone::Function),
    ("support.function", Tone::Function),
    ("variable.function", Tone::Function),
    ("entity.name", Tone::Type),
    ("entity.other", Tone::Number),
    ("support", Tone::Type),
];

fn syntaxes() -> &'static Syntaxes {
    static SYNTAXES: OnceLock<Syntaxes> = OnceLock::new();
    SYNTAXES.get_or_init(|| Syntaxes {
        set: two_face::syntax::extra_newlines(),
        tones: TONES
            .iter()
            .map(|(name, tone)| (Scope::new(name).expect("scope names are valid"), *tone))
            .collect(),
    })
}

fn find_syntax(lang: &str) -> Option<&'static SyntaxReference> {
    let lower = lang.to_lowercase();
    let name = match lower.as_str() {
        "" => return None,
        "csharp" => "cs",
        "shell" | "console" | "zsh" => "sh",
        "golang" => "go",
        "jsonc" | "json5" => "json",
        "jsx" => "javascript",
        "batch" | "batchfile" | "dos" | "bat" => "bat",
        other => other,
    };
    syntaxes().set.find_syntax_by_token(name)
}

/// Расширения файлов исходного текста и их язык.
const SOURCES: &[(&str, &str)] = &[
    ("c", "c"),
    ("h", "c"),
    ("cpp", "cpp"),
    ("cc", "cpp"),
    ("cxx", "cpp"),
    ("c++", "cpp"),
    ("hpp", "cpp"),
    ("hh", "cpp"),
    ("hxx", "cpp"),
    ("h++", "cpp"),
    ("ipp", "cpp"),
    ("inl", "cpp"),
    // Скетчи Arduino: C++ с библиотекой Arduino.
    ("ino", "cpp"),
    ("pde", "cpp"),
    ("py", "python"),
    ("pyw", "python"),
    ("pyi", "python"),
    ("rs", "rust"),
    ("sh", "bash"),
    ("bash", "bash"),
    // Сценарии Windows.
    ("bat", "bat"),
    ("cmd", "bat"),
    ("ps1", "powershell"),
    ("psm1", "powershell"),
    ("psd1", "powershell"),
    // Проекты Qt (qmake) и CMake.
    ("pro", "qmake"),
    ("pri", "qmake"),
    ("prf", "qmake"),
    ("cmake", "cmake"),
    ("yaml", "yaml"),
    ("yml", "yaml"),
    ("dockerfile", "dockerfile"),
    ("jenkinsfile", "jenkinsfile"),
    ("groovy", "groovy"),
    ("json", "json"),
    ("jsonc", "json"),
    ("toml", "toml"),
    ("mk", "makefile"),
    ("mak", "makefile"),
    ("js", "javascript"),
    ("mjs", "javascript"),
    ("cjs", "javascript"),
    ("jsx", "javascript"),
    ("ts", "typescript"),
    ("mts", "typescript"),
    ("cts", "typescript"),
    ("tsx", "tsx"),
    ("go", "go"),
    ("sql", "sql"),
];

/// Файлы, язык которых задан именем. После имени может идти уточнение через
/// точку: `Dockerfile.dev`, `Jenkinsfile.release`.
const NAMES: &[(&str, &str)] = &[
    ("dockerfile", "dockerfile"),
    ("containerfile", "dockerfile"),
    ("jenkinsfile", "jenkinsfile"),
    ("makefile", "makefile"),
    ("gnumakefile", "makefile"),
];

/// С такими расширениями это уже не `Dockerfile` и не `Jenkinsfile`.
const NOT_VARIANTS: &[&str] = &["bak", "txt", "dockerignore"];

fn language_by_name(path: &Path, name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    let (_, lang) = NAMES.iter().find(|(base, _)| {
        name.strip_prefix(base)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    })?;
    let other = name
        .rsplit_once('.')
        .is_some_and(|(_, e)| NOT_VARIANTS.contains(&e));
    (!other && !crate::files::is_markdown(path)).then_some(*lang)
}

/// Файлы настроек bash без расширения.
const BASH_NAMES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".bash_aliases",
    ".profile",
    "bashrc",
    "PKGBUILD",
];

/// Язык файла исходного текста по имени, а без расширения по строке `#!`.
/// `None`: не исходный текст, показывается как раньше.
pub fn language(path: &Path, first_line: impl FnOnce() -> String) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?;
    if BASH_NAMES.contains(&name) {
        return Some("bash");
    }
    if name.eq_ignore_ascii_case("CMakeLists.txt") {
        return Some("cmake");
    }
    if let Some(extension) = path.extension() {
        let extension = extension.to_str()?.to_lowercase();
        let found = SOURCES.iter().find(|(e, _)| *e == extension);
        return found
            .map(|(_, lang)| *lang)
            .or_else(|| language_by_name(path, name));
    }
    if let Some(lang) = language_by_name(path, name) {
        return Some(lang);
    }
    let line = first_line();
    let command = line.strip_prefix("#!")?.trim();
    // `/usr/bin/env -S bash -e` и `/bin/bash -e`: нужна программа, а не путь.
    let mut words = command.split_whitespace();
    let mut program = words.next()?.rsplit('/').next()?;
    if program == "env" {
        program = words.find(|w| !w.starts_with('-'))?;
    }
    match program {
        "sh" | "bash" | "dash" | "ksh" | "zsh" => Some("bash"),
        p if p.starts_with("python") => Some("python"),
        _ => None,
    }
}

/// Роли участков строки: начало участка в байтах и роль до следующего.
type LineTones = Vec<(usize, Tone)>;

/// Разбирает строку syntect, продолжая состояние. `None`: разбор сломался.
fn parse_line(state: &mut ParseState, stack: &mut ScopeStack, text: &str) -> Option<LineTones> {
    let all = syntaxes();
    let ops = state.parse_line(&format!("{text}\n"), &all.set).ok()?;
    let mut tones = vec![(0, tone_of(stack, &all.tones))];
    for (at, op) in ops {
        stack.apply(&op).ok()?;
        let tone = tone_of(stack, &all.tones);
        match tones.last_mut() {
            Some(last) if last.0 == at => last.1 = tone,
            _ => tones.push((at, tone)),
        }
    }
    Some(tones)
}

fn tone_at(tones: &LineTones, byte: usize) -> Tone {
    let index = tones.partition_point(|(start, _)| *start <= byte);
    tones.get(index.wrapping_sub(1)).map_or(Tone::Text, |t| t.1)
}

/// Чем подсвечивается блок или файл, с состоянием разбора.
#[derive(Clone)]
enum Engine {
    Syntect(ParseState, ScopeStack),
    /// Groovy и слова конвейера Jenkins поверх него.
    Jenkins(ParseState, ScopeStack),
    /// Своя подсветка PowerShell и qmake.
    Script(scripts::Language, scripts::State),
    /// Своя подсветка, без состояния между строками.
    Mermaid,
}

impl Engine {
    /// `None`: язык неизвестен.
    fn new(lang: &str) -> Option<Self> {
        if is_mermaid(lang) {
            Some(Self::Mermaid)
        } else if let Some(language) = scripts::Language::find(lang) {
            Some(Self::Script(language, scripts::State::default()))
        } else if lang.eq_ignore_ascii_case("jenkinsfile") {
            let syntax = find_syntax("groovy")?;
            Some(Self::Jenkins(ParseState::new(syntax), ScopeStack::new()))
        } else {
            let syntax = find_syntax(lang)?;
            Some(Self::Syntect(ParseState::new(syntax), ScopeStack::new()))
        }
    }

    /// Разбирает следующую строку. `None`: разбор сломался или строка
    /// слишком длинная.
    fn line(&mut self, text: &str) -> Option<LineTones> {
        if text.len() > MAX_LINE {
            return None;
        }
        match self {
            Self::Syntect(state, stack) => parse_line(state, stack, text),
            Self::Jenkins(state, stack) => {
                parse_line(state, stack, text).map(|tones| jenkins_words(&tones, text))
            }
            Self::Script(language, state) => Some(scripts::tones(*language, state, text)),
            Self::Mermaid => Some(crate::mermaid::tones(text)),
        }
    }
}

/// Разделы и указания декларативного конвейера Jenkins.
const JENKINS_SECTIONS: &[&str] = &[
    "agent",
    "allOf",
    "always",
    "anyOf",
    "axes",
    "axis",
    "changed",
    "cleanup",
    "environment",
    "exclude",
    "excludes",
    "expression",
    "failFast",
    "failure",
    "fixed",
    "input",
    "libraries",
    "matrix",
    "node",
    "not",
    "options",
    "parallel",
    "parameters",
    "pipeline",
    "post",
    "regression",
    "script",
    "stage",
    "stages",
    "steps",
    "success",
    "tools",
    "triggers",
    "unstable",
    "unsuccessful",
    "when",
];

/// Описание Groovy оставляет слова конвейера без цвета. Разделы выводятся как
/// ключевые слова, а шаги (`sh '...'`, `echo(...)`, `dir('x') {`) как функции.
fn jenkins_words(tones: &LineTones, text: &str) -> LineTones {
    let mut bytes: Vec<Tone> = (0..text.len()).map(|b| tone_at(tones, b)).collect();
    let part = |c: char| c.is_alphanumeric() || c == '_';
    let mut at = 0;
    while let Some(start) = text[at..].find(part).map(|i| at + i) {
        let end = text[start..]
            .find(|c| !part(c))
            .map_or(text.len(), |i| start + i);
        at = end;
        // `currentBuild.result` и `node.name`: поле и объект, а не раздел.
        let field = text[..start].ends_with('.') || text[end..].starts_with('.');
        if field || bytes[start..end].iter().any(|t| *t != Tone::Text) {
            continue;
        }
        let word = &text[start..end];
        let next = text[end..].trim_start().chars().next();
        // `name: 'x'` и `x = 1`: имя параметра и переменная.
        let named = matches!(next, Some(':' | '=' | ',' | ')' | ']'));
        let tone = if JENKINS_SECTIONS.contains(&word) && !named {
            Tone::Keyword
        } else if matches!(next, Some('(' | '\'' | '"')) || (word == "checkout" && !named) {
            Tone::Function
        } else {
            continue;
        };
        bytes[start..end].fill(tone);
    }
    let mut out: LineTones = vec![(0, bytes.first().copied().unwrap_or(Tone::Text))];
    for (byte, tone) in bytes.into_iter().enumerate() {
        if out.last().is_some_and(|last| last.1 != tone) {
            out.push((byte, tone));
        }
    }
    out
}

struct Progress {
    /// `None`: язык неизвестен или разбор остановлен.
    state: Option<Engine>,
    lines: Vec<LineTones>,
}

pub fn is_mermaid(lang: &str) -> bool {
    matches!(lang.to_lowercase().as_str(), "mermaid" | "mmd")
}

impl Progress {
    fn new(block: &CodeBlock) -> Self {
        Self {
            state: Engine::new(&block.lang),
            lines: Vec::new(),
        }
    }

    fn parse_next(&mut self, text: &str) {
        let Some(engine) = &mut self.state else {
            return;
        };
        match engine.line(text) {
            Some(tones) => self.lines.push(tones),
            None => self.state = None,
        }
    }
}

fn tone_of(stack: &ScopeStack, tones: &[(Scope, Tone)]) -> Tone {
    let found = stack.as_slice().iter().rev().find_map(|scope| {
        let mut known = tones.iter();
        known.find(|(prefix, _)| prefix.is_prefix_of(*scope))
    });
    found.map_or(Tone::Text, |(_, tone)| *tone)
}

/// Состояние подсветки одного документа.
#[derive(Default)]
pub struct Highlighter {
    blocks: HashMap<u32, Progress>,
}

impl Highlighter {
    /// Подготавливает строку блока. `false`: до `deadline` не успели.
    pub fn prepare(&mut self, doc: &Doc, block: u32, line: u32, deadline: Instant) -> bool {
        let code = &doc.code[block as usize];
        let progress = self
            .blocks
            .entry(block)
            .or_insert_with(|| Progress::new(code));
        while progress.state.is_some() && progress.lines.len() <= line as usize {
            if Instant::now() >= deadline {
                return false;
            }
            progress.parse_next(&code.lines[progress.lines.len()]);
        }
        true
    }

    /// Роль байта строки кода.
    pub fn tone(&self, block: u32, line: u32, byte: usize) -> Tone {
        let progress = self.blocks.get(&block);
        let Some(tones) = progress.and_then(|p| p.lines.get(line as usize)) else {
            return Tone::Text;
        };
        tone_at(tones, byte)
    }
}

/// Через столько строк запоминается состояние разбора.
const CHECKPOINT: usize = 16;

/// Подсветка файла исходного текста в редакторе. Состояние разбора хранится
/// для каждой 16-й строки, так что после правки разбор идёт заново с ближайшей
/// такой строки выше, а остальное остаётся как было.
#[derive(Default)]
pub struct SourceColors {
    language: Option<&'static str>,
    /// Состояние в начале строк 0, 16, 32 и так далее.
    checkpoints: Vec<Engine>,
    /// Состояние в начале первой неразобранной строки.
    next: Option<Engine>,
    lines: Vec<LineTones>,
    /// Разбор остановлен на этой строке: она длинная или разбор сломался.
    stopped: Option<usize>,
}

impl SourceColors {
    /// Задаёт язык. Другой язык начинает разбор заново.
    pub fn set_language(&mut self, language: Option<&'static str>) {
        if self.language == language {
            return;
        }
        *self = Self {
            language,
            ..Self::default()
        };
        self.next = language.and_then(Engine::new);
    }

    /// Файл подсвечивается этим разбором, а не как Markdown.
    pub fn is_active(&self) -> bool {
        self.language.is_some()
    }

    /// Строка изменилась: разбор с неё недействителен.
    pub fn invalidate(&mut self, line: usize) {
        let affected = line < self.lines.len() || self.stopped.is_some_and(|s| s >= line);
        if !affected {
            return;
        }
        let point = line.min(self.lines.len()) / CHECKPOINT;
        let Some(state) = self.checkpoints.get(point).cloned() else {
            return;
        };
        self.checkpoints.truncate(point + 1);
        self.lines.truncate(point * CHECKPOINT);
        self.next = Some(state);
        self.stopped = None;
    }

    /// Разбирает строки до `line` включительно. `false`: до `deadline` не успели.
    pub fn prepare(
        &mut self,
        line: usize,
        text: impl Fn(usize) -> String,
        deadline: Instant,
    ) -> bool {
        while self.stopped.is_none() && self.lines.len() <= line {
            let number = self.lines.len();
            let Some(engine) = &mut self.next else {
                return true;
            };
            if Instant::now() >= deadline {
                return false;
            }
            if number.is_multiple_of(CHECKPOINT) && self.checkpoints.len() == number / CHECKPOINT {
                self.checkpoints.push(engine.clone());
            }
            match engine.line(&text(number)) {
                Some(tones) => self.lines.push(tones),
                None => self.stopped = Some(number),
            }
        }
        true
    }

    /// Роль байта; у неразобранной строки неизвестна.
    pub fn tone(&self, line: usize, byte: usize) -> Option<Tone> {
        self.lines.get(line).map(|tones| tone_at(tones, byte))
    }

    /// Роли байтов строки; неразобранная строка пустая и выводится без цвета.
    pub fn marks(&self, line: usize, len: usize) -> Vec<crate::style::Mark> {
        let Some(tones) = self.lines.get(line) else {
            return Vec::new();
        };
        (0..len)
            .map(|byte| crate::style::Mark::tone(tone_at(tones, byte)))
            .collect()
    }
}

/// Загружает описания языков заранее, чтобы первый показ кода не задержался.
pub fn warm_up() {
    syntaxes();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn tones(lang: &str, code: &str, line: u32, words: &[&str]) -> Vec<Tone> {
        let doc = Doc::build(&format!("```{lang}\n{code}\n```\n"), 80, 4, None);
        let mut h = Highlighter::default();
        let deadline = Instant::now() + Duration::from_secs(60);
        assert!(h.prepare(&doc, 0, line, deadline));
        let text = &doc.code[0].lines[line as usize];
        words
            .iter()
            .map(|w| h.tone(0, line, text.find(w).unwrap()))
            .collect()
    }

    #[test]
    fn language_is_told_by_the_name_or_the_first_line() {
        let none = || -> String { panic!("the first line is not needed") };
        for (name, want) in [
            ("a.c", "c"),
            ("a.H", "c"),
            ("a.cpp", "cpp"),
            ("a.cc", "cpp"),
            ("a.hpp", "cpp"),
            ("blink.ino", "cpp"),
            ("Old.PDE", "cpp"),
            ("a.py", "python"),
            ("a.pyi", "python"),
            ("main.rs", "rust"),
            ("run.sh", "bash"),
            ("x.bash", "bash"),
            (".bashrc", "bash"),
            ("каталог/.profile", "bash"),
            ("build.bat", "bat"),
            ("RUN.CMD", "bat"),
            ("setup.ps1", "powershell"),
            ("Module.psm1", "powershell"),
            ("app.pro", "qmake"),
            ("common.pri", "qmake"),
            ("CMakeLists.txt", "cmake"),
            ("src/cmakelists.txt", "cmake"),
            ("FindFoo.cmake", "cmake"),
            ("compose.yaml", "yaml"),
            (".gitlab-ci.YML", "yaml"),
            ("Dockerfile", "dockerfile"),
            ("docker/Dockerfile.dev", "dockerfile"),
            ("api.Dockerfile", "dockerfile"),
            ("Containerfile", "dockerfile"),
            ("Jenkinsfile", "jenkinsfile"),
            ("ci/Jenkinsfile.release", "jenkinsfile"),
            ("deploy.jenkinsfile", "jenkinsfile"),
            ("vars/build.groovy", "groovy"),
            ("Dockerfile.py", "python"),
            ("package.json", "json"),
            ("tsconfig.jsonc", "json"),
            ("Cargo.toml", "toml"),
            ("Makefile", "makefile"),
            ("src/makefile", "makefile"),
            ("GNUmakefile", "makefile"),
            ("Makefile.am", "makefile"),
            ("rules.mk", "makefile"),
            ("a.js", "javascript"),
            ("a.mjs", "javascript"),
            ("a.jsx", "javascript"),
            ("a.ts", "typescript"),
            ("a.tsx", "tsx"),
            ("main.go", "go"),
            ("dump.SQL", "sql"),
        ] {
            assert_eq!(language(Path::new(name), none), Some(want), "{name}");
            assert!(Engine::new(want).is_some(), "{want}");
        }
        for name in [
            "a.md",
            "a.txt",
            "a.json5x",
            "makefiles.x",
            "a.rs.bak",
            "CMakeLists.txt.bak",
            "Dockerfile.bak",
            "Dockerfile.dockerignore",
            "Jenkinsfile.md",
            "Dockerfiles.x",
        ] {
            assert_eq!(language(Path::new(name), none), None, "{name}");
        }
        for (line, want) in [
            ("#!/bin/bash", Some("bash")),
            ("#!/bin/sh -e", Some("bash")),
            ("#! /usr/bin/env bash", Some("bash")),
            ("#!/usr/bin/env -S python3 -u", Some("python")),
            ("#!/usr/bin/python3.12", Some("python")),
            ("#!/usr/bin/perl", None),
            ("# не строка запуска", None),
            ("", None),
        ] {
            let got = language(Path::new("скрипт"), || line.to_owned());
            assert_eq!(got, want, "{line}");
        }
    }

    fn colors(language: &str, text: &str) -> SourceColors {
        let mut c = SourceColors::default();
        c.set_language(Some(match language {
            "c" => "c",
            "cpp" => "cpp",
            "python" => "python",
            "rust" => "rust",
            "bat" => "bat",
            "cmake" => "cmake",
            "powershell" => "powershell",
            "qmake" => "qmake",
            "yaml" => "yaml",
            "dockerfile" => "dockerfile",
            "jenkinsfile" => "jenkinsfile",
            "json" => "json",
            "toml" => "toml",
            "makefile" => "makefile",
            "javascript" => "javascript",
            "typescript" => "typescript",
            "tsx" => "tsx",
            "go" => "go",
            "sql" => "sql",
            _ => "bash",
        }));
        let lines: Vec<&str> = text.lines().collect();
        let deadline = Instant::now() + Duration::from_secs(60);
        assert!(c.prepare(lines.len() - 1, |n| lines[n].to_owned(), deadline));
        c
    }

    fn tone_of_word(c: &SourceColors, text: &str, line: usize, word: &str) -> Tone {
        let line_text = text.lines().nth(line).unwrap();
        let marks = c.marks(line, line_text.len());
        let byte = line_text.find(word).unwrap();
        let known = [
            Tone::Text,
            Tone::Keyword,
            Tone::String,
            Tone::Comment,
            Tone::Number,
            Tone::Function,
            Tone::Type,
        ];
        let tone = known
            .into_iter()
            .find(|t| marks[byte] == crate::style::Mark::tone(*t));
        tone.expect("one of the known tones")
    }

    #[test]
    fn build_and_settings_files_are_colored() {
        use Tone::{Comment, Function, Keyword, Number, String, Text, Type};
        let check = |language: &str, text: &str, wanted: &[(usize, &str, Tone)]| {
            let c = colors(language, text);
            for (line, word, tone) in wanted {
                let got = tone_of_word(&c, text, *line, word);
                assert_eq!(got, *tone, "{language}:{line}: {word}");
            }
        };
        check(
            "yaml",
            "# c\nkey: \"value\"\nitems:\n  - port: 80\n    on: true",
            &[
                (0, "# c", Comment),
                (1, "key", Type),
                (1, "\"value", String),
                (3, "port", Type),
                (3, "80", Number),
                (4, "true", Number),
            ],
        );
        check(
            "dockerfile",
            "# c\nFROM alpine:3 AS base\nRUN echo \"hi\"",
            &[
                (0, "# c", Comment),
                (1, "FROM", Keyword),
                (1, "AS", Keyword),
                (2, "RUN", Keyword),
                (2, "\"hi", String),
            ],
        );
        check(
            "json",
            "{\n  \"a\": [1, true, \"b\"]\n}",
            &[(1, "1", Number), (1, "true", Number), (1, "\"b", String)],
        );
        check(
            "toml",
            "# c\n[package]\nname = \"x\"\nn = 5",
            &[(0, "# c", Comment), (2, "\"x", String), (3, "5", Number)],
        );
        check(
            "makefile",
            "# c\nall: main.o\n\tcc -o $@ $<\nifeq (a,b)",
            &[
                (0, "# c", Comment),
                (1, "all", Function),
                (3, "ifeq", Keyword),
            ],
        );
        check(
            "javascript",
            "// c\nconst a = 'x';\nfunction f() { return 1; }",
            &[
                (0, "// c", Comment),
                (1, "const", Keyword),
                (1, "'x", String),
                (2, "f()", Function),
                (2, "return", Keyword),
            ],
        );
        for language in ["typescript", "tsx"] {
            check(
                language,
                "// c\nconst a: string = 'x';\ninterface P { n: number }",
                &[
                    (0, "// c", Comment),
                    (1, "const", Keyword),
                    (1, "'x", String),
                    (2, "interface", Keyword),
                    (2, "P", Type),
                ],
            );
        }
        check(
            "go",
            "// c\nfunc main() {\n\treturn \"x\"\n}",
            &[
                (0, "// c", Comment),
                (1, "func", Keyword),
                (1, "main", Function),
                (2, "return", Keyword),
                (2, "\"x", String),
            ],
        );
        check(
            "sql",
            "-- c\nSELECT a FROM t WHERE b = 'x' AND n = 5;",
            &[
                (0, "-- c", Comment),
                (1, "SELECT", Keyword),
                (1, "FROM", Keyword),
                (1, "'x", String),
                (1, "5", Number),
            ],
        );
        check(
            "jenkinsfile",
            "// c\npipeline {\n  agent any\n  stages {\n    stage('Сборка') {\n      \
             steps { sh \"make stage\" }\n  node.name = 1\n  tool(name: 'x', stage: 2)\n  \
             def n = 5",
            &[
                (0, "// c", Comment),
                (1, "pipeline", Keyword),
                (2, "agent", Keyword),
                (2, "any", Text),
                (4, "stage", Keyword),
                (4, "'Сборка", String),
                (5, "steps", Keyword),
                (5, "sh", Function),
                (5, "stage", String),
                (6, "node", Text),
                (7, "tool", Function),
                (7, "stage", Number),
                (8, "def", Keyword),
                (8, "5", Number),
            ],
        );
    }

    #[test]
    fn source_files_are_colored_line_by_line() {
        let cases = [
            (
                "c",
                "#include <stdio.h>\nint main(void) { return 0; } // конец",
                1,
                ["int", "0", "конец"],
            ),
            (
                "cpp",
                "class A {};\nauto s = \"строка\"; /* итог */",
                1,
                ["auto", "строка", "итог"],
            ),
            (
                "python",
                "import os\nif x: print('да')  # пояснение",
                1,
                ["if", "да", "пояснение"],
            ),
            (
                "rust",
                "fn main() {\n    let n = 5; // число\n}",
                1,
                ["let", "5", "число"],
            ),
            (
                "bash",
                "#!/bin/bash\nif [ -z \"$a\" ]; then echo 'да'; fi # итог",
                1,
                ["if", "да", "итог"],
            ),
        ];
        for (language, text, line, words) in cases {
            let c = colors(language, text);
            let got: Vec<Tone> = words
                .iter()
                .map(|w| tone_of_word(&c, text, line, w))
                .collect();
            let want = match language {
                "c" | "rust" => [Tone::Keyword, Tone::Number, Tone::Comment],
                _ => [Tone::Keyword, Tone::String, Tone::Comment],
            };
            assert_eq!(got, want, "{language}");
        }
    }

    #[test]
    fn an_edit_recolors_the_lines_below() {
        let before = "let a = 1;\nlet b = 2;\nlet c = 3;";
        let mut c = colors("rust", before);
        assert_eq!(tone_of_word(&c, before, 2, "let"), Tone::Keyword);
        // Открытый комментарий на первой строке гасит всё ниже.
        let after = "let a = 1; /*\nlet b = 2;\nlet c = 3;";
        c.invalidate(0);
        let lines: Vec<&str> = after.lines().collect();
        let deadline = Instant::now() + Duration::from_secs(60);
        assert!(c.prepare(2, |n| lines[n].to_owned(), deadline));
        assert_eq!(tone_of_word(&c, after, 2, "let"), Tone::Comment);
        // Разбор повторяется с ближайшей запомненной строки выше, а пока не
        // повторён, строка выводится без цвета.
        let long: Vec<String> = (0..40).map(|n| format!("let a{n} = {n};")).collect();
        let mut c = SourceColors::default();
        c.set_language(Some("rust"));
        assert!(c.prepare(39, |n| long[n].clone(), deadline));
        c.invalidate(20);
        assert!(!c.marks(15, 3).is_empty() && c.marks(16, 3).is_empty());
        assert!(c.prepare(39, |n| long[n].clone(), deadline));
        assert!(!c.marks(39, 3).is_empty());
        c.invalidate(100);
        assert!(!c.marks(39, 3).is_empty(), "below the parsed lines");
        // Другой язык начинает заново, без языка подсветки нет.
        c.set_language(Some("python"));
        assert!(c.marks(0, 3).is_empty() && c.is_active());
        c.set_language(None);
        assert!(!c.is_active());
        assert!(c.prepare(5, |_| unreachable!(), deadline));
    }

    #[test]
    fn source_coloring_waits_for_the_next_frame_and_stops_at_long_lines() {
        let mut c = SourceColors::default();
        c.set_language(Some("rust"));
        assert!(!c.prepare(0, |_| "let a = 1;".into(), Instant::now()));
        assert!(c.marks(0, 3).is_empty());
        let long = format!("let a = \"{}\";", "x".repeat(MAX_LINE));
        let lines = ["let a = 1;".to_owned(), long, "let b = 2;".to_owned()];
        let deadline = Instant::now() + Duration::from_secs(60);
        assert!(c.prepare(2, |n| lines[n].clone(), deadline));
        assert!(!c.marks(0, 3).is_empty());
        assert!(c.marks(1, 3).is_empty() && c.marks(2, 3).is_empty());
        // Правка длинной строки снимает остановку.
        c.invalidate(1);
        let short = ["let a = 1;", "let a = 1;", "let b = 2;"];
        assert!(c.prepare(2, |n| short[n].to_owned(), deadline));
        assert!(!c.marks(2, 3).is_empty());
    }

    #[test]
    fn colors_rust() {
        let code = "// комментарий\nlet x = \"строка\"; let n = 5;";
        assert_eq!(tones("rust", code, 0, &["коммент"]), [Tone::Comment]);
        let got = tones("rust", code, 1, &["let", "строка", "5"]);
        assert_eq!(got, [Tone::Keyword, Tone::String, Tone::Number]);
    }

    #[test]
    fn state_spans_lines() {
        let code = "/* начало\nвнутри\n*/ fn a() {}";
        assert_eq!(tones("rs", code, 1, &["внутри"]), [Tone::Comment]);
        assert_eq!(tones("rs", code, 2, &["fn"]), [Tone::Keyword]);
    }

    #[test]
    fn common_languages_are_known() {
        for lang in [
            "rust",
            "python",
            "toml",
            "ts",
            "yaml",
            "json",
            "bash",
            "shell",
            "dockerfile",
            "csharp",
            "kotlin",
            "go",
            "sql",
            "diff",
            "C++",
        ] {
            assert!(find_syntax(lang).is_some(), "{lang}");
        }
        assert!(find_syntax("нет-такого").is_none());
        assert!(find_syntax("").is_none());
    }

    #[test]
    fn unknown_language_and_long_lines_are_plain() {
        assert_eq!(tones("нет-такого", "graph TD", 0, &["graph"]), [Tone::Text]);
        let long = format!("let a = 1;\n{}\nlet b = 2;", "x".repeat(MAX_LINE + 1));
        assert_eq!(tones("rust", &long, 2, &["let"]), [Tone::Text]);
        assert_eq!(tones("rust", &long, 0, &["let"]), [Tone::Keyword]);
    }

    #[test]
    fn mermaid_is_colored_by_its_own_rules() {
        // Вид, который не рисуется диаграммой: иначе кода в просмотре нет.
        let code = "stateDiagram\n  A[Начало] --> B\n  %% заметка";
        for lang in ["mermaid", "Mermaid", "mmd"] {
            assert_eq!(
                tones(lang, code, 0, &["stateDiagram"]),
                [Tone::Keyword],
                "{lang}"
            );
            let got = tones(lang, code, 1, &["Начало", "-->", "B"]);
            assert_eq!(got, [Tone::String, Tone::Function, Tone::Text]);
            assert_eq!(tones(lang, code, 2, &["заметка"]), [Tone::Comment]);
        }
        let long = format!("stateDiagram\n{}\n  A --> B", "x".repeat(MAX_LINE + 1));
        assert_eq!(tones("mermaid", &long, 2, &["-->"]), [Tone::Text]);
    }

    #[test]
    fn windows_scripts_and_build_files_are_colored() {
        let bat = "@echo off\nREM заметка\nset NAME=мир\nif exist a.txt goto :end";
        let c = colors("bat", bat);
        assert_eq!(tone_of_word(&c, bat, 1, "заметка"), Tone::Comment);
        assert_eq!(tone_of_word(&c, bat, 3, "if"), Tone::Keyword);

        let cmake =
            "# сборка\ncmake_minimum_required(VERSION 3.16)\nadd_executable(app \"main.cpp\")";
        let c = colors("cmake", cmake);
        assert_eq!(tone_of_word(&c, cmake, 0, "сборка"), Tone::Comment);
        assert_eq!(tone_of_word(&c, cmake, 2, "add_executable"), Tone::Function);
        assert_eq!(tone_of_word(&c, cmake, 2, "main"), Tone::String);

        let ps = "<# справка\n#>\nfunction Get-A { param([string]$Name) }";
        let c = colors("powershell", ps);
        assert_eq!(tone_of_word(&c, ps, 0, "справка"), Tone::Comment);
        assert_eq!(tone_of_word(&c, ps, 2, "Get-A"), Tone::Function);
        assert_eq!(tone_of_word(&c, ps, 2, "$Name"), Tone::Type);

        let pro = "QT += widgets\nwin32: LIBS += -luser32";
        let c = colors("qmake", pro);
        assert_eq!(tone_of_word(&c, pro, 0, "QT"), Tone::Type);
        assert_eq!(tone_of_word(&c, pro, 1, "win32"), Tone::Keyword);

        for lang in [
            "powershell",
            "ps1",
            "pwsh",
            "qmake",
            "bat",
            "cmd",
            "batch",
            "cmake",
        ] {
            assert!(Engine::new(lang).is_some(), "{lang}");
        }
        let doc = "$a = @'\nвнутри\n'@";
        assert_eq!(tones("powershell", doc, 1, &["внутри"]), [Tone::String]);
    }

    /// Состояние своей подсветки тоже переживает правку в середине файла.
    #[test]
    fn script_state_is_kept_at_checkpoints() {
        let mut lines: Vec<String> = (0..40).map(|i| format!("$v{i} = 1")).collect();
        lines[20] = "<# начало".into();
        lines[30] = "#> Get-Item".into();
        let mut c = SourceColors::default();
        c.set_language(Some("powershell"));
        let deadline = Instant::now() + Duration::from_secs(60);
        assert!(c.prepare(39, |n| lines[n].clone(), deadline));
        assert_eq!(c.marks(25, 3)[0].tone, Tone::Comment);
        lines[20] = "# строка".into();
        c.invalidate(20);
        assert!(c.prepare(39, |n| lines[n].clone(), deadline));
        assert_eq!(c.marks(25, 3)[0].tone, Tone::Type);
    }

    #[test]
    fn stops_at_the_deadline_and_continues_later() {
        let doc = Doc::build("```rust\nlet a = 1;\nlet b = 2;\n```\n", 80, 4, None);
        let mut h = Highlighter::default();
        assert!(!h.prepare(&doc, 0, 1, Instant::now()));
        assert_eq!(h.tone(0, 1, 0), Tone::Text);
        assert!(h.prepare(&doc, 0, 1, Instant::now() + Duration::from_secs(60)));
        assert_eq!(h.tone(0, 1, 0), Tone::Keyword);
    }
}
